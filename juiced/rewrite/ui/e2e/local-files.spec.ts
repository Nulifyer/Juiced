import type { Locator, Page } from "@playwright/test";
import { api, expect, modelsView, open, test } from "./support";

async function addFrom(detail: Locator, id: string) {
  await detail.getByLabel("Model name").fill(id);
  await expect(detail.getByRole("radio", { name: "On demand" })).toHaveAttribute("aria-checked", "true");
  await detail.getByRole("button", { name: /^(Install|Install engine and model)$/ }).click();
  const install = detail.getByRole("button", { name: "Install engine and model" });
  await expect(detail.getByRole("status").or(install)).toBeVisible({ timeout: 15000 });
  if (await install.isVisible()) await install.click();
  await expect(detail.getByRole("status")).toContainText(`Installed ${id}.`, { timeout: 30000 });
}

async function openMenu(page: Page) {
  await open(page);
  await modelsView(page, "Discover");
  await page.getByRole("button", { name: "Add a model file" }).click();
}

test("a model file uploaded from this computer is installed from its panel", async ({ page, request }) => {
  const service = api(request);
  const id = `browser-upload-${test.info().project.name}`;
  const fixture = await service.source();
  await service.removeModel(id);
  // An upload left without a model is installed by the service under its file name.
  await service.removeModel("Upload-Sample-Q8_0");
  try {
    await openMenu(page);
    const chooser = page.waitForEvent("filechooser");
    await page.getByRole("menuitem", { name: "Upload from this computer…" }).click();
    await (await chooser).setFiles(fixture.upload_file);
    const detail = page.getByRole("complementary", { name: "Model detail" });
    await expect(detail.getByRole("heading", { name: "Upload-Sample-Q8_0.gguf" })).toBeVisible();
    await expect(detail).toContainText("Uploaded to library");
    await expect(detail.getByLabel("Model name")).toHaveValue("Upload-Sample-Q8_0");
    await addFrom(detail, id);
    const model = (await service.json<{ data: { id: string; policy: string }[] }>("/v1/juiced/catalog")).data.find((entry) => entry.id === id);
    expect(model?.policy).toBe("on-demand");
    await detail.getByRole("button", { name: /^(Back to results|Close detail)$/ }).filter({ visible: true }).first().click();
    await expect(detail).toBeHidden();
  } finally {
    await service.removeModel(id);
  }
});

test("a file in the server import folder is added in place", async ({ page, request }) => {
  const service = api(request);
  const id = `browser-import-${test.info().project.name}`;
  await service.removeModel(id);
  try {
    await openMenu(page);
    await page.getByRole("menuitem", { name: "Pick from the server…" }).click();
    const dialog = page.getByRole("dialog", { name: "Add from the server" });
    const files = dialog.getByRole("list", { name: "Server files" });
    await files.getByRole("button").first().click();
    await files.getByRole("button", { name: "nested" }).click();
    await expect(dialog.getByRole("radio", { name: "Where it is" })).toHaveAttribute("aria-checked", "true");
    await files.getByRole("button", { name: /Local-Import-Q8_0\.gguf/ }).click();
    await expect(dialog).toBeHidden();
    const detail = page.getByRole("complementary", { name: "Model detail" });
    await expect(detail.getByRole("heading", { name: "Local-Import-Q8_0.gguf" })).toBeVisible();
    await expect(detail).toContainText("Used where it is");
    await addFrom(detail, id);
    const model = (await service.json<{ data: { id: string; policy: string }[] }>("/v1/juiced/catalog")).data.find((entry) => entry.id === id);
    expect(model?.policy).toBe("on-demand");
  } finally {
    await service.removeModel(id);
  }
});

test("a GGUF from the server folder can run on mistral.rs instead of llama.cpp", async ({ page, request }) => {
  const service = api(request);
  const id = `browser-mistralrs-${test.info().project.name}`;
  await service.removeModel(id);
  try {
    await openMenu(page);
    await page.getByRole("menuitem", { name: "Pick from the server…" }).click();
    const dialog = page.getByRole("dialog", { name: "Add from the server" });
    const files = dialog.getByRole("list", { name: "Server files" });
    await files.getByRole("button").first().click();
    await files.getByRole("button", { name: "nested" }).click();
    await files.getByRole("button", { name: /Local-Import-Q8_0\.gguf/ }).click();
    const detail = page.getByRole("complementary", { name: "Model detail" });
    const engine = detail.getByRole("radiogroup", { name: "Engine" });
    await expect(engine.getByRole("radio", { name: "llama.cpp", exact: true })).toHaveAttribute("aria-checked", "true");
    await engine.getByRole("radio", { name: "mistral.rs" }).click();
    await expect(detail).toContainText("paged attention");
    await detail.getByLabel("Model name").fill(id);
    await detail.getByRole("button", { name: "Install", exact: true }).click();
    await expect(detail).toContainText(/Needs the mistral\.rs \w+ engine/, { timeout: 15000 });
    await expect(detail.getByRole("button", { name: "Install engine and model" })).toBeVisible();
  } finally {
    await service.removeModel(id);
  }
});

