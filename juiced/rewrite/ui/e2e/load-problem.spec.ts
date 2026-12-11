import type { Page } from "@playwright/test";
import { capture, expect, modelId, openModel, open, test, toasts } from "./support";

const support = {
  engine: "llama.cpp", display: "llama.cpp", backend: "vulkan", package: "llama.cpp-b13046", version: "llama.cpp-b13046",
  architecture: "qwen9", kind: "architecture", detail: "qwen9",
  log_line: "llama_model_load: error loading model: error loading model architecture: unknown model architecture: 'qwen9'",
  model: modelId, failed_at_unix_ms: 1765324800000,
  message: "This llama.cpp build (version b13046) can't run qwen9. A newer build may.",
  update: { tag: "llama.cpp-b13146", tested: false }, tested_tag: "llama.cpp-b13046", updates_checked: true,
  alternatives: [{ engine: "ik_llama.cpp", display: "ik_llama.cpp", installed: false }],
};

async function patchCatalog(page: Page, patch: Record<string, unknown>) {
  await page.route("**/v1/juiced/catalog", async (route) => {
    let response, body;
    try { response = await route.fetch(); body = await response.json(); } catch { return route.abort().catch(() => undefined); }
    for (const model of body.data ?? []) if (model.id === modelId) Object.assign(model, patch);
    await route.fulfill({ response, json: body }).catch(() => undefined);
  });
}

async function recordLoads(page: Page) {
  const loads: unknown[] = [];
  await page.route(/\/v1\/load$/, async (route) => {
    loads.push(route.request().postDataJSON());
    await route.fulfill({ status: 503, json: { error: { code: "resident_budget", message: "Not enough memory for this model." } } });
  });
  return loads;
}

test("an engine build that refused a model offers its update and a try-anyway load", async ({ page }) => {
  await patchCatalog(page, { engine_support: support });
  const installs: unknown[] = [];
  await page.route(/\/v1\/juiced\/engines\/install$/, async (route) => {
    installs.push(route.request().postDataJSON());
    await route.fulfill({ json: { already_installed: true, package: "llama.cpp-b13146" } });
  });
  const loads = await recordLoads(page);
  await open(page);
  const inspector = await openModel(page, modelId);
  const notice = inspector.getByRole("alert").filter({ hasText: "can't run qwen9" });
  await expect(notice).toContainText("This llama.cpp build (version b13046) can't run qwen9. A newer build may.");
  await expect(notice).toContainText("b13146 is the newest published build. Juiced was tested with b13046.");
  await capture(page, "load-problem-engine", async () => { await expect(notice).toBeVisible(); });

  await notice.getByText("Engine log").click();
  await expect(notice.locator("code")).toContainText("unknown model architecture: 'qwen9'");

  await notice.getByRole("button", { name: "Update llama.cpp to b13146" }).click();
  await expect(toasts(page).getByRole("status")).toContainText(`Updated llama.cpp to b13146. Load ${modelId} again.`);
  expect(installs).toEqual([expect.objectContaining({ engine: "llama.cpp", backend: "vulkan", tag: "llama.cpp-b13146" })]);

  await notice.getByRole("button", { name: "Try anyway" }).click();
  await expect.poll(() => loads).toEqual([{ model: modelId, load_anyway: true }]);
});

test("with no newer build the notice names the other engines that read the files", async ({ page }) => {
  await patchCatalog(page, { engine_support: { ...support, update: null, message: "This llama.cpp build (version b13046) can't run qwen9. No newer build is published. ik_llama.cpp can also run this model's files." } });
  await open(page);
  const inspector = await openModel(page, modelId);
  const notice = inspector.getByRole("alert").filter({ hasText: "can't run qwen9" });
  await expect(notice).toContainText("No newer build is published.");
  await expect(notice).toContainText("To use it, install it under Engines, then add this model again with that engine.");
  await expect(notice.getByRole("button", { name: /^Update/ })).toHaveCount(0);
  await notice.getByRole("button", { name: "Open ik_llama.cpp" }).click();
  await expect(page.getByRole("table", { name: "Engines" })).toBeVisible();
});

test("a memory-estimate refusal offers load anyway with its warning", async ({ page }) => {
  await patchCatalog(page, { error: "resident_budget" });
  const loads = await recordLoads(page);
  await open(page);
  const inspector = await openModel(page, modelId);
  const refusal = inspector.getByRole("alert").filter({ has: page.getByRole("button", { name: "Load anyway" }) });
  await expect(refusal).toContainText("The estimate can be wrong, but past it the system may swap or the engine may fail.");
  await capture(page, "load-problem-memory", async () => { await expect(refusal).toBeVisible(); });
  await refusal.getByRole("button", { name: "Load anyway" }).click();
  await expect.poll(() => loads).toEqual([{ model: modelId, load_anyway: true }]);
});

test("a model loaded past the estimate shows what it overruled", async ({ page }) => {
  await patchCatalog(page, { loaded: true, forced_load: { reasons: ["memory_estimate"], reservation_bytes: 12 * 1024 ** 3, free_bytes: 9 * 1024 ** 3, forced_at_unix_ms: 1765324800000 } });
  await open(page);
  const inspector = await openModel(page, modelId);
  await expect(inspector).toContainText("Loaded anyway, past the memory estimate (12.0 GiB needed, 9.0 GiB free).");
});
