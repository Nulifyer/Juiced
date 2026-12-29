import type { Locator, Page } from "@playwright/test";
import { api, expect, navigate, noHorizontalOverflow, open, test } from "./support";

const engines = (page: Page) => page.getByRole("table", { name: "Engines" });
const row = (page: Page, name: string) => engines(page).getByRole("row", { name, exact: true });
const chip = (scope: Locator, text: RegExp) => scope.getByRole("listitem").filter({ hasText: text }).locator(".engine-chip");

test("one screen shows this machine and the engines it can run, with Show all for the rest", async ({ page }) => {
  await open(page);
  await navigate(page, "Engines & hardware");
  await expect(page.getByRole("main").getByRole("tablist", { name: "Engines & hardware views" }).getByRole("tab")).toHaveText(["Engines", "Storage"]);
  const machine = page.getByRole("region", { name: "This machine" });
  await expect(machine.getByRole("group", { name: "CPU" })).toContainText("Fixture CPU");
  await expect(machine.getByRole("group", { name: "CPU" })).toContainText("4 cores");
  await expect(machine.getByRole("group", { name: "Memory" })).toContainText(/\d+(\.\d)? GiB free/);
  await expect(machine.getByRole("group", { name: "GPU" })).toContainText("None");
  await machine.getByRole("button", { name: "About CPU details" }).click();
  await expect(page.locator(".help-popup:popover-open")).toContainText("avx2");
  await page.keyboard.press("Escape");

  const llama = row(page, "llama.cpp");
  await expect(llama).toContainText("Chat, embeddings and rerank");
  await expect(chip(llama, /CPU/).getByLabel("Recommended", { exact: true })).toHaveCount(1);
  await expect(llama.getByLabel("Recommended", { exact: true })).toHaveCount(1);
  await expect(row(page, "whisper.cpp").getByRole("button", { name: /^Install whisper\.cpp CPU, 7\.9 MiB, recommended$/ })).toBeVisible();
  await expect(row(page, "Moonshine").getByRole("button", { name: /Moonshine CPU, 60(\.\d)? MiB/ })).toBeVisible();
  await expect(engines(page)).not.toContainText("0.0 GiB");
  await expect(chip(engines(page), /^CUDA/)).toHaveCount(0);
  await expect(row(page, "FastFlowLM")).toHaveCount(0);
  await expect(page.getByText(/Catalog|Lemonade recipe|Delivery treatment/)).toHaveCount(0);

  const visible = await engines(page).getByRole("row").count();
  const all = page.getByRole("switch", { name: "Show all engines" });
  await all.click();
  await expect(all).toHaveAttribute("aria-checked", "true");
  await expect.poll(() => engines(page).getByRole("row").count()).toBeGreaterThan(visible);
  const npu = chip(row(page, "FastFlowLM"), /^NPU/);
  await expect(npu).toHaveAttribute("title", /No AMD NPU detected/);
  await expect(row(page, "FastFlowLM").getByRole("button", { name: /^Install/ })).toHaveCount(0);
  await expect(engines(page).getByRole("row").filter({ hasText: /No installer yet|Not for this machine/ }).first()).toBeVisible();
  await expect(chip(row(page, "llama.cpp"), /^CUDA/)).toHaveAttribute("title", "No NVIDIA GPU detected.");
  await noHorizontalOverflow(page, "Engines & hardware with every engine");
  await all.click();
  await expect(engines(page).getByRole("row")).toHaveCount(visible);
  await expect(page.getByRole("button", { name: /refresh/i })).toHaveCount(0);
});

