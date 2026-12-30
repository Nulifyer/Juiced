import type { Locator, Page } from "@playwright/test";
import { expect, hotModel, modelsView, noHorizontalOverflow, open, openModel, tab, test, toasts } from "./support";

const MiB = 1024 ** 2;
const quant = (file: string, label: string, bytes: number, extra: Record<string, unknown> = {}) => ({
  label, kind: "quant", file, parts: 1, bytes, model_bytes: bytes, pullable: true, sha256: "a".repeat(64), engines: ["llama.cpp"], local: { present: false }, jobs: [], ...extra,
});
const drafters = [
  { file: "dflash-Draft-Q8_0.gguf", bytes: 700 * MiB, label: "Q8_0", kind: "dflash", spec_type: "draft-dflash" },
  { file: "MTP/mtp-Draft-Q8_0.gguf", bytes: 300 * MiB, label: "Q8_0", kind: "mtp", spec_type: "draft-mtp" },
];
const draftRepo = {
  id: "fixture-labs/Draft-GGUF", repo: "fixture-labs/Draft-GGUF", name: "Draft-GGUF", publisher: "fixture-labs", task: "chat", source: "huggingface", metadata: "huggingface", gated: false, adapters: [],
  quants: [quant("Draft-Q4_K_M.gguf", "Q4_K_M", 4000 * MiB, { drafters, default_drafter: "dflash-Draft-Q8_0.gguf" })],
};
const adapterRepo = {
  id: "fixture-labs/Chat-Small-LoRA-GGUF", repo: "fixture-labs/Chat-Small-LoRA-GGUF", name: "Chat-Small-LoRA-GGUF", publisher: "fixture-labs", task: null, source: "huggingface", metadata: "huggingface", gated: false, quants: [],
  adapters: [{ file: "Chat-Small-LoRA-F16.gguf", bytes: 160 * MiB, architecture: "llama", adapter_type: "lora", alpha: "16", base_model: "fixture-labs/Chat-Small", targets: [hotModel, "fixture.other"] }],
};
const page = (data: unknown[]) => ({ schema_version: 1, artifact_generation: 1, offline: false, sources: { huggingface: { status: "ok", authenticated: false } }, data, page: { limit: 12, next_cursor: null, partial: false } });

async function fakeHub(browser: Page) {
  await browser.route("**/v1/juiced/library/search*", (route) => {
    const url = new URL(route.request().url());
    const wanted = url.searchParams.get("repo");
    return route.fulfill({ json: page([draftRepo, adapterRepo].filter((item) => !wanted || item.repo === wanted)) });
  });
}

/** Screenshots at 1440, 900 and 390 px wide in both themes when JUICED_COMPANION_SHOTS names a directory. */
async function shots(browser: Page, name: string, ready: () => Promise<void>) {
  const directory = process.env.JUICED_COMPANION_SHOTS;
  const project = test.info().project.name;
  if (!directory || project === "tablet") return;
  const sizes = project === "phone" ? [[390, 844]] as const : [[1440, 900], [900, 1000]] as const;
  const original = browser.viewportSize()!;
  for (const theme of ["light", "dark"] as const) {
    await browser.evaluate((value) => { document.documentElement.dataset.theme = value; }, theme);
    for (const [width, height] of sizes) {
      await browser.setViewportSize({ width, height });
      await ready();
      await browser.screenshot({ path: `${directory}/${name}-${theme}-${width}.png` });
    }
  }
  await browser.evaluate(() => { delete document.documentElement.dataset.theme; });
  await browser.setViewportSize(original);
}

async function openRow(browser: Page, name: string): Promise<Locator> {
  await browser.getByRole("searchbox", { name: "Search models" }).fill(name.split("-")[0]!.toLowerCase());
  const row = browser.getByRole("list", { name: "Search results" }).getByRole("listitem").filter({ has: browser.getByText(name, { exact: true }) });
  await row.getByRole("button", { name, exact: true }).click();
  const detail = browser.getByRole("complementary", { name: "Model detail" });
  await expect(detail.getByRole("heading", { name })).toBeVisible();
  return detail;
}

