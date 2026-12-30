import type { Page } from "@playwright/test";
import { expect, navigate, noHorizontalOverflow, open, pickerPopup, tab, test, tryModel } from "./support";

const png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
const wav = () => {
  const samples = 800, buffer = new ArrayBuffer(44 + samples * 2), view = new DataView(buffer);
  const text = (offset: number, value: string) => [...value].forEach((character, index) => view.setUint8(offset + index, character.charCodeAt(0)));
  text(0, "RIFF"); view.setUint32(4, 36 + samples * 2, true); text(8, "WAVE"); text(12, "fmt "); view.setUint32(16, 16, true); view.setUint16(20, 1, true); view.setUint16(22, 1, true);
  view.setUint32(24, 8000, true); view.setUint32(28, 16000, true); view.setUint16(32, 2, true); view.setUint16(34, 16, true); text(36, "data"); view.setUint32(40, samples * 2, true);
  return Buffer.from(buffer);
};

async function mediaModels(page: Page, models: [string, string][]) {
  await page.route("**/v1/juiced/catalog", async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    const template = json.data.find((model: { id: string }) => model.id === "fixture.chat-long-context-q8");
    json.data.push(...models.map(([id, operation]) => ({ ...template, id, operations: [operation], policy: "on-demand", loaded: false, state: "unloaded", pid: null, active_requests: 0 })));
    await route.fulfill({ response, json });
  });
}

test("Speak lists voices, sends the chosen voice, speed and format, and plays the reply", async ({ page }) => {
  const id = "browser.speech";
  await mediaModels(page, [[id, "audio/speech"]]);
  {
    const sent: any[] = [];
    await page.route("**/v1/juiced/voices?*", (route) => route.fulfill({ json: { schema_version: 1, data: [{ model: id, voices: ["af_heart", "am_michael", "bf_emma"], error: null }], aliases: { ballad: "am_michael" } } }));
    await page.route("**/v1/audio/speech", async (route) => { sent.push(route.request().postDataJSON()); await new Promise((done) => setTimeout(done, 300)); await route.fulfill({ body: wav(), contentType: "audio/wav" }); });
    await open(page);
    await navigate(page, "Test services");
    await tryModel(page, id);
    const panel = page.getByRole("region", { name: "Speech test" });
    const voice = panel.getByLabel("Voice");
    await expect(voice).toHaveText("af_heart");
    await voice.click();
    const popup = pickerPopup(voice);
    await expect(popup.getByRole("group", { name: /^American English/ }).getByRole("option")).toHaveText(["af_heartFemale", "am_michaelMale"]);
    const search = popup.getByRole("combobox", { name: "Search" });
    await search.fill("british");
    await expect(popup.getByRole("option")).toHaveText(["bf_emmaFemale"]);
    await expect(popup.getByRole("status")).toHaveText("1 of 3");
    await search.fill("ballad");
    await popup.getByRole("option", { name: /am_michael/ }).click();
    await expect(voice).toHaveText("am_michael");
    await panel.getByLabel("Speed").fill("1.5");
    await panel.getByRole("radio", { name: "WAV" }).click();
    await expect(panel.getByRole("button", { name: "Speak" })).toBeDisabled();
    await panel.getByLabel("Text").fill("  Hello from the journey.  ");
    await panel.getByRole("button", { name: "Speak" }).click();
    await expect(panel.getByRole("button", { name: "Stop" })).toBeVisible();
    await expect(panel.getByLabel("Generated speech")).toBeVisible();
    await expect(panel).toContainText(/Ready in \d+\.\d\d s/);
    expect(sent).toEqual([{ model: id, input: "Hello from the journey.", voice: "am_michael", speed: 1.5, response_format: "wav" }]);
    await expect(panel.getByRole("link", { name: "Download" })).toHaveAttribute("download", "speech.wav");

    await page.unroute("**/v1/audio/speech");
    await page.route("**/v1/audio/speech", (route) => route.fulfill({ status: 409, json: { error: { code: "voice_unknown", message: "The voice isn't in this model's voice pack." } } }));
    await panel.getByRole("button", { name: "Speak" }).click();
    await expect(panel.getByRole("alert")).toContainText("The voice isn't in this model's voice pack.");
    await expect(panel.getByLabel("Generated speech")).toHaveCount(0);
    await noHorizontalOverflow(page, "Speak test");
  }
});