test("installing a build shows progress, then the installed chip", async ({ page }) => {
  let started = 0;
  const job = { id: "browser-install", engine: "parakeet.cpp", backend: "cpu", package: null as string | null };
  await page.route("**/v1/juiced/engines", async (route) => {
    const document = await (await route.fetch()).json();
    const target = document.installable.find((item: any) => item.engine === "parakeet.cpp" && item.backend === "cpu");
    if (started && Date.now() - started < 2500) document.jobs.push({ ...job, state: "downloading", downloaded_bytes: 1024, total_bytes: 4096 });
    else if (started) {
      target.installed_package = "package-browser-install";
      document.installed.push({ package: "package-browser-install", engine: "parakeet.cpp", backend: null, release: { backend: "cpu" }, models: [{ model: "browser.parakeet" }] });
      document.jobs.push({ ...job, state: "complete", downloaded_bytes: 4096, total_bytes: 4096, package: "package-browser-install" });
    }
    await route.fulfill({ json: document });
  });
  await page.route("**/v1/juiced/engines/install", async (route) => {
    expect(route.request().postDataJSON()).toMatchObject({ engine: "parakeet.cpp", backend: "cpu" });
    started = Date.now();
    await route.fulfill({ status: 202, json: { job: { id: job.id } } });
  });
  await open(page);
  await navigate(page, "Engines & hardware");
  const parakeet = row(page, "Parakeet");
  await parakeet.getByRole("button", { name: /^Install Parakeet CPU, 2\.6 MiB$/ }).click();
  await expect(parakeet.getByRole("progressbar", { name: "Installing Parakeet CPU" })).toBeVisible();
  const installed = parakeet.getByRole("listitem").filter({ hasText: "Installed: CPU" });
  await expect(installed).toContainText("1 model", { timeout: 10000 });
  await expect(installed.locator(".engine-chip")).toHaveAttribute("title", "Installed · used by 1 model");
  await expect(parakeet.getByRole("button", { name: /^Install/ })).toHaveCount(0);
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("a failed install says which build failed and leaves it installable", async ({ page }) => {
  await page.route("**/v1/juiced/engines/install", (route) => route.fulfill({ status: 502, json: { error: { code: "engine_download_failed", message: "The FUTO transcribe CPU download failed. Check the network, then retry." } } }));
  await open(page);
  await navigate(page, "Engines & hardware");
  const futo = row(page, "FUTO transcribe");
  await futo.getByRole("button", { name: /^Install FUTO transcribe CPU/ }).click();
  await expect(page.getByRole("alert")).toContainText("The FUTO transcribe CPU download failed.");
  await expect(futo.getByRole("button", { name: /^Install FUTO transcribe CPU/ })).toBeEnabled();
});

test("an engine's detail panel lists its builds and the models on them, and links both ways", async ({ page }) => {
  await open(page);
  await navigate(page, "Engines & hardware");
  await row(page, "llama.cpp").getByRole("button", { name: "llama.cpp", exact: true }).click();
  const detail = page.getByRole("complementary", { name: "llama.cpp engine" });
  await expect(detail).toContainText("Chat, embeddings and rerank");
  const installed = detail.getByRole("region", { name: "Installed builds" });
  const used = installed.getByRole("listitem").filter({ hasText: "Used by" }).first();
  await expect(used.getByRole("button", { name: "Remove" })).toBeDisabled();
  const model = used.locator(".link-button").first();
  const id = await model.innerText();
  await model.click();
  const inspector = page.getByRole("complementary").filter({ hasText: id }).first();
  const engine = inspector.locator(".facts").getByRole("button", { name: /^llama\.cpp/ });
  await expect(engine).toBeVisible();
  await engine.click();
  await expect(page.getByRole("complementary", { name: "llama.cpp engine" })).toBeVisible();
  await noHorizontalOverflow(page, "Engine detail");
});

test("a failed install stays on its build with the reason and a Retry, in Engines and Downloads", async ({ page }) => {
  await page.route("**/v1/juiced/engines", async (route) => {
    const document = await (await route.fetch()).json();
    document.jobs.push({ id: "browser-failed", engine: "futo-transcribe.cpp", backend: "cpu", state: "failed", downloaded_bytes: 10, total_bytes: 20, error: "engine_hash_mismatch", package: null });
    await route.fulfill({ json: document });
  });
  await open(page);
  await navigate(page, "Engines & hardware");
  const futo = row(page, "FUTO transcribe");
  await expect(futo.getByRole("button", { name: /^Install FUTO transcribe CPU.*last install failed$/ })).toContainText("Failed");
  await futo.getByRole("button", { name: "FUTO transcribe", exact: true }).click();
  const detail = page.getByRole("complementary", { name: "FUTO transcribe engine" });
  await expect(detail.getByText(/The last install failed: the download did not match its published checksum/)).toBeVisible();
  await expect(detail.getByRole("button", { name: "Retry", exact: true })).toBeEnabled();
  await navigate(page, "Models");
  await page.getByRole("main").getByRole("tab", { name: /^Downloads/ }).click();
  const failed = page.getByRole("list", { name: "Download list" }).getByRole("listitem", { name: /FUTO transcribe CPU engine/ });
  await expect(failed).toContainText("The install failed: the download did not match its published checksum.");
  await expect(failed.getByRole("button", { name: "Retry" })).toBeVisible();
});