test("Discover offers a build's drafters with their sizes and a download sends the chosen one", async ({ page: browser }) => {
  const pulls: any[] = [];
  await fakeHub(browser);
  await browser.route("**/v1/juiced/library/pull", async (route) => {
    pulls.push(route.request().postDataJSON());
    await route.fulfill({ status: 503, json: { error: { code: "e2e_stopped", message: "Stopped by the test." } } });
  });
  await open(browser);
  await modelsView(browser, "Discover");
  const detail = await openRow(browser, "Draft-GGUF");
  const drafter = detail.getByRole("combobox", { name: "Drafter" });
  await expect(drafter, "the service's pick is the default").toHaveValue("dflash-Draft-Q8_0.gguf");
  await expect(drafter.getByRole("option")).toHaveText(["Q8_0 · DFlash · 700.0 MiB", "Q8_0 · MTP · 300.0 MiB", "None"]);
  const downloadSize = detail.locator(".facts > div").filter({ has: browser.getByRole("term").filter({ hasText: /^Download$/ }) });
  await expect(downloadSize, "the download counts the drafter").toContainText("4.6 GiB");
  await shots(browser, "discover-drafter", async () => { await expect(drafter).toBeVisible(); });
  await detail.getByRole("button", { name: "Download" }).click();
  await expect.poll(() => pulls.length).toBe(1);
  expect(pulls[0]).toMatchObject({ repo: "fixture-labs/Draft-GGUF", files: ["Draft-Q4_K_M.gguf", "dflash-Draft-Q8_0.gguf"] });
  await drafter.selectOption("MTP/mtp-Draft-Q8_0.gguf");
  await detail.getByRole("button", { name: "Download" }).click();
  await expect.poll(() => pulls.length).toBe(2);
  expect(pulls[1].files).toEqual(["Draft-Q4_K_M.gguf", "MTP/mtp-Draft-Q8_0.gguf"]);
  await drafter.selectOption("");
  await expect(downloadSize).toHaveCount(0);
  await detail.getByRole("button", { name: "Download" }).click();
  await expect.poll(() => pulls.length).toBe(3);
  expect(pulls[2], "None pulls the build alone").toMatchObject({ file: "Draft-Q4_K_M.gguf" });
  expect(pulls[2].files).toBeUndefined();
  await noHorizontalOverflow(browser, "Drafter detail");
});

test("an installed build takes a drafter from its repository", async ({ page: browser }) => {
  const attached: { url: string; body: any }[] = [];
  const installed = { ...draftRepo, quants: [{ ...draftRepo.quants[0], local: { present: true } }] };
  await browser.route("**/v1/juiced/library/local*", (route) => route.fulfill({ json: { total_bytes: 1, removable_bytes: 0, groups: [{
    id: "hf:fixture-labs/Draft-GGUF", repo: "fixture-labs/Draft-GGUF", name: "Draft-GGUF", storage: ["juiced"], bytes: 1, used_by: [hotModel],
    files: [{ id: "one", name: "Draft-Q4_K_M.gguf", path: "Draft-Q4_K_M.gguf", quant: "Q4_K_M", bytes: 1, storage: "juiced", used_by: [hotModel] }],
    quants: [{ label: "Q4_K_M", file: "one", parts: 1, files: ["one"], used_by: [hotModel] }],
  }] } }));
  await browser.route("**/v1/juiced/library/search*", (route) => route.fulfill({ json: page([installed]) }));
  await browser.route("**/v1/models/*/drafter", async (route) => {
    attached.push({ url: route.request().url(), body: route.request().postDataJSON() });
    await route.fulfill({ json: { pull: "pull-e2e", state: "downloading", files: [] } });
  });
  await open(browser);
  await modelsView(browser, "Discover");
  const detail = await openRow(browser, "Draft-GGUF");
  const section = detail.getByRole("region", { name: "Drafter" });
  await section.getByRole("combobox", { name: "File" }).selectOption("MTP/mtp-Draft-Q8_0.gguf");
  await shots(browser, "discover-drafter-attach", async () => { await section.scrollIntoViewIfNeeded(); });
  await section.getByRole("button", { name: "Attach" }).click();
  await expect.poll(() => attached.length).toBe(1);
  expect(attached[0]!.url).toContain(`/v1/models/${encodeURIComponent(hotModel)}/drafter`);
  expect(attached[0]!.body).toEqual({ repo: "fixture-labs/Draft-GGUF", file: "MTP/mtp-Draft-Q8_0.gguf" });
  await expect(section.getByRole("status")).toHaveText(`Added to Downloads. It attaches to ${hotModel} when done.`);
  await noHorizontalOverflow(browser, "Drafter attach");
});