test("Images remembers the size per model, validates fields, generates and clears results", async ({ page }) => {
  const first = "browser.image-a", second = "browser.image-b";
  await mediaModels(page, [[first, "images/generations"], [second, "images/generations"]]);
  {
    const sent: any[] = [];
    await page.route("**/v1/images/generations", async (route) => { sent.push(route.request().postDataJSON()); await new Promise((done) => setTimeout(done, 300)); await route.fulfill({ json: { created: 1, data: [{ b64_json: png }], output_format: "png" } }); });
    await open(page);
    await navigate(page, "Test services");
    await tryModel(page, first);
    const panel = page.getByRole("region", { name: "Image test" });
    await panel.getByLabel("Size").selectOption("768x512");
    await panel.getByLabel("Prompt").fill("a lighthouse at dusk");
    await panel.getByLabel("Steps").fill("200");
    await expect(panel).toContainText("Steps must be a whole number from 1 to 150.");
    await expect(panel.getByRole("button", { name: "Generate" })).toBeDisabled();
    await panel.getByLabel("Steps").fill("4");
    await panel.getByLabel("Seed").fill("42");
    await panel.getByLabel("Avoid").fill("fog");
    await panel.getByRole("button", { name: "Generate" }).click();
    await expect(panel.getByRole("button", { name: "Stop" })).toBeVisible();
    const results = panel.getByRole("list", { name: "Generated images" });
    await expect(results.getByRole("img", { name: "a lighthouse at dusk" })).toBeVisible();
    await expect(results).toContainText("768 × 512 · seed 42");
    expect(sent[0]).toEqual({ model: first, prompt: "a lighthouse at dusk", size: "768x512", seed: 42, negative_prompt: "fog", steps: 4 });

    await tryModel(page, second);
    await expect(results).toHaveCount(0);
    await expect(panel.getByLabel("Size")).toHaveValue("512x512");
    await tryModel(page, first);
    await expect(panel.getByLabel("Size")).toHaveValue("768x512");

    await panel.getByLabel("Seed").fill("");
    await panel.getByRole("button", { name: "Generate" }).click();
    await expect(results.getByRole("listitem")).toHaveCount(1);
    await panel.getByRole("button", { name: "Generate" }).click();
    await expect(results.getByRole("listitem")).toHaveCount(2);
    expect(Number.isInteger(sent.at(-1).seed)).toBe(true);
    await panel.getByRole("button", { name: "Clear" }).click();
    await expect(results).toHaveCount(0);

    await page.unroute("**/v1/images/generations");
    await page.route("**/v1/images/generations", (route) => route.fulfill({ status: 502, json: { error: { code: "worker_not_ready", message: "The engine exited or missed its readiness deadline." } } }));
    await panel.getByRole("button", { name: "Generate" }).click();
    await expect(panel.getByRole("alert")).toContainText("The engine exited or missed its readiness deadline.");
    await noHorizontalOverflow(page, "Images test");
  }
});

test("Video starts a job, follows it, shows the clip and cancels another", async ({ page }) => {
  const id = "browser.video";
  await mediaModels(page, [[id, "videos"]]);
  const sent: any[] = [], canceled: string[] = [];
  const jobs: any[] = [];
  const job = (name: string, prompt: string) => ({ id: name, object: "video", model: id, status: "in_progress", progress: 25, stage: "sampling", prompt, size: "832x480", seconds: "2.06", bytes: null, mime_type: null, error: null });
  await page.route("**/v1/videos**", async (route) => {
    const path = new URL(route.request().url()).pathname, method = route.request().method();
    if (path === "/v1/videos" && method === "POST") { const body = route.request().postDataJSON(); sent.push(body); jobs.unshift(job(`video_${sent.length}`, body.prompt)); return route.fulfill({ json: jobs[0] }); }
    if (path === "/v1/videos") return route.fulfill({ json: { object: "list", data: [...jobs, { ...job("video_other", "Another model's clip"), model: "other" }] } });
    const target = jobs.find((entry) => path.startsWith(`/v1/videos/${entry.id}`))!;
    if (path.endsWith("/content")) return route.fulfill({ body: Buffer.from([0x1a, 0x45, 0xdf, 0xa3]), contentType: "video/webm" });
    if (path.endsWith("/cancel")) { canceled.push(target.id); target.status = "canceled"; return route.fulfill({ json: target }); }
    if (method === "DELETE") { jobs.splice(jobs.indexOf(target), 1); return route.fulfill({ json: { deleted: true } }); }
    return route.fulfill({ json: target });
  });
  await open(page);
  await navigate(page, "Test services");
  await tryModel(page, id);
  const panel = page.getByRole("region", { name: "Video generation test" });
  const generate = panel.getByRole("button", { name: "Generate video" });
  await expect(generate).toBeDisabled();
  await panel.getByLabel("Prompt").fill("A fox in snow");
  await panel.getByLabel("Length in seconds").fill("90");
  await expect(panel.getByText("Length must be more than 0 and at most 60 seconds.")).toBeVisible();
  await panel.getByLabel("Length in seconds").fill("2");
  await panel.getByLabel("Size").selectOption("832x480");
  await panel.getByLabel("Add first image").setInputFiles({ name: "first.png", mimeType: "image/png", buffer: Buffer.from(png, "base64") });
  await expect(panel.getByText("first.png")).toBeVisible();
  await generate.click();
  const clips = panel.getByRole("list", { name: "Videos" }).getByRole("listitem");
  await expect(clips).toHaveCount(1);
  await expect(clips.first()).toContainText("Rendering, 25%");
  Object.assign(jobs[0], { stage: "decoding", progress: 99 });
  await expect(clips.first()).toContainText("Finishing", { timeout: 10000 });
  expect(sent[0]).toEqual({ model: id, prompt: "A fox in snow", size: "832x480", seconds: 2, input_reference: { image_url: `data:image/png;base64,${png}` } });
  Object.assign(jobs[0], { status: "completed", progress: 100, bytes: 4, mime_type: "video/webm" });
  await expect(clips.first()).toContainText("Ready · 832 × 480 · 2.06 s", { timeout: 10000 });
  await expect(clips.first().getByLabel("Video of A fox in snow")).toBeVisible();
  await expect(clips.first().getByRole("link", { name: "Download" })).toHaveAttribute("download", "video_1.webm");
  await generate.click();
  await clips.first().getByRole("button", { name: "Cancel" }).click();
  await expect(clips.first()).toContainText("Canceled");
  expect(canceled).toEqual(["video_2"]);
  await noHorizontalOverflow(page, "Video test");
  await clips.first().getByRole("button", { name: "Remove" }).click();
  await expect(clips).toHaveCount(1);
});
