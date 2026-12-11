import type { Locator, Page } from "@playwright/test";
import { existsSync } from "node:fs";
import { mkdir, symlink, writeFile } from "node:fs/promises";
import { dirname, relative, resolve } from "node:path";
import { api, closeInspector, disposableFiles, expect, largeText, modelsTab, modelsView, navigate, noHorizontalOverflow, open, openModel, showAllModels, test, toasts } from "./support";

const list = (page: Page) => page.getByRole("list", { name: "Search results" });
const result = (page: Page, name: RegExp) => list(page).getByRole("listitem").filter({ has: page.getByText(name) });
const searchBox = (page: Page) => page.getByRole("searchbox", { name: "Search models" });
const status = (page: Page) => page.locator(".result-line").getByRole("status");
const GiB = 1024 ** 3;

async function discover(page: Page) {
  await open(page);
  await modelsView(page, "Discover");
}

/** Every library search the page sends, as its query parameters. */
function searches(page: Page) {
  const sent: URLSearchParams[] = [];
  page.on("request", (outgoing) => { const url = new URL(outgoing.url()); if (url.pathname === "/v1/juiced/library/search") sent.push(url.searchParams); });
  return sent;
}

type Fake = { id: string; gib: number; label?: string; present?: boolean; downloads?: number; listing?: boolean };
const fakeModel = ({ id, gib, label = "Q4_K_M", present = false, downloads, listing = false }: Fake) => ({
  id: `fixture/${id}`, repo: `fixture/${id}`, name: id, publisher: "fixture", task: "chat", source: "huggingface", metadata: listing ? "listing" : "huggingface", downloads: downloads ?? null, gated: false,
  estimate: { bytes: Math.round(gib * GiB / 2), label: "Q2_K", basis: listing ? "parameters" : "files" },
  quants: [
    { label: "Q2_K", kind: "quant", file: `${id}-Q2_K.gguf`, parts: 1, bytes: listing ? null : Math.round(gib * GiB / 2), pullable: !listing, sha256: null, local: { present: false }, jobs: [] },
    { label, kind: "quant", file: `${id}-${label}.gguf`, parts: 1, bytes: listing ? null : Math.round(gib * GiB), pullable: !listing, sha256: null, local: { present }, jobs: [] },
  ],
});
const fakePage = (data: unknown[], next: string | null = null, partial = false) => ({ schema_version: 1, artifact_generation: 1, offline: false, sources: { huggingface: { status: "ok", authenticated: false } }, data, page: { limit: 12, next_cursor: next, partial } });

/** Answers Discover's searches from fixed pages; `hub` supplies each page of a search by its cursor. */
async function fakeLibrary(page: Page, hub: (cursor: string | null, url: URL) => Promise<unknown> | unknown) {
  await page.route("**/v1/juiced/library/search*", async (route) => {
    const url = new URL(route.request().url());
    return route.fulfill({ json: await hub(url.searchParams.get("cursor"), url) });
  });
}

/** Removes a model a download added and its file, once the download and its add have settled. */
async function removeDownloaded(service: ReturnType<typeof api>, model: string, sha: () => Promise<string>) {
  await expect.poll(async () => (await service.artifacts()).jobs.every((job: any) => !job.writer_active), { timeout: 20000 }).toBe(true);
  await expect.poll(async () => (await service.json<any>("/v1/juiced/library/pulls")).data.every((pull: any) => pull.then?.state !== "pending"), { timeout: 60000 }).toBe(true);
  await expect.poll(async () => { try { await service.remove(model); await service.removeArtifact(await sha()); return true; } catch { return false; } }, { timeout: 15000 }).toBe(true);
}