test("an adapter repository opens as an adapter and attaches to an installed model of its architecture", async ({ page: browser }) => {
  const attached: { url: string; body: any }[] = [];
  await fakeHub(browser);
  await browser.route("**/v1/models/*/adapter", async (route) => {
    attached.push({ url: route.request().url(), body: route.request().postDataJSON() });
    await route.fulfill({ json: { pull: "pull-e2e", state: "pulling", files: [] } });
  });
  await open(browser);
  await modelsView(browser, "Discover");
  await browser.getByRole("searchbox", { name: "Search models" }).fill("chat");
  const row = browser.getByRole("list", { name: "Search results" }).getByRole("listitem").filter({ has: browser.getByText("Chat-Small-LoRA-GGUF", { exact: true }) });
  await expect(row, "an adapter-only repository lists as an adapter").toContainText("Adapter for an installed model");
  await expect(row.getByRole("button", { name: "View Chat-Small-LoRA-GGUF" })).toBeVisible();
  const detail = await openRow(browser, "Chat-Small-LoRA-GGUF");
  await expect(detail).toContainText("This file is an adapter, not a model. It attaches to an installed model such as its base model, fixture-labs/Chat-Small.");
  const section = detail.getByRole("region", { name: "Adapter" });
  await expect(section).toContainText("Chat-Small-LoRA-F16.gguf · 160.0 MiB");
  await expect(section).toContainText("LoRA");
  const target = section.getByRole("combobox", { name: "Attach to" });
  await expect(target.getByRole("option")).toHaveText([hotModel, "fixture.other"]);
  const scale = section.getByRole("textbox", { name: "Scale" });
  await scale.fill("0");
  await expect(section.getByRole("button", { name: "Attach" })).toBeDisabled();
  await scale.fill("0.8");
  await shots(browser, "discover-adapter", async () => { await expect(section).toBeVisible(); });
  await section.getByRole("button", { name: "Attach" }).click();
  await expect.poll(() => attached.length).toBe(1);
  expect(attached[0]!.url).toContain(`/v1/models/${encodeURIComponent(hotModel)}/adapter`);
  expect(attached[0]!.body).toEqual({ repo: "fixture-labs/Chat-Small-LoRA-GGUF", file: "Chat-Small-LoRA-F16.gguf", scale: 0.8 });
  await expect(section.getByRole("status")).toHaveText(`Downloading. It attaches to ${hotModel} when done.`);
  await noHorizontalOverflow(browser, "Adapter detail");
});

test("the model inspector lists its companions, rescales the adapter and detaches it", async ({ page: browser }) => {
  const changes: { method: string; body: unknown }[] = [];
  let attached = true;
  await browser.route(`**/v1/models/${encodeURIComponent(hotModel)}/options`, async (route) => {
    if (route.request().method() !== "GET") return route.continue();
    const response = await route.fetch();
    const json = await response.json();
    json.companions = {
      projector: { name: "projector", bytes: 600 * MiB, in_use: false },
      drafter: { name: "dflash-Chat-Q8_0.gguf", bytes: 500 * MiB, kind: "dflash", spec_type: "draft-dflash", in_use: false, idle_reason: "parallel_slots", support: "supported" },
      adapter: attached ? { name: "adapter.gguf", bytes: 90 * MiB, scale: 0.5, in_use: true } : null,
    };
    await route.fulfill({ response, json });
  });
  await browser.route(`**/v1/models/${encodeURIComponent(hotModel)}/adapter`, async (route) => {
    const method = route.request().method();
    changes.push({ method, body: method === "POST" ? route.request().postDataJSON() : null });
    if (method === "DELETE") attached = false;
    await route.fulfill({ json: { model: hotModel } });
  });
  await open(browser);
  const inspector = await openModel(browser, hotModel);
  await tab(browser, "Model sections", "Settings").click();
  const group = inspector.getByRole("group", { name: "Companions" });
  await expect(group).toContainText("Vision projector");
  await expect(group).toContainText("600.0 MiB");
  await expect(group).toContainText("Not used: Image input is off.");
  await expect(group).toContainText("Drafter · DFlash");
  await expect(group).toContainText("Not used while more than one slot runs. Set Slots to 1 to draft.");
  const scale = group.getByRole("textbox", { name: "Scale" });
  await expect(scale).toHaveValue("0.5");
  await shots(browser, "inspector-companions", async () => { await expect(group).toBeVisible(); });
  await scale.fill("1.25");
  await group.getByRole("button", { name: "Save scale" }).click();
  await expect(toasts(browser).getByRole("status")).toContainText(`The adapter on ${hotModel} now runs at scale 1.25.`);
  await group.getByRole("button", { name: "Detach adapter" }).click();
  await expect(toasts(browser).getByRole("status")).toContainText(`Detached the adapter from ${hotModel}.`);
  expect(changes).toEqual([{ method: "POST", body: { scale: 1.25 } }, { method: "DELETE", body: null }]);
  await expect(group.getByRole("button", { name: "Detach adapter" })).toHaveCount(0);
  await expect(group.getByRole("button", { name: "Detach drafter" })).toBeVisible();
});