test("a split vision model in the server folder is added with its projector", async ({ page, request }) => {
  const service = api(request);
  const id = `browser-split-${test.info().project.name}`;
  await service.removeModel(id);
  try {
    await openMenu(page);
    await page.getByRole("menuitem", { name: "Pick from the server…" }).click();
    const dialog = page.getByRole("dialog", { name: "Add from the server" });
    const files = dialog.getByRole("list", { name: "Server files" });
    await files.getByRole("button").first().click();
    await files.getByRole("button", { name: "vision" }).click();
    await expect(files.getByRole("button", { name: /Vision-Q8_0-00002-of-00002/ })).toHaveCount(0);
    await files.getByRole("button", { name: /Vision-Q8_0-00001-of-00002\.gguf.*2 parts/ }).click();
    const detail = page.getByRole("complementary", { name: "Model detail" });
    await expect(detail).toContainText("2 parts");
    await expect(detail.getByLabel("Model name")).toHaveValue("Vision-Q8_0");
    await expect(detail.getByLabel("Vision projector")).toHaveValue(/mmproj-Vision-F16\.gguf$/);
    await addFrom(detail, id);
    const model = (await service.json<{ data: { id: string; vision: boolean }[] }>("/v1/juiced/catalog")).data.find((entry) => entry.id === id);
    expect(model?.vision).toBe(true);
  } finally {
    await service.removeModel(id);
  }
});

test("a split vision model copies into the library with its projector", async ({ page, request }) => {
  const service = api(request);
  const id = `browser-split-copy-${test.info().project.name}`;
  await service.removeModel(id);
  try {
    await openMenu(page);
    await page.getByRole("menuitem", { name: "Pick from the server…" }).click();
    const dialog = page.getByRole("dialog", { name: "Add from the server" });
    const files = dialog.getByRole("list", { name: "Server files" });
    await files.getByRole("button").first().click();
    await files.getByRole("button", { name: "vision" }).click();
    await dialog.getByRole("radio", { name: "Copy to library" }).click();
    await files.getByRole("button", { name: /Vision-Q8_0-00001-of-00002\.gguf.*2 parts/ }).click();
    const detail = page.getByRole("complementary", { name: "Model detail" });
    await expect(detail).toContainText("Copied to library");
    await expect(detail.getByLabel("Model name")).toHaveValue("Vision-Q8_0", { timeout: 15000 });
    await expect(detail).toContainText("mmproj-Vision-F16.gguf", { timeout: 15000 });
    await addFrom(detail, id);
    const model = (await service.json<{ data: { id: string; vision: boolean }[] }>("/v1/juiced/catalog")).data.find((entry) => entry.id === id);
    expect(model?.vision).toBe(true);
  } finally {
    await service.removeModel(id);
  }
});

test("every part of a split model and its projector upload as one model", async ({ page, request }) => {
  const service = api(request);
  const id = `browser-split-upload-${test.info().project.name}`;
  const fixture = await service.source();
  await service.removeModel(id);
  try {
    await openMenu(page);
    const chooser = page.waitForEvent("filechooser");
    await page.getByRole("menuitem", { name: "Upload from this computer…" }).click();
    await (await chooser).setFiles(fixture.upload_split);
    const detail = page.getByRole("complementary", { name: "Model detail" });
    await expect(detail.getByRole("heading", { name: "Upload-Split-00001-of-00002.gguf" })).toBeVisible();
    await expect(detail).toContainText("mmproj-Upload-F16.gguf");
    await expect(detail.getByLabel("Model name")).toHaveValue("Upload-Split");
    await addFrom(detail, id);
    const model = (await service.json<{ data: { id: string; vision: boolean }[] }>("/v1/juiced/catalog")).data.find((entry) => entry.id === id);
    expect(model?.vision).toBe(true);
  } finally {
    await service.removeModel(id);
  }
});

test("a partial pick of split parts is refused before anything uploads", async ({ page, request }) => {
  const fixture = await api(request).source();
  await openMenu(page);
  const chooser = page.waitForEvent("filechooser");
  await page.getByRole("menuitem", { name: "Upload from this computer…" }).click();
  await (await chooser).setFiles(fixture.upload_split.slice(1, 2));
  const detail = page.getByRole("complementary", { name: "Model detail" });
  await expect(detail.getByRole("alert")).toHaveText("Pick all 2 parts of Upload-Split. Missing part 1.");
  await expect(detail.getByRole("button", { name: "Install", exact: true })).toHaveCount(0);
});