test.describe("Discover", () => {
  test("opens on what is trending on Hugging Face, with every filter and no suggestions", async ({ page }) => {
    const sent = searches(page);
    await discover(page);
    const rows = list(page).getByRole("listitem");
    await expect(rows).toHaveCount(12, { timeout: 15000 });
    await expect(rows.first(), "the hub's trending order").toContainText("Atlas-7B-GGUF");
    await expect(status(page)).toHaveText("First 12 models");
    const opening = sent.filter((params) => !params.has("hub") && !params.has("repo"));
    expect(opening.length).toBeGreaterThan(0);
    for (const params of opening) {
      expect(params.get("sort"), "trending without text").toBe("trending");
      expect(params.has("q")).toBe(false);
    }
    await expect(searchBox(page)).toHaveAttribute("placeholder", "Search Hugging Face models");
    await expect(page.getByText(/Suggested|Recommended/)).toHaveCount(0);
    await expect(page.getByText("★")).toHaveCount(0);

    const atlas = result(page, /^Atlas-7B-GGUF$/);
    await expect(atlas).toContainText("fixture-labs · Chat");
    await expect(atlas.locator(".result-quant"), "a listed repository shows an estimate until it is opened").toHaveText(/^Q4_K_M\s*≈ 4\.1 GiB est\.$/);
    await expect(atlas.locator(".result-quant .numeric")).toHaveAttribute("title", /parameter count/);
    await expect(atlas.getByRole("button", { name: "View Atlas-7B-GGUF Q4_K_M" })).toBeVisible();
    await expect(atlas.getByRole("button", { name: /^Download/ }), "sizes and digests come with the detail").toHaveCount(0);
    await expect(result(page, /^Untagged-Chat-GGUF$/), "a GGUF with a context length and no tag is chat").toContainText("Chat");
    await expect(result(page, /^Flux-Mini-GGUF$/), "a GGUF tagged text-to-image is an image model").toContainText("Images");

    const sort = page.getByRole("combobox", { name: "Sort" });
    await expect(sort).toBeEnabled();
    await expect(sort).toHaveValue("trending");
    await expect(sort.getByRole("option")).toHaveText(["Trending", "Most downloads", "Most liked", "Recently updated", "Newest"]);
    await page.getByRole("button", { name: "Show more" }).click();
    await expect(rows, "a browse leaves out the text-to-speech GGUF no engine runs").toHaveCount(22);
    await expect(status(page), "the last page ends the list").toHaveText("22 models");
    await expect(page.getByRole("button", { name: "Show more" })).toHaveCount(0);
    expect(sent.at(-1)!.get("cursor"), "the hub's cursor").toBe("from-12");

    await searchBox(page).fill("qwen3");
    await expect(sort, "text ranks by best match").toHaveValue("match");
    await expect(sort.getByRole("option")).toHaveCount(6);
    const qwen = result(page, /^Qwen3-0\.6B-GGUF$/);
    await expect(qwen).toBeVisible({ timeout: 15000 });
    await expect(qwen.getByText("✓ On disk", { exact: true })).toBeVisible();
    await expect(qwen.locator(".result-quant"), "the quant on disk is the one shown").toContainText("Q8_0");
    await expect(qwen.getByRole("button", { name: "11 quants" })).toBeVisible();
    await searchBox(page).fill("no-such-model-anywhere");
    await expect(page.getByRole("heading", { name: "No models found" })).toBeVisible();
    await expect(page.getByText("Try a shorter search.")).toBeVisible();
    await searchBox(page).fill("");
    await expect(sort).toHaveValue("trending");
    await expect(rows.first()).toContainText("Atlas-7B-GGUF");
  });

  test("sort, type, size and hardware go to the service, and clearing filters keeps the sort", async ({ page }) => {
    const sent = searches(page);
    await discover(page);
    const rows = list(page).getByRole("listitem");
    await expect(rows.first()).toContainText("Atlas-7B-GGUF", { timeout: 15000 });
    const latest = () => sent.filter((params) => !params.has("hub") && !params.has("repo")).at(-1)!;
    const bar = await page.locator(".find-filters").boundingBox();

    const sort = page.getByRole("combobox", { name: "Sort" });
    await sort.selectOption({ label: "Most downloads" });
    await expect(rows.first()).toContainText("Qwen3-1.7B-GGUF");
    await expect(rows.first()).toContainText("247k downloads");
    expect(latest().get("sort")).toBe("downloads");

    const size = page.getByRole("combobox", { name: "Size" });
    await size.selectOption({ label: "4B to 14B" });
    await expect(rows.first()).toContainText("Nimbus-9B-GGUF");
    await expect(result(page, /^Fjord-70B-GGUF$/)).toHaveCount(0);
    expect(latest().get("size"), "the hub filters by parameter count").toBe("medium");
    await expect(size).toHaveAttribute("data-active", "true");

    const type = page.getByRole("combobox", { name: "Type" });
    await type.selectOption({ label: "Images" });
    await expect(rows).toHaveText([/^Flux-Mini-GGUF/]);
    await expect(status(page)).toHaveText("1 model");
    expect(latest().get("task")).toBe("image");
    await type.selectOption({ label: "Classify" });
    await expect(page.getByRole("heading", { name: "No models found" })).toBeVisible();
    await expect(page.getByText("No model matches every filter.")).toBeVisible();

    await page.getByRole("button", { name: "Clear filters" }).click();
    await expect(size).toHaveValue("");
    await expect(type).toHaveValue("");
    await expect(sort, "sorting is not a filter: clearing keeps it").toHaveValue("downloads");
    await expect(page.getByRole("button", { name: "Clear filters" })).toHaveCount(0);

    const hardware = page.getByRole("combobox", { name: "Hardware" });
    await expect(hardware.getByRole("option", { name: "NPU" }), "no NPU choice without FastFlowLM").toHaveCount(0);
    await hardware.selectOption({ label: "Fits memory" });
    await expect(rows.first()).toContainText("Qwen3-1.7B-GGUF");
    await expect(rows, "a page holds at most 12 repositories").toHaveCount(12);
    expect(Number(latest().get("fit_bytes")), "the console sends its memory budget").toBeGreaterThan(GiB);
    await noHorizontalOverflow(page, "Discover with filters");
    expect(await page.locator(".find-filters").boundingBox(), "filters move nothing in the bar").toEqual(bar);
    await page.getByRole("button", { name: "Show more" }).click();
    await expect(result(page, /^Atlas-7B-GGUF$/), "the fewest downloads come last").toBeVisible();
    await expect(result(page, /^Fjord-70B-GGUF$/), "a model too large for this machine's memory is left out").toHaveCount(0);
  });

  test("a filter the hub can't apply says when it stopped early and searches on", async ({ page }) => {
    const pages: Record<string, unknown> = {
      "": fakePage([], "page-2", true),
      "page-2": fakePage([fakeModel({ id: "Hub-Small", gib: 1 })], "page-3", true),
      "page-3": fakePage([fakeModel({ id: "Hub-Tiny", gib: 0.5 }), fakeModel({ id: "Hub-Mini", gib: 0.7 })]),
    };
    const sent = searches(page);
    await fakeLibrary(page, (cursor) => pages[cursor ?? ""]);
    await discover(page);
    await page.getByRole("combobox", { name: "Hardware" }).selectOption({ label: "Fits memory" });
    await expect(page.getByRole("heading", { name: "No match yet" }), "an empty page is not the end of the search").toBeVisible();
    await page.getByRole("button", { name: "Search more" }).click();
    const rows = list(page).getByRole("listitem");
    await expect(rows).toHaveText([/^Hub-Small/]);
    await expect(status(page)).toHaveText("1 match so far");
    expect(sent.at(-1)!.get("cursor")).toBe("page-2");
    expect(sent.at(-1)!.has("fit_bytes"), "the next page keeps the filter").toBe(true);
    await page.getByRole("button", { name: "Show more" }).click();
    await expect(rows).toHaveCount(3);
    await expect(status(page), "the last page ends the list").toHaveText("3 models");
  });

  test("the list is one column and the search bar stays put in every state and width", async ({ page }, info) => {
    test.setTimeout(120000);
    let wait = 0;
    const many = Array.from({ length: 30 }, (_, index) => fakeModel({ id: index % 7 === 0 ? `Hub-Model-With-A-Long-Repository-Name-${index}-GGUF` : `Hub-Model-${index}`, gib: 1 + index, present: index === 3, downloads: 5000 * index, listing: index % 2 === 0 }));
    await fakeLibrary(page, async (_, url) => {
      if (wait) await new Promise((done) => setTimeout(done, wait));
      const text = url.searchParams.get("q") ?? "", repo = url.searchParams.get("repo");
      if (repo) return fakePage(many.filter((model) => model.repo === repo).map((model) => ({ ...model, metadata: "huggingface" })));
      return fakePage(text === "none" ? [] : text === "few" ? many.slice(0, 2) : many);
    });
    await discover(page);
    const bar = page.locator(".find-filters"), items = page.locator(".model-results");
    const layout = () => page.evaluate(() => {
      const box = (element: Element) => { const rect = element.getBoundingClientRect(); return [rect.x, rect.y, rect.width, rect.height].map(Math.round).join(","); };
      const controls = [...document.querySelectorAll(".find-filters > input[type=search], .find-filters > select, .find-filters > .menu-trigger")];
      return {
        bar: box(document.querySelector(".find-filters")!), controls: controls.map((control) => `${control.getAttribute("aria-label")}@${box(control)}`),
        columns: new Set([...document.querySelectorAll(".model-results > li")].filter((item) => item.getClientRects().length).map((item) => Math.round(item.getBoundingClientRect().x))).size,
        inOrder: controls.every((control, index) => { if (!index) return true; const before = controls[index - 1]!.getBoundingClientRect(), now = control.getBoundingClientRect(); return now.y > before.y || (now.y === before.y && now.x > before.x); }),
      };
    });
    const widths = info.project.name === "desktop" ? [1920, 1440, 1100, 900, 768, 390] : [page.viewportSize()!.width];
    for (const width of widths) {
      await page.setViewportSize({ width, height: 900 });
      const type = page.getByRole("combobox", { name: "Type" }), detail = page.getByRole("complementary", { name: "Model detail" });
      const closeDetail = async () => { const back = detail.getByRole("button", { name: "Back to results" }); await (await back.isVisible() ? back : detail.getByRole("button", { name: "Close detail" })).click(); await expect(detail).toHaveCount(0); };
      await expect(items.getByRole("listitem")).toHaveCount(30);
      const states: [string, Awaited<ReturnType<typeof layout>>][] = [["opening list", await layout()]];
      const record = async (state: string) => { states.push([state, await layout()]); };
      await items.getByRole("listitem").nth(1).getByRole("button", { name: "Hub-Model-1", exact: true }).click();
      await expect(detail).toBeVisible();
      await record("the detail open");
      await closeDetail();
      wait = 600;
      await type.selectOption({ label: "Chat" });
      await expect(bar).toBeVisible();
      await record("loading");
      await expect(items).toHaveAttribute("aria-busy", "false");
      wait = 0;
      await record("many results with a filter");
      await searchBox(page).fill("few");
      await expect(items.getByRole("listitem")).toHaveCount(2);
      await record("few results");
      await page.getByRole("combobox", { name: "Size" }).selectOption({ label: "Over 40B" });
      await searchBox(page).fill("none");
      await expect(page.getByRole("heading", { name: "No models found" })).toBeVisible();
      await record("every filter set and nothing found");
      await page.getByRole("button", { name: "Clear filters" }).click();
      await expect(page.getByText("Try a shorter search.")).toBeVisible();
      await record("no results");
      await searchBox(page).fill("");
      const [, first] = states[0]!;
      for (const [state, measured] of states) {
        expect(measured.bar, `${width}px, ${state}: the search bar keeps its place and size`).toBe(first.bar);
        expect(measured.controls, `${width}px, ${state}: every control keeps its place`).toEqual(first.controls);
        expect(measured.inOrder, `${width}px, ${state}: controls read in one order`).toBe(true);
        expect(measured.columns, `${width}px, ${state}: one column`).toBeLessThanOrEqual(1);
      }
      expect(states.filter(([, measured]) => measured.columns === 1).length, `${width}px: the list was measured`).toBeGreaterThanOrEqual(3);
      await noHorizontalOverflow(page, `Discover at ${width}px`);
    }
  });

  test("the detail panel reads the repository in full and lists every quant with a fit badge", async ({ page }) => {
    const sent = searches(page);
    await discover(page);
    await searchBox(page).fill("qwen3 0.6b");
    const qwen = result(page, /^Qwen3-0\.6B-GGUF$/);
    await qwen.getByRole("button", { name: "11 quants" }).click();
    const detail = page.getByRole("complementary", { name: "Model detail" });
    await expect(detail.getByRole("heading", { name: "Qwen3-0.6B-GGUF" })).toBeVisible();
    await expect(detail).toContainText("unsloth · apache-2.0");
    await expect.poll(() => sent.some((params) => params.get("repo") === "unsloth/Qwen3-0.6B-GGUF"), "opening a row reads its repository").toBe(true);
    const quants = detail.getByRole("listbox", { name: "Quants" });
    await expect(quants.getByRole("option")).toHaveCount(11);
    await expect(quants.getByRole("option", { selected: true }), "the panel opens on the quant the row offers").toContainText("Q8_0");
    await expect(quants.getByRole("option").filter({ hasText: "★" })).toHaveCount(0);
    await quants.getByRole("option", { name: /Q4_0/ }).click();
    const machine = detail.getByRole("definition").filter({ hasText: /GPU|CPU|too big/ });
    await expect(machine).toHaveText(/^(Fits in GPU memory|Runs on the CPU)$/);
    await expect(detail.getByRole("button", { name: "Download" })).toBeEnabled();
    await quants.getByRole("option", { name: /BF16/ }).click();
    await expect(quants.getByRole("option", { selected: true })).toContainText("BF16");
    await expect(machine).toHaveText("Likely too big for this machine");
    const back = detail.getByRole("button", { name: "Back to results" });
    if (await back.isVisible()) await expect(qwen).toBeHidden();
    else await expect(qwen, "the open model's row is marked").toHaveClass(/selected/);
    await largeText(page);
    await noHorizontalOverflow(page, "Find models detail");
    await (await back.isVisible() ? back : detail.getByRole("button", { name: "Close detail" })).click();
    await expect(detail).toHaveCount(0);
    await expect(qwen).toBeVisible();
  });

  test("opening a variant reads its tensor table for bits per weight and its tensor types", async ({ page }) => {
    const reads: URLSearchParams[] = [];
    await page.route("**/v1/juiced/library/tensors*", async (route) => {
      const params = new URL(route.request().url()).searchParams;
      reads.push(params);
      if (params.get("file")?.includes("Q2_K")) return route.fulfill({ status: 502, json: { error: { message: "Hugging Face did not return this model's tensor table. Retry.", code: "library_tensors_unread" } } });
      await route.fulfill({ json: { repo: params.get("repo"), file: params.get("file"), resident_bytes: 4200, size_basis: "exact", tensors: {
        bits_per_weight: 4.83, parameters: 600000, bytes: 362250, tensors: 310, output: "Q6_K", table_tensors: 0, table_bytes: 0, unknown_types: [42],
        types: [{ type: "Q4_K", tensors: 196, bytes: 257198, percent: 71 }, { type: "Q6_K", tensors: 29, bytes: 94185, percent: 26 }, { type: "F32", tensors: 85, bytes: 10867, percent: 3 }] } } });
    });
    await discover(page);
    await searchBox(page).fill("qwen3 0.6b");
    await result(page, /^Qwen3-0\.6B-GGUF$/).getByRole("button", { name: "11 quants" }).click();
    const detail = page.getByRole("complementary", { name: "Model detail" });
    const quants = detail.getByRole("listbox", { name: "Quants" });
    await quants.getByRole("option", { name: /Q4_K_M/ }).click();
    const weights = detail.getByRole("definition").filter({ hasText: "bpw" });
    await expect(weights).toHaveText("4.83 bpw, mostly Q4_K (71%), Q6_K output; uses ggml type 42, unknown to Juiced");
    await expect(detail.getByRole("list", { name: "Tensor types by size" }).getByRole("listitem")).toHaveCount(3);
    await expect(detail.getByRole("img", { name: /^Q4_K: 71% of the model's bytes/ })).toBeVisible();
    await expect(quants.getByRole("option", { name: /Q4_K_M/ })).toContainText("4.83 bpw");
    await expect(quants.getByRole("option", { name: /Q5_K_M/ }), "an unread variant shows no bits").not.toContainText("bpw");
    const read = reads.map((params) => params.get("file"));
    expect(read, "the clicked variant is read").toContain("Qwen3-0.6B-Q4_K_M.gguf");
    expect(read.filter((file) => file !== "Qwen3-0.6B-Q4_K_M.gguf" && file !== "Qwen3-0.6B-Q8_0.gguf"), "only the variants opened are read").toEqual([]);
    expect(reads.every((params) => params.get("repo") === "unsloth/Qwen3-0.6B-GGUF")).toBe(true);
    await quants.getByRole("option", { name: /Q2_K/ }).click();
    await expect(weights).toContainText("bpw unknown");
    const count = reads.length;
    await weights.getByRole("button", { name: "Retry" }).click();
    await expect.poll(() => reads.length).toBe(count + 1);
    await noHorizontalOverflow(page, "Find models detail");
  });

  test("a search finds an exact repository, a known layout by its file set and speech models by name", async ({ page }) => {
    await discover(page);
    await searchBox(page).fill("fixture-labs/Hidden-Exact-GGUF");
    await expect(list(page).getByRole("listitem").first(), "an unlisted repository typed in full comes first").toContainText("Hidden-Exact-GGUF", { timeout: 15000 });

    await searchBox(page).fill("kokoro");
    const onnx = result(page, /^kokoro-onnx$/);
    await expect(onnx, "the known Kokoro layout, though no listing page carries it").toBeVisible({ timeout: 15000 });
    await expect(onnx.getByRole("button", { name: /^Download kokoro-onnx/ })).toBeVisible();
    const gguf = result(page, /^Kokoro-82M-GGUF$/);
    await expect(gguf.getByRole("img", { name: "No engine runs this" }), "a speech GGUF no engine runs is not offered as runnable").toBeVisible();
    await expect(gguf.getByRole("button", { name: /^Download/ })).toHaveCount(0);
    await gguf.getByRole("button", { name: "Kokoro-82M-GGUF", exact: true }).click();
    const detail = page.getByRole("complementary", { name: "Model detail" });
    await expect(detail.getByText("No Juiced engine runs this model's files.")).toBeVisible({ timeout: 15000 });
    await expect(detail.getByRole("button", { name: "Download" })).toBeDisabled();
    await (await detail.getByRole("button", { name: "Back to results" }).isVisible() ? detail.getByRole("button", { name: "Back to results" }) : detail.getByRole("button", { name: "Close detail" })).click();

    await searchBox(page).fill("whisper");
    const whisper = result(page, /^whisper\.cpp$/);
    await expect(whisper).toBeVisible({ timeout: 15000 });
    await expect(whisper).toContainText("Speech to text");
  });

  test("an engine whose format the hub can't filter lists repositories by the files it loads and says how", async ({ page }) => {
    const sent = searches(page);
    await discover(page);
    const engine = page.getByRole("combobox", { name: "Engine" });
    await engine.selectOption("whisper.cpp");
    const rows = list(page).getByRole("listitem");
    await expect(rows).toHaveText([/^Dictation-Small-GGML/], { timeout: 15000 });
    await expect(rows.first()).toContainText("Speech to text");
    expect(sent.at(-1)!.get("engine")).toBe("whisper.cpp");
    await page.getByRole("button", { name: "About this engine's search" }).click();
    await expect(page.getByText(/Juiced lists repositories tagged whisper\.cpp/)).toBeVisible();
    await page.keyboard.press("Escape");
    await engine.selectOption("moonshine");
    await expect(page.getByRole("heading", { name: "No models found" })).toBeVisible({ timeout: 15000 });
    await expect(page.getByText(/Hugging Face can't filter by Moonshine's layout/), "an empty page says why").toBeVisible();
  });

  test("a repository publishing its bitrates on branches opens on the best fit once read", async ({ page }) => {
    const branched = { ...fakeModel({ id: "Bits-exl3", gib: 2, listing: true }), task: "chat", metadata: "listing", quants: [], estimate: null, branches: ["3.0bpw", "4.0bpw"] };
    const opened = { ...fakeModel({ id: "Bits-exl3", gib: 2 }), quants: ["3.0bpw", "4.0bpw"].map((label, index) => ({ label, kind: "checkpoint", engine: "exllamav3", engines: ["exllamav3"], revision: `${index + 1}`.repeat(40), file: "config.json", parts: 1, bytes: (index + 2) * GiB, pullable: true, sha256: null, local: { present: false }, jobs: [], files: [{ file: "config.json", bytes: 700, member: "config.json" }] })) };
    await fakeLibrary(page, (_cursor, url) => fakePage([url.searchParams.has("repo") ? opened : branched]));
    await discover(page);
    const row = result(page, /^Bits-exl3$/);
    await expect(row).toContainText("2 bitrates on branches", { timeout: 15000 });
    await row.getByRole("button", { name: "View Bits-exl3" }).click();
    const detail = page.getByRole("complementary", { name: "Model detail" });
    await expect(detail.getByRole("listbox", { name: "Quants" }).getByRole("option", { selected: true })).toContainText(/bpw/, { timeout: 15000 });
  });

  test("the detail offers a vision projector and an n-gram table, and a download sends the choices", async ({ page }) => {
    const pulls: any[] = [];
    await page.route("**/v1/juiced/library/pull", async (route) => {
      pulls.push(route.request().postDataJSON());
      await route.fulfill({ status: 503, json: { error: { code: "e2e_stopped", message: "Stopped by the test." } } });
    });
    await discover(page);
    const detail = page.getByRole("complementary", { name: "Model detail" });
    await searchBox(page).fill("vision-chat");
    await result(page, /^Vision-Chat-GGUF$/).getByRole("button", { name: "Vision-Chat-GGUF", exact: true }).click();
    await detail.getByRole("listbox", { name: "Quants" }).getByRole("option", { name: /Q8_0/ }).click();
    const projector = detail.getByRole("combobox", { name: "Vision projector" });
    const downloadSize = detail.locator(".facts > div").filter({ has: page.getByRole("term").filter({ hasText: /^Download$/ }) });
    await expect(projector, "the first matched projector is the default").toHaveValue("mmproj-Vision-Chat-BF16.gguf", { timeout: 15000 });
    await expect(projector.getByRole("option")).toHaveText(["BF16 · 851.0 MiB", "F16 · 851.0 MiB", "None (text only)"]);
    await detail.getByRole("button", { name: "Download" }).click();
    await expect.poll(() => pulls.length).toBe(1);
    expect(pulls[0], "the default projector is the service's own pick").toMatchObject({ repo: "fixture-labs/Vision-Chat-GGUF", file: "Vision-Chat-Q8_0.gguf" });
    expect(pulls[0].skip_projector).toBeUndefined();
    await expect(downloadSize, "the download counts the projector").toContainText("5.0 GiB");
    await projector.selectOption("");
    await expect(downloadSize).toHaveCount(0);
    await detail.getByRole("button", { name: "Download" }).click();
    await expect.poll(() => pulls.length).toBe(2);
    expect(pulls[1]).toMatchObject({ file: "Vision-Chat-Q8_0.gguf", skip_projector: true });
    await noHorizontalOverflow(page, "Vision detail");

    await (await detail.getByRole("button", { name: "Back to results" }).isVisible() ? detail.getByRole("button", { name: "Back to results" }) : detail.getByRole("button", { name: "Close detail" })).click();
    await searchBox(page).fill("qwen4-mini");
    await result(page, /^Qwen4-Mini-GSQ-GGUF$/).getByRole("button", { name: "Qwen4-Mini-GSQ-GGUF", exact: true }).click();
    const table = detail.getByRole("combobox", { name: "N-gram table" });
    await expect(table).toHaveValue("ngram/Qwen4-Mini-ngram-BF16.gguf", { timeout: 15000 });
    await expect(table.getByRole("option")).toHaveText(["BF16 · 38.1 GiB", "Q8_0 · 20.3 GiB"]);
    await expect(detail.getByText("Read from disk"), "the table needs disk space, not memory").toBeVisible();
    const quants = detail.getByRole("listbox", { name: "Quants" });
    await quants.getByRole("option", { name: /IQ3_S/ }).click();
    await expect(quants.getByRole("option", { selected: true }), "the size and fit leave the table out").toContainText("15.5 GiB");
    await expect(detail.getByRole("definition").filter({ hasText: /CPU|GPU|too big/ })).toHaveText("Runs on the CPU");
    await table.selectOption("ngram/Qwen4-Mini-ngram-Q8_0.gguf");
    await detail.getByRole("button", { name: "Download" }).click();
    await expect.poll(() => pulls.length).toBe(3);
    expect(pulls[2]).toMatchObject({ repo: "fixture-labs/Qwen4-Mini-GSQ-GGUF", files: ["Qwen4-Mini-GSQ-IQ3_S-00001-of-00002.gguf", "ngram/Qwen4-Mini-ngram-Q8_0.gguf"] });
    await noHorizontalOverflow(page, "Table detail");
  });

  test("picking a quant keeps its row and the results in place", async ({ page }) => {
    let full = 0;
    await page.route("**/v1/juiced/library/search*", async (route) => {
      const url = new URL(route.request().url());
      const hub = url.searchParams.get("hub") !== "false" && !url.searchParams.has("repo");
      // A slow refresh leaves time to see a status line or dimming that would move the results.
      if (hub && full > 0) await new Promise((done) => setTimeout(done, 400));
      const response = await route.fetch();
      const body = await response.json();
      if (hub) full++;
      for (const model of body.data) {
        if (model.repo !== "unsloth/Qwen3-0.6B-GGUF") continue;
        const twins = model.quants.map((quant: any) => ({ ...quant, file: `mtp/${quant.file.replace(".gguf", "-MTP.gguf")}`, bytes: quant.bytes === null ? null : quant.bytes + 1, sha256: null, local: { present: false }, jobs: [] }));
        model.quants = [...model.quants, ...twins];
        model.quants[0].jobs = [{ id: "e2e-job", state: "downloading", downloaded_bytes: 1, expected_bytes: model.quants[0].bytes }];
      }
      await route.fulfill({ response, json: body });
    });
    await discover(page);
    await searchBox(page).fill("qwen3");
    const qwen = result(page, /^Qwen3-0\.6B-GGUF$/);
    await expect(qwen).toBeVisible({ timeout: 15000 });
    const top = async (locator: Locator) => (await locator.boundingBox())!.y;
    await expect.poll(() => full).toBeGreaterThan(0);
    await expect(page.getByText("Searching Hugging Face…")).toHaveCount(0);
    const seen = new Set<string>(), refreshes = full;
    while (full < refreshes + 2) { const box = (await qwen.boundingBox())!; seen.add(`${box.y},${box.height}`); expect(await page.getByText("Searching Hugging Face…").count()).toBe(0); await page.waitForTimeout(50); }
    expect([...seen], "a refresh moves and resizes no row").toHaveLength(1);
    await qwen.getByRole("button", { name: "22 quants" }).click();
    const quants = page.getByRole("complementary", { name: "Model detail" }).getByRole("listbox", { name: "Quants", exact: true });
    await expect(quants.getByRole("option")).toHaveCount(22);
    // The listing names quants without sizes; the opened repository's sizes order the rows.
    await expect(quants.getByRole("option").first()).toContainText("Qwen3-0.6B-Q2_K");
    for (const index of [15, 9, 20, 14]) {
      const option = quants.getByRole("option").nth(index);
      await option.scrollIntoViewIfNeeded();
      const before = await top(option), height = await quants.evaluate((element) => element.scrollHeight);
      await option.click();
      await expect(option).toHaveAttribute("aria-selected", "true");
      await expect(quants.getByRole("option", { selected: true })).toHaveCount(1);
      expect(await top(option)).toBe(before);
      // Selecting changes no row's height, whatever the font's widths.
      expect(await quants.evaluate((element) => element.scrollHeight)).toBe(height);
    }
    await expect(quants.getByRole("option", { selected: true })).toContainText(/Qwen3-0\.6B-.+/);
  });

  test("a listed model downloads from its detail, a download can be cancelled, and Remove deletes what it added", async ({ page, request }) => {
    test.setTimeout(150000);
    const service = api(request);
    const repo = "fixture-labs/Tiny-Chat-GGUF", added = "Tiny-Chat-Q8_0";
    const exact = await service.json<any>(`/v1/juiced/library/search?repo=${encodeURIComponent(repo)}`);
    const digest = (label: string): string => exact.data[0].quants.find((quant: any) => quant.label === label).sha256;
    const onDisk = async (label: string) => (await service.artifacts()).artifacts.some((item: any) => item.id === digest(label));
    const cleanup = async () => {
      await service.removePulls(repo);
      await removeDownloaded(service, added, async () => digest("Q8_0"));
      await expect.poll(async () => { try { await service.removeArtifact(digest("Q4_K_M")); return true; } catch { return false; } }, { timeout: 15000 }).toBe(true);
    };
    await cleanup();
    await service.installEngine();
    try {
      await discover(page);
      await searchBox(page).fill("tiny-chat");
      const tiny = result(page, /^Tiny-Chat-GGUF$/);
      await expect(tiny.getByRole("button", { name: /^(View|Download) Tiny-Chat-GGUF/ }), "a cached repository offers its download; a listed one, its detail").toBeVisible({ timeout: 15000 });
      await expect(tiny.getByText("✓ On disk", { exact: true })).toHaveCount(0);
      await tiny.getByRole("button", { name: "Tiny-Chat-GGUF", exact: true }).click();
      const detail = page.getByRole("complementary", { name: "Model detail" });
      const quants = detail.getByRole("listbox", { name: "Quants" });
      // Narrow layouts show the detail in place of the list.
      const listShown = async () => !await detail.getByRole("button", { name: "Back to results" }).isVisible();
      await quants.getByRole("option", { name: /Q4_K_M/ }).click();
      await expect(quants.getByRole("option", { selected: true }), "the detail has exact sizes").toContainText("256.0 KiB");

      await detail.getByRole("button", { name: "Download" }).click();
      await expect(page.getByRole("status").filter({ hasText: "Downloading Tiny-Chat-GGUF Q4_K_M." })).toBeVisible();
      const cancel = detail.getByRole("button", { name: "Cancel download" });
      await expect(cancel).toBeVisible({ timeout: 10000 });
      await cancel.click();
      await expect(page.getByRole("status").filter({ hasText: "Cancelled the download of Tiny-Chat-GGUF Q4_K_M." })).toBeVisible();
      await expect(detail.getByRole("button", { name: "Download" }), "a cancelled download can start again").toBeEnabled({ timeout: 15000 });
      await expect.poll(async () => (await service.json<any>("/v1/juiced/library/pulls")).data.filter((pull: any) => pull.repo === repo)).toEqual([]);

      // These bytes are not a model, so the download finishes without one and Remove takes the files back.
      await detail.getByRole("button", { name: "Download" }).click();
      await expect(detail.getByText("Juiced can't tell which engine runs this file.")).toBeVisible({ timeout: 30000 });
      await detail.getByRole("button", { name: "Remove", exact: true }).click();
      await expect(page.getByRole("status").filter({ hasText: "Removed Tiny-Chat-GGUF Q4_K_M." })).toBeVisible();
      await expect(detail.getByRole("button", { name: "Download" })).toBeEnabled({ timeout: 15000 });
      await expect.poll(() => onDisk("Q4_K_M"), { timeout: 10000 }).toBe(false);

      await quants.getByRole("option", { name: /Q8_0/ }).click();
      await detail.getByRole("button", { name: "Download" }).click();
      await expect(detail.getByRole("button", { name: "Open model" })).toBeVisible({ timeout: 60000 });
      if (await listShown()) await expect(tiny.getByText("✓ On disk", { exact: true })).toBeVisible();
      await detail.getByRole("button", { name: "Remove", exact: true }).click();
      const confirm = page.getByRole("dialog", { name: `Remove ${added}?` });
      await expect(confirm).toContainText("Deletes 1 file and frees 96.0 KiB.");
      await confirm.getByRole("button", { name: "Remove model", exact: true }).click();
      await expect(page.getByRole("status").filter({ hasText: `Removed ${added}.` })).toBeVisible();
      await expect(detail.getByRole("button", { name: "Download" }), "a removed quant can be downloaded again").toBeEnabled({ timeout: 15000 });
      if (await listShown()) await expect(tiny.getByText("✓ On disk", { exact: true })).toHaveCount(0);
      await expect.poll(() => onDisk("Q8_0"), { timeout: 10000 }).toBe(false);
    } finally { await cleanup(); }
  });
});

async function view(page: Page, name: "Installed" | "Downloads") {
  await open(page);
  await modelsView(page, name);
}
const table = (page: Page) => page.getByRole("table", { name: "Registered models" });
/** A disposable owned cache repository, so each browser project deletes its own files. */
async function disposableRepo(hub: string, project: string) {
  const repo = `models--e2e--Disposable-${project}-GGUF`;
  const revision = "abcdefabcdefabcdefabcdefabcdefabcdefabcd";
  const snapshot = resolve(hub, repo, "snapshots", revision);
  const blob = resolve(hub, repo, "blobs", "d".repeat(64));
  await mkdir(snapshot, { recursive: true });
  await mkdir(dirname(blob), { recursive: true });
  await writeFile(blob, new Uint8Array(4096));
  await symlink(relative(snapshot, blob), resolve(snapshot, "Disposable-Q4_K_M.gguf")).catch(() => undefined);
  return { name: `Disposable-${project}-GGUF`, file: resolve(snapshot, "Disposable-Q4_K_M.gguf"), blob };
}

test.describe("Installed files", () => {
  test("files on disk are models, a file that can't be one says why, and Remove says what it deletes or why it can't", async ({ page, request }, info) => {
    test.setTimeout(90000);
    const service = api(request);
    const fixture = await service.source() as any;
    const q4 = "Qwen3-4B-Instruct-2507-Q4_K_M", q8 = "Qwen3-4B-Instruct-2507-Q8_0";
    const twin = `e2e.twin-${info.project.name}`, locked = `e2e.locked-${info.project.name}`;
    await service.installEngine();
    await service.json("/v1/juiced/library/local?fresh=true");
    await expect.poll(async () => (await service.model(q8))?.policy, { timeout: 30000, message: "the service registers the file by itself" }).toBe("disabled");
    await expect.poll(async () => (await service.model(q4))?.policy, { timeout: 30000 }).toBe("disabled");
    const cache = `${fixture.cache_hub}/models--unsloth--Qwen3-4B-Instruct-2507-GGUF/snapshots/a6f3b0d5c1e2a4b7c9d8e0f1a2b3c4d5e6f70812`;
    await service.register({ id: twin, model_file: `${cache}/${q8}.gguf`, command: fixture.command, args: fixture.args });
    await service.register({ id: locked, model_file: `${fixture.library_root}/huggingface/hub/models--TheDrummer--Skyfall-31B-v4.2-GGUF/snapshots/d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f607/Skyfall-31B-v4.2-IQ4_NL.gguf`, command: fixture.command, args: fixture.args });
    try {
      await view(page, "Installed");
      await expect(page.getByText(/ GiB on disk/)).toBeVisible();
      await expect(page.getByRole("button", { name: /not added/i }), "no file waits to be added").toHaveCount(0);
      const failures = page.locator(".install-failures");
      await expect(failures).toContainText("on disk");
      await expect(failures, "a model too large for the memory budget says so").toContainText("memory budget");
      await largeText(page);
      await noHorizontalOverflow(page, "Installed");
      await page.evaluate(() => { document.documentElement.style.fontSize = ""; });

      const inspector = await openModel(page, q4);
      await expect(inspector.getByRole("radio", { name: "Disabled" })).toHaveAttribute("aria-checked", "true");
      const quants = inspector.getByRole("region", { name: "Quants", exact: true }).getByRole("list", { name: "Quants of Qwen3-4B-Instruct-2507-GGUF" });
      await expect(quants.getByRole("listitem").filter({ hasText: "Q8_0" }).first()).toContainText("Disabled");
      await inspector.getByRole("tab", { name: "Manage" }).click();
      await expect(inspector.getByRole("list", { name: "Model files" })).toContainText(`${q4}.gguf`);
      await expect(inspector).toContainText(cache.split("/snapshots/")[0]!);
      await inspector.getByRole("button", { name: "Remove model", exact: true }).click();
      const confirm = page.getByRole("dialog", { name: `Remove ${q4}?` });
      await expect(confirm).toContainText("Deletes 1 file and frees 2.3 GiB. Its settings go too.");
      await confirm.getByRole("button", { name: "Cancel" }).click();
      await closeInspector(page);

      const shared = await openModel(page, q8);
      await shared.getByRole("tab", { name: "Manage" }).click();
      await shared.getByRole("button", { name: "Remove model", exact: true }).click();
      const keeps = page.getByRole("dialog", { name: `Remove ${q8}?` });
      await expect(keeps).toContainText("Deletes no files. Its settings go too.");
      await expect(keeps).toContainText(`${q8}.gguf stays. ${twin} uses it.`);
      await largeText(page);
      await noHorizontalOverflow(page, "Remove confirmation");
      await page.evaluate(() => { document.documentElement.style.fontSize = ""; });
      await keeps.getByRole("button", { name: "Cancel" }).click();
      await closeInspector(page);

      const refused = await openModel(page, locked);
      await refused.getByRole("tab", { name: "Manage" }).click();
      await expect(refused.getByRole("button", { name: "Remove model", exact: true })).toBeDisabled();
      await expect(refused).toContainText("Skyfall-31B-v4.2-IQ4_NL.gguf is in a read-only folder");
      await expect(refused).toContainText("Set the model to Disabled to keep it out of use.");
      await closeInspector(page);
      expect(await service.model(q4), "cancelled removals change nothing").toBeTruthy();
      expect(existsSync(`${cache}/${q4}.gguf`)).toBe(true);
    } finally { await service.remove(twin); await service.remove(locked); }
  });

  test("removing a model deletes the files only it uses after one confirmation", async ({ page, request }, info) => {
    const service = api(request);
    const fixture = await service.source() as any;
    const disposable = await disposableRepo(fixture.cache_hub, info.project.name);
    const id = `e2e.disposable-${info.project.name}`;
    await service.register({ id, model_file: disposable.file, command: fixture.command, args: fixture.args });
    try {
      await open(page);
      const inspector = await openModel(page, id);
      await inspector.getByRole("tab", { name: "Manage" }).click();
      await expect(inspector.getByRole("list", { name: "Model files" })).toContainText("Disposable-Q4_K_M.gguf");
      await inspector.getByRole("button", { name: "Remove model", exact: true }).click();
      const confirm = page.getByRole("dialog", { name: `Remove ${id}?` });
      await expect(confirm).toContainText("Deletes 1 file and frees 4.0 KiB. Its settings go too.");
      await confirm.getByRole("button", { name: "Remove model", exact: true }).click();
      await expect(page.getByRole("status").filter({ hasText: `Removed ${id}. Freed 4.0 KiB.` })).toBeVisible();
      await expect(inspector).toHaveCount(0);
      await expect(table(page).getByRole("button", { name: id, exact: true })).toHaveCount(0);
      expect(await service.model(id)).toBeUndefined();
      expect(existsSync(disposable.file)).toBe(false);
      expect(existsSync(disposable.blob)).toBe(false);
    } finally { await service.remove(id); }
  });
  test("selected models are removed together after one confirmation that names the one that stays", async ({ page, request }, info) => {
    const service = api(request);
    const fixture = await service.source() as any;
    const project = info.project.name;
    const [a, b] = await disposableFiles(fixture.cache_hub, `Bulk-${project}-GGUF`, ["Bulk-Q4_K_M.gguf", "Bulk-Q8_0.gguf"]);
    const ids = [`e2e.bulk-a-${project}`, `e2e.bulk-b-${project}`], locked = `e2e.bulk-locked-${project}`;
    await service.register({ id: ids[0], model_file: a!.file, command: fixture.command, args: fixture.args });
    await service.register({ id: ids[1], model_file: b!.file, command: fixture.command, args: fixture.args });
    await service.register({ id: locked, model_file: `${fixture.library_root}/huggingface/hub/models--TheDrummer--Skyfall-31B-v4.2-GGUF/snapshots/d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f607/Skyfall-31B-v4.2-IQ4_NL.gguf`, command: fixture.command, args: fixture.args });
    try {
      await view(page, "Installed");
      await showAllModels(page);
      if (project === "desktop") {
        const disk = table(page).getByRole("button", { name: "Disk", exact: true });
        await disk.click();
        await disk.click();
        await expect(table(page).getByRole("columnheader", { name: /Disk/ })).toHaveAttribute("aria-sort", "descending");
        await expect(table(page).getByRole("row").filter({ hasText: ids[0]! }).getByRole("cell").nth(4)).toHaveText("4.0 KiB");
      }
      for (const id of [...ids, locked]) await table(page).getByLabel(`Select ${id}`, { exact: true }).check();
      const bar = page.getByRole("toolbar", { name: "Selected models" });
      await bar.getByRole("button", { name: "Remove…" }).click();
      const confirm = page.getByRole("dialog", { name: "Remove 2 models?" });
      await expect(confirm.getByRole("list", { name: "Models to remove" })).toContainText(ids[0]!);
      await expect(confirm.getByRole("list", { name: "Models to remove" })).toContainText(ids[1]!);
      await expect(confirm).toContainText("Deletes 2 files and frees 8.0 KiB. Their settings go too.");
      await expect(confirm).toContainText(`${locked}: Skyfall-31B-v4.2-IQ4_NL.gguf is in a read-only folder`);
      await noHorizontalOverflow(page, "Bulk remove confirmation");
      await confirm.getByRole("button", { name: "Remove 2 models" }).click();
      await expect(toasts(page).getByRole("status").filter({ hasText: "Removed 2 models and freed 8.0 KiB." })).toBeVisible();
      await expect(confirm).toHaveCount(0);
      for (const id of ids) await expect(table(page).getByRole("button", { name: id, exact: true })).toHaveCount(0);
      expect(await service.model(locked), "the refused model stays").toBeTruthy();
      expect([existsSync(a!.blob), existsSync(b!.blob)]).toEqual([false, false]);
    } finally { for (const id of [...ids, locked]) await service.remove(id); }
  });
});

test.describe("Downloads", () => {
  test("a URL download needs only the link, reads its size, retries, and a file that is not a model is deleted under Storage", async ({ page, request }, info) => {
    const service = api(request);
    const fixture = await service.source();
    const name = `weights-${info.project.name}`;
    const url = new URL(fixture.source_url);
    url.pathname = `/unstable/${name}.gguf`;
    await service.removeArtifact(fixture.sha256);
    await open(page);
    await modelsView(page, "Discover");
    await page.getByRole("button", { name: "Add a model file" }).click();
    await page.getByRole("menuitem", { name: "Download from a URL…" }).click();
    const dialog = page.getByRole("dialog", { name: "Download from a URL" });
    await expect(dialog.getByRole("textbox")).toHaveCount(2);
    await expect(dialog.getByRole("button", { name: "Start download" })).toBeDisabled();
    await dialog.getByLabel("Download URL").fill(url.href);
    await dialog.getByLabel("SHA256").fill("not-a-checksum");
    await dialog.getByRole("button", { name: "Start download" }).click();
    await expect(dialog.getByRole("alert")).toContainText("SHA256");
    await dialog.getByLabel("SHA256").fill("");
    const started = page.waitForRequest((outgoing) => outgoing.method() === "POST" && new URL(outgoing.url()).pathname === "/v1/juiced/artifacts/pull");
    await dialog.getByRole("button", { name: "Start download" }).click();
    expect((await started).postDataJSON().download).toEqual({ source_url: url.href });
    await expect(dialog).toHaveCount(0);
    await expect(page.getByRole("status").filter({ hasText: "Download started. Follow it under Downloads." })).toBeVisible();
    await expect(modelsTab(page, "Downloads")).toHaveAttribute("aria-selected", "true");
    const row = page.getByRole("list", { name: "Download list" }).getByRole("listitem", { name: `${name}.gguf` });
    await expect(row).toContainText("unverified");
    await expect(row.getByRole("button", { name: "Retry" })).toBeVisible({ timeout: 15000 });
    await expect(row.getByRole("progressbar", { name: `${name}.gguf progress` })).toBeVisible();
    await expect(row).toContainText(/of 256\.0 KiB/);
    await noHorizontalOverflow(page, "Downloads");
    await row.getByRole("button", { name: "Retry" }).click();
    await expect(row).toHaveCount(0, { timeout: 15000 });
    await expect(modelsTab(page, "Downloads")).toHaveText("Downloads", { timeout: 10000 });

    // The fixture bytes are not a model, so the file is listed under Storage, where it can be deleted.
    await navigate(page, "Engines & hardware");
    await page.getByRole("tablist", { name: "Engines & hardware views" }).getByRole("tab", { name: "Storage" }).click();
    const item = page.getByRole("list", { name: "Reclaimable items" }).getByRole("listitem", { name: `${name}.gguf` });
    await expect(item).toContainText("Not a model");
    await item.getByRole("checkbox").check();
    await page.getByRole("region", { name: "Reclaim space" }).getByRole("button", { name: /^Review/ }).click();
    await page.getByRole("dialog", { name: "Delete these files?" }).getByRole("button", { name: "Delete 1 item" }).click();
    await expect(item).toHaveCount(0);
    await expect.poll(async () => (await service.artifacts()).artifacts.some((item: any) => item.id === fixture.sha256), { timeout: 10000 }).toBe(false);
  });

  test("a download whose connection dropped resumes as the same download", async ({ page }) => {
    const pull = { pull: "dropped1", state: "failed", error: "artifact_network", repo: "unsloth/Big-GGUF", label: "Q6_K", revision: "main",
      files: [{ file: "Big-Q6_K.gguf", bytes: 1048576, state: "failed", job: null, downloaded_bytes: 0, source_url: "https://huggingface.co/unsloth/Big-GGUF/resolve/main/Big-Q6_K.gguf", error: "artifact_network" }],
      then: { kind: "add", policy: "on_demand", state: "failed", error: "download_failed", message: "The download didn't finish." } };
    await page.route("**/v1/juiced/library/pulls", (route) => route.fulfill({ json: { schema_version: 1, data: [pull] } }));
    const posts: unknown[] = [];
    await page.route("**/v1/juiced/library/pulls/dropped1", (route) => { posts.push(route.request().postDataJSON()); return route.fulfill({ json: { ...pull, state: "downloading" } }); });
    await view(page, "Downloads");
    const row = page.getByRole("list", { name: "Download list" }).getByRole("listitem").filter({ hasText: "Big-GGUF" });
    await expect(row.getByRole("button", { name: "Resume" })).toBeVisible();
    await row.getByRole("button", { name: "Resume" }).click();
    await expect.poll(() => posts).toEqual([{ action: "resume" }]);
  });

  test("unfinished files are summarised without actions", async ({ page }) => {
    await view(page, "Downloads");
    await expect(page.getByText(/1 unfinished file holds/)).toBeVisible();
    await largeText(page);
    await noHorizontalOverflow(page, "Downloads");
  });
});
