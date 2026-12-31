import { api, expect, hotModel, navigate, noHorizontalOverflow, open, openModel, pickerPopup, showAllModels, sourceOrigin, speechModel, tab, test, toasts, tryModel } from "./support";

const project = () => test.info().project.name;

test("typed generation, runtime and extra arguments save to the model profile", async ({ page, request }) => {
  const service = api(request);
  const fixture = await service.source();
  const id = `browser.settings-${project()}`;
  const path = `/v1/models/${encodeURIComponent(id)}/options`;
  await service.remove(id);
  await service.register({ id, model_file: fixture.model_file, provider: "llama-cpp", options: { context_tokens: 1024 }, command: fixture.command, args: [...fixture.args, "--ctx-size", "1024", "--temp", "0.9", "--jinja"] });
  try {
    await open(page);
    const inspector = await openModel(page, id);
    await tab(page, "Model sections", "Settings").click();
    const panel = inspector.getByRole("region", { name: "Context and launch profile" });
    const temperature = panel.getByLabel("Temperature", { exact: true });
    await expect(temperature).toHaveAttribute("placeholder", "0.9");
    await expect(panel.locator(".common-row").filter({ has: page.getByLabel("Temperature", { exact: true }) })).toContainText("From this model's launch arguments.");
    for (const hidden of ["Top K", "Reasoning budget", "Extra arguments", "Prompt cache memory"]) await expect(panel.getByLabel(hidden, { exact: true }), hidden).toHaveCount(0);
    await expect(panel.getByRole("radiogroup", { name: "Run on" })).toHaveCount(0);
    await temperature.fill("0.6");
    await inspector.getByRole("switch", { name: "Show advanced settings" }).click();
    await expect(panel.getByLabel("Top K", { exact: true })).toHaveAttribute("placeholder", "40 (engine default)");
    await expect(panel.getByRole("form", { name: "Engine launch settings" }).getByRole("group", { name: "Prompt caching" })).toContainText("Prompt cache memory");
    await panel.getByLabel("Top K", { exact: true }).fill("20");
    await panel.getByLabel("Reasoning budget", { exact: true }).fill("0");
    const extra = panel.getByLabel("Extra arguments", { exact: true });
    await expect(extra).toHaveValue("--jinja");
    const flash = panel.getByRole("radiogroup", { name: "Flash attention" });
    await expect(flash.getByRole("radio", { name: "Auto" })).toHaveAttribute("aria-checked", "true");
    await flash.getByRole("radio", { name: "On" }).click();
    await panel.getByRole("radiogroup", { name: "KV cache" }).getByRole("radio", { name: "8-bit" }).click();
    await expect(panel.getByLabel("V cache", { exact: true })).toHaveValue("q8_0");
    await flash.getByRole("radio", { name: "Off" }).click();
    await expect(panel.getByRole("alert")).toContainText("8-bit and 4-bit KV caches need flash attention");
    await expect(panel.getByRole("button", { name: "Save", exact: true })).toBeDisabled();
    await flash.getByRole("radio", { name: "On" }).click();
    await expect(panel.getByRole("alert")).toHaveCount(0);
    await panel.getByLabel("Prompt batch", { exact: true }).fill("256");
    await panel.getByLabel("Draft method", { exact: true }).selectOption("draft-mtp");
    await extra.fill("--jinja --chat-template-kwargs '{\"enable_thinking\":false}'");
    await expect(inspector.getByRole("tab", { name: /^Settings/ }).getByLabel("unsaved")).toBeVisible();
    await panel.getByRole("button", { name: "Save", exact: true }).click();
    await expect(toasts(page).getByRole("status")).toContainText(`Saved launch settings for ${id}.`);
    const saved = await service.json<{ saved: Record<string, unknown>; extra_args: string[]; effective_launch: Record<string, unknown> }>(path);
    expect(saved.saved).toMatchObject({ temperature: 0.6, top_k: 20, reasoning_budget: 0, flash_attention: "on", cache_type_k: "q8_0", cache_type_v: "q8_0", speculative: "draft-mtp", ubatch_size: 256, context_tokens: 1024 });
    expect(saved.extra_args).toEqual(["--jinja", "--chat-template-kwargs", '{"enable_thinking":false}']);
    await expect(panel.getByRole("button", { name: "Save", exact: true })).toHaveCount(0);
    await expect(temperature).toHaveValue("0.6");
    const kv = panel.getByRole("radiogroup", { name: "KV cache" });
    await expect(kv.getByRole("radio", { name: "8-bit" })).toHaveAttribute("aria-checked", "true");
    await panel.locator(".speed-line", { has: page.getByRole("radiogroup", { name: "KV cache" }) }).getByRole("button", { name: "Use default" }).click();
    await expect(kv.getByRole("radio", { name: "16-bit" })).toHaveAttribute("aria-checked", "true");

    await extra.fill("--jinja --top-p 0.5");
    await panel.getByRole("button", { name: "Save", exact: true }).click();
    await expect(toasts(page).getByRole("alert")).toContainText("own setting");
    expect((await service.json<{ extra_args: string[] }>(path)).extra_args).toEqual(saved.extra_args);
    await panel.getByRole("button", { name: "Cancel", exact: true }).click();
    await expect(extra).toHaveValue(`--jinja --chat-template-kwargs '{"enable_thinking":false}'`);
    await panel.getByLabel("Top P", { exact: true }).fill("2");
    await panel.getByRole("button", { name: "Save", exact: true }).click();
    await expect(panel.getByRole("alert")).toContainText("Top P must be a number from 0 to 1");
    await panel.getByRole("button", { name: "Cancel", exact: true }).click();
    await inspector.getByRole("switch", { name: "Show advanced settings" }).click();
    const hidden = panel.locator(".hidden-settings");
    for (const name of ["Top K", "Reasoning budget", "KV cache", "extra arguments"]) await expect(hidden).toContainText(name);
    await expect(panel.getByLabel("Top K", { exact: true })).toHaveCount(0);
    await hidden.getByRole("button", { name: "Show advanced" }).click();
    await expect(panel.getByLabel("Top K", { exact: true })).toHaveValue("20");
  } finally {
    await service.remove(id);
  }
});

test("a model with several devices can be kept on one of them", async ({ page, request }) => {
  const service = api(request);
  const fixture = await service.source();
  const id = `browser.devices-${project()}`;
  const path = `/v1/models/${encodeURIComponent(id)}/options`;
  await service.remove(id);
  await service.register({ id, model_file: fixture.model_file, provider: "llama-cpp", options: { context_tokens: 1024 }, command: fixture.command, args: [...fixture.args, "--ctx-size", "1024"] });
  await page.route(`**/models/${encodeURIComponent(id)}/devices`, (route) => route.fulfill({ json: { schema_version: 1, model: id, devices: [
    { name: "CUDA0", description: "NVIDIA GeForce RTX 5080", total_bytes: 16 * 2 ** 30, free_bytes: 13 * 2 ** 30 },
    { name: "CUDA1", description: "NVIDIA GeForce RTX 3090", total_bytes: 24 * 2 ** 30, free_bytes: 22 * 2 ** 30 },
  ] } }));
  try {
    await open(page);
    const inspector = await openModel(page, id);
    await tab(page, "Model sections", "Settings").click();
    const panel = inspector.getByRole("region", { name: "Context and launch profile" });
    const picker = panel.getByRole("group", { name: "Devices" });
    const second = picker.getByRole("checkbox", { name: /CUDA1/ });
    await expect(second).toBeChecked();
    await second.uncheck();
    await expect(picker.getByRole("checkbox", { name: /CUDA0/ })).toBeDisabled();
    await panel.getByRole("button", { name: "Save", exact: true }).click();
    await expect(toasts(page).getByRole("status")).toContainText(`Saved launch settings for ${id}.`);
    expect((await service.json<{ saved: Record<string, unknown> }>(path)).saved.devices).toBe("CUDA0");
    await inspector.getByRole("switch", { name: "Show advanced settings" }).click();
    await panel.getByRole("radiogroup", { name: "Run on" }).getByRole("radio", { name: "CPU only" }).click();
    await expect(picker).toHaveCount(0);
  } finally {
    await service.remove(id);
  }
});

test("the launch command names where each argument came from", async ({ page, request }) => {
  const service = api(request);
  const fixture = await service.source();
  const id = `browser.launch-${project()}`;
  await service.remove(id);
  await service.register({ id, model_file: fixture.model_file, provider: "llama-cpp", command: fixture.command, args: [...fixture.args, "--ctx-size", "1024", "--temp", "0.9"] });
  try {
    await open(page);
    const inspector = await openModel(page, id);
    await tab(page, "Model sections", "Settings").click();
    const launch = inspector.getByRole("region", { name: "Launch command" });
    await expect(launch).toContainText("Next load");
    await expect(launch.getByRole("listitem")).toHaveCount(0);
    await launch.getByRole("button", { name: "Launch command" }).click();
    const temperature = launch.getByRole("listitem").filter({ hasText: "--temp 0.9" });
    await expect(temperature).toContainText("Your setting");
    await temperature.getByRole("button", { name: "About --temp 0.9" }).click();
    await expect(temperature.getByText("Saved in the launch settings.")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(launch.getByRole("listitem").filter({ hasText: "(private port)" })).toContainText("Juiced");
    await expect(launch.getByRole("group", { name: "The model card suggests" })).toHaveCount(0);
  } finally {
    await service.remove(id);
  }
});

test("image models edit their engine defaults", async ({ page, request }) => {
  const service = api(request);
  const fixture = await service.source();
  const id = `browser.image-${project()}`;
  const path = `/v1/models/${encodeURIComponent(id)}/options`;
  await service.remove(id);
  await service.register({ id, model_file: fixture.model_file, provider: "stable-diffusion-cpp", command: fixture.command, args: ["--listen-port", "{port}", "--model", "{model}", "--steps", "8", "-W", "1024", "-H", "1024"], operations: ["images/generations"] });
  try {
    await open(page);
    const inspector = await openModel(page, id);
    await tab(page, "Model sections", "Settings").click();
    const form = inspector.getByRole("form", { name: "Image defaults" });
    await expect(form.getByLabel("Steps", { exact: true })).toHaveValue("8");
    await form.getByLabel("Steps", { exact: true }).fill("4");
    await form.getByLabel("Width", { exact: true }).fill("");
    await expect(form.getByLabel("Sampler", { exact: true })).toHaveCount(0);
    await inspector.getByRole("switch", { name: "Show advanced settings" }).click();
    await form.getByLabel("Sampler", { exact: true }).fill("euler");
    await form.getByRole("button", { name: "Save", exact: true }).click();
    await expect(toasts(page).getByRole("status")).toContainText(`Saved image defaults for ${id}.`);
    expect((await service.json<{ image_defaults: Record<string, unknown> }>(path)).image_defaults).toMatchObject({ steps: 4, width: null, height: 1024, sampling_method: "euler" });
    await expect(form.getByRole("button", { name: "Save", exact: true })).toHaveCount(0);
    await form.getByLabel("Height", { exact: true }).fill("1001");
    await form.getByRole("button", { name: "Save", exact: true }).click();
    await expect(form.getByRole("alert")).toContainText("multiple of 8");
  } finally {
    await service.remove(id);
  }
});

test("Settings opens for engines the console has no special form for", async ({ page, request }) => {
  const service = api(request);
  const fixture = await service.source();
  const models = [["acestep", "audio/generations", "Length, seed and quality"], ["trellis", "3d/generations", "Resolution and seed"]].map(([provider, operation, chosen]) => ({ chosen, id: `browser.${provider}-${project()}`, provider, operation }));
  for (const model of models) {
    await service.remove(model.id);
    await service.register({ id: model.id, model_file: fixture.model_file, provider: model.provider, command: fixture.command, args: ["--models", "{model}", "--port", "{port}"], operations: [model.operation] });
  }
  try {
    await open(page);
    for (const model of models) {
      const inspector = await openModel(page, model.id);
      await tab(page, "Model sections", "Settings").click();
      await expect(inspector.getByText(`Nothing to set up. ${model.chosen} are chosen with each request.`)).toBeVisible();
      await expect(inspector.getByText(/launch settings are invalid/)).toHaveCount(0);
    }
  } finally {
    for (const model of models) await service.remove(model.id);
  }
});

test("vLLM models edit context, KV cache, prefix caching and sampling from the engine's settings", async ({ page, request }) => {
  const service = api(request);
  const fixture = await service.source();
  const id = `browser.vllm-${project()}`;
  const path = `/v1/models/${encodeURIComponent(id)}/options`;
  await service.remove(id);
  await service.register({ id, model_file: fixture.model_file, provider: "vllm", command: fixture.command, args: [...fixture.args.slice(0, 6), "--max-model-len", "4096", "--kv-cache-memory-bytes", "1073741824", "--max-num-seqs", "2"], resident_bytes: 1610612736, max_inflight: 2 });
  try {
    await open(page);
    const inspector = await openModel(page, id);
    await tab(page, "Model sections", "Settings").click();
    const form = inspector.getByRole("form", { name: "Engine launch settings" });
    await expect(form.getByRole("group", { name: "KV cache" })).toBeVisible();
    await expect(form.getByLabel("Context", { exact: true })).toHaveValue("4096");
    await expect(form.getByLabel("KV cache size", { exact: true })).toHaveValue("1");
    await expect(form.getByLabel("KV cache precision", { exact: true })).toHaveCount(0);
    await inspector.getByRole("switch", { name: "Show advanced settings" }).click();
    await form.getByLabel("KV cache precision", { exact: true }).selectOption("fp8");
    await form.getByRole("radiogroup", { name: "Prefix caching" }).getByRole("radio", { name: "On" }).click();
    await form.getByLabel("Temperature", { exact: true }).fill("0.6");
    await form.getByLabel("Context", { exact: true }).fill("8192");
    await form.getByRole("button", { name: "Save", exact: true }).click();
    await expect(toasts(page).getByRole("status")).toContainText(`Saved launch settings for ${id}.`);
    const values = (await service.json<{ engine_settings: { values: Record<string, unknown> } }>(path)).engine_settings.values;
    expect(values).toMatchObject({ context_tokens: 8192, kv_cache_type: "fp8", prefix_caching: true, temperature: 0.6, kv_cache_bytes: 1073741824 });
    await expect(form.getByRole("button", { name: "Save", exact: true })).toHaveCount(0);
    await form.getByLabel("KV cache size", { exact: true }).fill("0.01");
    await form.getByRole("button", { name: "Save", exact: true }).click();
    await expect(form.getByRole("alert")).toContainText("GiB");
  } finally {
    await service.remove(id);
  }
});

test("speech models set a language without a reload and keep threads and decoding in Advanced", async ({ page, request }) => {
  const service = api(request);
  const saved = async () => (await service.json<{ request_defaults: { language: string | null } }>(`/v1/models/${encodeURIComponent(speechModel)}/options`)).request_defaults.language ?? null;
  try {
    await open(page);
    const inspector = await openModel(page, speechModel);
    await tab(page, "Model sections", "Settings").click();
    const language = inspector.getByLabel("Language", { exact: true });
    await expect(language.locator("option:checked")).toHaveText("Detect");
    await expect(inspector.getByRole("form", { name: "Engine launch settings" })).toHaveCount(0);
    await language.selectOption("de");
    await expect(toasts(page).getByRole("status")).toContainText("expects German");
    await expect.poll(saved).toBe("de");
    await expect(inspector.locator(".ready-line")).toContainText("Expects German");
    await language.selectOption("");
    await expect.poll(saved).toBeNull();
    await noHorizontalOverflow(page, "Speech settings");
    await inspector.getByRole("switch", { name: "Show advanced settings" }).click();
    const form = inspector.getByRole("form", { name: "Engine launch settings" });
    await expect(form.getByRole("group", { name: "Execution" }).getByLabel("Threads", { exact: true })).toHaveValue("");
    await expect(form.getByRole("group", { name: "Decoding" }).getByLabel("Beam size", { exact: true })).toBeVisible();
  } finally {
    await service.post(`/v1/models/${encodeURIComponent(speechModel)}/request-defaults`, { language: null });
  }
});

test("a described voice gets a name, becomes the default and goes when removed", async ({ page, request }) => {
  const service = api(request);
  const fixture = await service.source();
  const id = `browser.narrator-${project()}`;
  await service.remove(id);
  await service.register({ id, model_file: fixture.model_file, provider: "openmoss", options: {}, command: fixture.command, args: ["--model", "{model}", "--port", "{port}", "--no-webui"], operations: ["audio/speech"], max_inflight: 1 });
  const saved = async () => (await service.json<{ request_defaults: unknown }>(`/v1/models/${encodeURIComponent(id)}/options`)).request_defaults;
  try {
    await open(page);
    const inspector = await openModel(page, id);
    await tab(page, "Model sections", "Settings").click();
    const voices = inspector.getByRole("region", { name: "Saved voices" });
    await voices.getByRole("button", { name: "New voice" }).click();
    const form = voices.getByRole("form", { name: "New voice" });
    await expect(form.getByRole("button", { name: "Save voice" })).toBeDisabled();
    await form.getByLabel("Name").fill("Narrator");
    await form.getByLabel("Description").fill("A calm older narrator");
    await form.getByRole("button", { name: "Save voice" }).click();
    await expect(voices.getByRole("listitem")).toContainText("A calm older narrator");
    await expect(voices.getByRole("button", { name: "New voice" })).toBeFocused();
    await expect.poll(saved).toEqual({ voice: null, voices: { Narrator: "A calm older narrator" } });
    const voice = inspector.getByLabel("Voice", { exact: true });
    await voice.click();
    await pickerPopup(voice).getByRole("option", { name: "Narrator" }).click();
    await expect(inspector.locator(".ready-line")).toContainText("Speaks as Narrator");
    await noHorizontalOverflow(page, "Voice settings");
    await voices.getByRole("button", { name: "Remove Narrator" }).click();
    await expect.poll(saved).toEqual({ voice: null, voices: {} });
    await expect(voice).toHaveText("Default");
    await toasts(page).getByRole("button", { name: "Undo" }).click();
    await expect.poll(saved).toEqual({ voice: "Narrator", voices: { Narrator: "A calm older narrator" } });
    await voices.getByRole("button", { name: "Edit Narrator" }).click();
    await voices.getByLabel("Description").fill("A cheerful host");
    await voices.getByRole("button", { name: "Save voice" }).click();
    await expect.poll(saved).toEqual({ voice: "Narrator", voices: { Narrator: "A cheerful host" } });
  } finally {
    await service.remove(id);
  }
});

test("two voices mix into a named one", async ({ page }) => {
  await page.route("**/v1/juiced/catalog", async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    for (const model of body.data) if (model.id === speechModel) Object.assign(model, { operations: ["audio/speech"], engine: "kokoros" });
    await route.fulfill({ response, json: body });
  });
  await page.route("**/v1/juiced/voices?*", (route) => route.fulfill({ json: { schema_version: 1, data: [{ model: speechModel, voices: ["af_heart", "am_adam", "bf_emma"], error: null, default: "af_heart", saved: {} }], aliases: {} } }));
  const sent: unknown[] = [];
  await page.route("**/request-defaults", async (route) => { sent.push(route.request().postDataJSON()); await route.fulfill({ json: {} }); });
  await open(page);
  const inspector = await openModel(page, speechModel);
  await tab(page, "Model sections", "Settings").click();
  await expect(inspector.getByLabel("Voice", { exact: true })).toHaveText("Default (af_heart)");
  const voices = inspector.getByRole("region", { name: "Saved voices" });
  await voices.getByRole("button", { name: "New voice" }).click();
  const form = voices.getByRole("form", { name: "New voice" });
  await form.getByLabel("Name").fill("AF_heart");
  await expect(form).toContainText("This model already has a voice with that name.");
  await form.getByLabel("Name").fill("Kitchen");
  const choose = async (label: string, option: RegExp) => { const picker = form.getByLabel(label, { exact: true }); await picker.click(); await pickerPopup(picker).getByRole("option", { name: option }).click(); };
  await choose("Base voice", /bf_emma/);
  await choose("Mix with", /am_adam/);
  await form.getByLabel("Share of bf_emma").fill("7");
  await expect(form).toContainText("bf_emma 70% · am_adam 30%");
  const heard: any[] = [];
  await page.route("**/v1/audio/speech", async (route) => { heard.push(route.request().postDataJSON()); await route.fulfill({ body: "RIFF", contentType: "audio/wav" }); });
  await form.getByRole("button", { name: "Listen" }).click();
  await expect(form.getByLabel("Voice sample")).toBeVisible();
  expect(heard.map((body) => body.voice)).toEqual(["bf_emma.7+am_adam.3"]);
  await form.getByRole("button", { name: "Save voice" }).click();
  await expect(form).toHaveCount(0);
  expect(sent).toEqual([{ voices: { Kitchen: "bf_emma.7+am_adam.3" } }]);
});

test("the model page says what is running and gives a request that names the model", async ({ page }) => {
  await open(page);
  const inspector = await openModel(page, hotModel);
  await expect(inspector.locator(".ready-line")).toContainText(/^Chat.*at once\./);
  const connect = inspector.getByRole("region", { name: "Connect" });
  await expect(connect.getByLabel("Example request", { exact: true })).toContainText(`"model":"${hotModel}"`);
  await expect(connect).toContainText("/v1/chat/completions");
  await expect(connect.getByRole("button", { name: "Copy example request" })).toBeVisible();
  await noHorizontalOverflow(page, "Model overview");
});

test("a saved thinking level is offered where the model has levels", async ({ page, request }) => {
  const service = api(request);
  const fixture = await service.source();
  const id = `browser.thinking-${project()}`;
  await service.remove(id);
  await service.register({ id, model_file: fixture.model_file, provider: "llama-cpp", options: { context_tokens: 1024 }, command: fixture.command, args: [...fixture.args, "--ctx-size", "1024"] });
  let saved: string | null = null;
  await page.route("**/v1/juiced/catalog", async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    for (const model of body.data) if (model.id === id) model.thinking = { supported: true, request_control: "chat_template_kwargs.enable_thinking", default: "on", effort_levels: ["low", "high"], choices: ["none", "low", "high"].map((value) => ({ value, request: {} })), default_choice: saved, default_level: saved };
    await route.fulfill({ response, json: body });
  });
  const sent: unknown[] = [];
  await page.route("**/request-defaults", async (route) => {
    const body = route.request().postDataJSON() as { thinking: string | null };
    sent.push(body); saved = body.thinking;
    await route.fulfill({ json: { thinking: saved, language: null } });
  });
  try {
    await open(page);
    const inspector = await openModel(page, id);
    await tab(page, "Model sections", "Settings").click();
    const thinking = inspector.getByLabel("Thinking", { exact: true });
    await expect(thinking.locator("option")).toHaveText(["Model default", "Off", "Low", "High"]);
    await thinking.selectOption("low");
    await expect(thinking).toHaveValue("low");
    await expect(inspector.locator(".ready-line")).toContainText("Thinks at Low by default.");
    await thinking.selectOption("");
    await expect(thinking).toHaveValue("");
    expect(sent).toEqual([{ thinking: "low" }, { thinking: null }]);
  } finally {
    await service.remove(id);
  }
});

test("a recipe names its evidence, its request values and settings measured elsewhere", async ({ page, request }) => {
  const service = api(request);
  const fixture = await service.source();
  const id = `browser.recipe-${project()}`;
  await service.remove(id);
  await service.register({ id, model_file: fixture.model_file, provider: "llama-cpp", options: { context_tokens: 1024 }, command: fixture.command, args: [...fixture.args, "--ctx-size", "1024"] });
  await page.route("**/v1/juiced/catalog", async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    for (const model of body.data) if (model.id === id) model.thinking = { supported: true, request_control: "reasoning_effort", default: null, effort_levels: ["low", "xhigh"], choices: ["low", "xhigh"].map((value) => ({ value, request: { reasoning_effort: value } })), default_choice: "low", default_level: null, recipe: { level: "low", reason: "Low finished sooner." } };
    await route.fulfill({ response, json: body });
  });
  await page.route(`**/v1/models/${encodeURIComponent(id)}/options`, async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    json.model_defaults = { available: true, enabled: true, tuned_stale: false, tuned_trial: false, sampler: {}, engine_build: "b13800", speed_measured_on: ["rocm"],
      entries: [{ flag: "--load-mode", value: "mmap", source: "recipe", reason: "Loads sooner.", state: "applied", evidence: { kind: "measured", host: "Radeon 890M", build: "b13032" } }],
      request_sampling: { state: "applied", reason: "Qwen advises it.", evidence: { kind: "publisher" }, no_thinking: { temperature: 0.7, presence_penalty: 1.5 } } };
    await route.fulfill({ response, json });
  });
  try {
    await open(page);
    const inspector = await openModel(page, id);
    await tab(page, "Model sections", "Settings").click();
    await expect(inspector.getByLabel("Thinking", { exact: true }).locator("option:checked")).toHaveText("Tested default (Low)");
    await expect(inspector.locator(".juiced-defaults")).toContainText("llama.cpp with ROCm");
    await expect(inspector.locator("#profile-temperature-note")).toContainText("With thinking off, requests use 0.7, from the model card.");
    await inspector.getByRole("switch", { name: "Show advanced settings" }).click();
    const list = inspector.locator(".defaults-list");
    await expect(list).toContainText("Without thinking: temperature 0.7, presence penalty 1.5");
    await expect(list).toContainText("Model card");
    await noHorizontalOverflow(page, "Recipe settings");
  } finally {
    await service.remove(id);
  }
});

test("Image input is one switch among the chat settings and saves by itself", async ({ page, request }) => {
  const service = api(request);
  const fixture = await service.source();
  const id = `browser.image-input-${project()}`;
  await service.remove(id);
  await service.register({ id, model_file: fixture.model_file, provider: "llama-cpp", options: { context_tokens: 1024 }, command: fixture.command, args: [...fixture.args, "--ctx-size", "1024"] });
  const sent: unknown[] = [];
  let vision: boolean | null = null;
  await page.route(`**/v1/models/${encodeURIComponent(id)}/options`, async (route) => {
    if (route.request().method() === "POST") { const body = route.request().postDataJSON(); sent.push(body.engine_settings); vision = body.engine_settings.vision; return route.fulfill({ json: {} }); }
    const response = await route.fetch();
    const json = await response.json();
    json.engine_settings.schema.groups.unshift({ id: "input", label: "Input" });
    json.engine_settings.schema.fields.unshift({ key: "vision", group: "input", label: "Image input", help: "Reads images.", kind: "switch", advanced: false });
    json.engine_settings.values.vision = vision;
    json.engine_settings.values.cache_ram_mib = 2048;
    await route.fulfill({ response, json });
  });
  try {
    await open(page);
    const inspector = await openModel(page, id);
    await tab(page, "Model sections", "Settings").click();
    const images = inspector.getByRole("switch", { name: "Image input" });
    await expect(images).toBeChecked();
    await expect(inspector.getByRole("form", { name: "Engine launch settings" })).toHaveCount(0);
    await expect(inspector.locator(".hidden-settings")).toContainText("Prompt cache memory");
    await noHorizontalOverflow(page, "Chat settings");
    await images.click();
    await expect.poll(() => sent).toEqual([{ vision: false }]);
  } finally {
    await service.remove(id);
  }
});

test("a context that doesn't fit offers an 8-bit KV cache when that makes it fit", async ({ page, request }) => {
  const service = api(request);
  const fixture = await service.source();
  const id = `browser.smaller-${project()}`;
  await service.remove(id);
  await service.register({ id, model_file: fixture.model_file, provider: "llama-cpp", options: { context_tokens: 1024 }, command: fixture.command, args: [...fixture.args, "--ctx-size", "1024"] });
  await page.route(`**/models/${encodeURIComponent(id)}/fit*`, async (route) => {
    const query = new URL(route.request().url()).searchParams;
    await route.fulfill({ json: { source: "estimate", total_bytes: 8 * 2 ** 30, budget_bytes: 6 * 2 ** 30, available_bytes: 6 * 2 ** 30, plan: { slots: 1 }, fits: query.get("context_tokens") !== "900000" || query.get("kv_cache_type") === "q8_0" } });
  });
  try {
    await open(page);
    const inspector = await openModel(page, id);
    await tab(page, "Model sections", "Settings").click();
    const panel = inspector.getByRole("region", { name: "Context and launch profile" });
    const smaller = panel.getByRole("button", { name: "Use 8-bit" });
    await expect(panel.getByLabel("Context per request", { exact: true })).toHaveValue("1024");
    await expect(smaller).toHaveCount(0);
    await panel.getByLabel("Context per request", { exact: true }).fill("900000");
    await smaller.click();
    await expect(smaller).toHaveCount(0);
    await expect(panel.locator(".hidden-settings")).toContainText("KV cache");
    await panel.getByRole("button", { name: "Cancel", exact: true }).click();
  } finally {
    await service.remove(id);
  }
});

test("selected models change policy together and the list sorts", async ({ page, request }) => {
  const service = api(request);
  const fixture = await service.source();
  const ids = [`browser.bulk-a-${project()}`, `browser.bulk-b-${project()}`];
  for (const id of ids) { await service.remove(id); await service.register({ id, model_file: fixture.model_file, command: fixture.command, args: fixture.args }); }
  try {
    await open(page);
    await navigate(page, "Models");
    await showAllModels(page);
    const table = page.getByRole("table", { name: "Registered models" });
    for (const id of ids) await table.getByLabel(`Select ${id}`).check();
    const bar = page.getByRole("toolbar", { name: "Selected models" });
    await expect(bar).toContainText("2 selected");
    await expect(bar.getByRole("button", { name: /^Load/ })).toBeDisabled();
    await bar.getByLabel("Set loading policy for selected models").selectOption("on-demand");
    await expect(bar).toHaveCount(0);
    await expect.poll(async () => (await Promise.all(ids.map((id) => service.model(id)))).map((model) => model?.policy)).toEqual(["on-demand", "on-demand"]);
    for (const id of ids) await table.getByLabel(`Select ${id}`).check();
    await page.getByRole("toolbar", { name: "Selected models" }).getByRole("button", { name: "Clear" }).click();
    await expect(table.getByLabel(`Select ${ids[0]}`)).not.toBeChecked();
    if (project() === "desktop") {
      await table.getByRole("button", { name: "Model", exact: true }).click();
      await table.getByRole("button", { name: "Model", exact: true }).click();
      const names = await table.locator(".model-row:not(.file-row) .model-name").allTextContents();
      const sorted = await page.evaluate((list) => [...list].sort((left, right) => right.localeCompare(left)), names);
      expect(names).toEqual(sorted);
    }
    await page.getByRole("button", { name: "Check for updates", exact: true }).click();
    await expect(toasts(page)).toContainText(/updates|couldn't be checked|unavailable/i);
  } finally {
    for (const id of ids) await service.remove(id);
  }
});

test("a model with thinking levels offers them in the chat test", async ({ page }) => {
  await page.route("**/v1/juiced/catalog", async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    for (const model of body.data) if (model.id === hotModel) model.thinking = { supported: true, effort_levels: ["low", "high", "xhigh"], default_choice: "high", choices: [{ value: "none", request: { chat_template_kwargs: { enable_thinking: false } } }, ...["low", "high", "xhigh"].map((value) => ({ value, request: { reasoning_effort: value } }))] };
    await route.fulfill({ response, json: body });
  });
  await open(page);
  await navigate(page, "Test services");
  await tryModel(page, hotModel);
  await expect(page.getByRole("switch", { name: "Thinking" })).toHaveCount(0);
  const level = page.getByRole("combobox", { name: "Thinking" });
  await expect(level.locator("option")).toHaveText(["Off", "Low", "High (default)", "Extra high"]);
  await expect(level).toHaveValue("high");
  await level.selectOption("none");
  await tryModel(page, speechModel);
  await tryModel(page, hotModel);
  await expect(level).toHaveValue("high");
  await level.selectOption("xhigh");
  const chat = page.getByRole("region", { name: "Chat test" });
  await chat.getByLabel("Prompt").fill("Think hard");
  const request = () => page.waitForRequest((outgoing) => outgoing.method() === "POST" && new URL(outgoing.url()).pathname === "/v1/chat/completions");
  const sent = request();
  await chat.getByRole("button", { name: "Send" }).click();
  expect((await sent).postDataJSON()).toMatchObject({ reasoning_effort: "xhigh" });
  await level.selectOption("none");
  await expect(chat.getByRole("button", { name: "Send" })).toBeVisible({ timeout: 20000 });
  await chat.getByLabel("Prompt").fill("Answer directly");
  const off = request();
  await chat.getByRole("button", { name: "Send" }).click();
  const body = (await off).postDataJSON();
  expect(body).toMatchObject({ chat_template_kwargs: { enable_thinking: false } });
  expect(body).not.toHaveProperty("reasoning_effort");
});

test("chat tests send max tokens and the thinking switch", async ({ page }) => {
  await open(page);
  await navigate(page, "Test services");
  await tryModel(page, hotModel);
  await page.getByLabel("Max tokens per reply").fill("64");
  await page.getByRole("switch", { name: "Thinking" }).click();
  const chat = page.getByRole("region", { name: "Chat test" });
  await chat.getByLabel("Prompt").fill("Short answer");
  const sent = page.waitForRequest((outgoing) => outgoing.method() === "POST" && new URL(outgoing.url()).pathname === "/v1/chat/completions");
  await chat.getByRole("button", { name: "Send" }).click();
  expect((await sent).postDataJSON()).toMatchObject({ max_tokens: 64, chat_template_kwargs: { enable_thinking: false } });
  await page.getByRole("switch", { name: "Thinking" }).click();
  await expect(chat.getByRole("button", { name: "Send" })).toBeVisible({ timeout: 20000 });
  await chat.getByLabel("Prompt").fill("Again");
  const again = page.waitForRequest((outgoing) => outgoing.method() === "POST" && new URL(outgoing.url()).pathname === "/v1/chat/completions");
  await chat.getByLabel("Prompt").press("Enter");
  expect((await again).postDataJSON().chat_template_kwargs).toBeUndefined();
});

test("transcription converts other audio to 16 kHz mono WAV before upload", async ({ page }) => {
  const rate = 44100, frames = rate / 2;
  const wav = Buffer.alloc(44 + frames * 4);
  wav.write("RIFF", 0); wav.writeUInt32LE(36 + frames * 4, 4); wav.write("WAVEfmt ", 8); wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(2, 22);
  wav.writeUInt32LE(rate, 24); wav.writeUInt32LE(rate * 4, 28); wav.writeUInt16LE(4, 32); wav.writeUInt16LE(16, 34); wav.write("data", 36); wav.writeUInt32LE(frames * 4, 40);
  for (let frame = 0; frame < frames; frame++) { const sample = Math.round(Math.sin(frame / 20) * 8000); wav.writeInt16LE(sample, 44 + frame * 4); wav.writeInt16LE(sample, 46 + frame * 4); }
  await open(page);
  await navigate(page, "Test services");
  await tryModel(page, speechModel);
  const panel = page.getByRole("region", { name: "Transcription test" });
  await expect(panel.getByRole("button", { name: "Record" })).toBeVisible();
  await panel.getByLabel("Audio file").setInputFiles({ name: "stereo.wav", mimeType: "audio/wav", buffer: wav });
  await page.evaluate(() => {
    const original = window.fetch;
    window.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
      if (init?.body instanceof FormData) {
        const file = init.body.get("file") as File;
        (window as any).sentAudio = { name: file.name, header: Array.from(new Uint8Array(await file.slice(0, 44).arrayBuffer())) };
      }
      return original(input, init);
    }) as typeof fetch;
  });
  await panel.getByRole("button", { name: "Transcribe" }).click();
  await expect.poll(() => page.evaluate(() => (window as any).sentAudio ?? null)).not.toBeNull();
  const sent = await page.evaluate(() => (window as any).sentAudio as { name: string; header: number[] });
  const header = Buffer.from(sent.header);
  expect(header.toString("latin1", 8, 16)).toBe("WAVEfmt ");
  expect([header.readUInt16LE(22), header.readUInt32LE(24), header.readUInt16LE(34)]).toEqual([1, 16000, 16]);
  expect(sent.name).toBe("stereo.wav");
  await expect(panel.locator("[aria-live=polite]")).toContainText("Fixture speech", { timeout: 20000 });
});

test("cache limits save a disk budget, a per-model budget and how long unused conversations stay", async ({ page, request }) => {
  const service = api(request);
  await open(page);
  await navigate(page, "Cache");
  const limits = page.getByRole("form", { name: "Cache limits" });
  await limits.getByLabel("Days to keep unused conversations").fill("30");
  await limits.getByLabel("Disk budget in GiB").fill("6");
  await limits.getByLabel("Disk budget per model in GiB").fill("5");
  await limits.getByRole("button", { name: "Save" }).click();
  await expect(toasts(page).getByRole("status")).toContainText("Saved the conversation cache limits.");
  const settings = async () => (await service.json<{ settings: Record<string, unknown> }>("/v1/juiced/cache/sessions")).settings;
  expect(await settings()).toMatchObject({ retention_days: 30, budget_bytes: 6 * 1024 ** 3, model_budget_bytes: 5 * 1024 ** 3 });
  await limits.getByLabel("Disk budget per model in GiB").fill("7");
  await limits.getByRole("button", { name: "Save" }).click();
  await expect(limits.getByRole("alert")).toHaveText("Per model must be 0.0625 GiB up to the disk budget (6 GiB).");
  await limits.getByLabel("Disk budget per model in GiB").fill("4");
  await limits.getByLabel("Days to keep unused conversations").fill("0");
  await limits.getByRole("button", { name: "Save" }).click();
  await expect(limits.getByRole("alert")).toContainText("1 to 365 days");
  await limits.getByLabel("Days to keep unused conversations").fill("");
  await limits.getByLabel("Disk budget in GiB").fill("8");
  await limits.getByRole("button", { name: "Save" }).click();
  await expect.poll(async () => (await settings()).retention_days).toBeUndefined();
  expect(await settings()).toMatchObject({ budget_bytes: 8 * 1024 ** 3, model_budget_bytes: 4 * 1024 ** 3 });
});

test("Slots changes how many requests a llama.cpp model serves and updates the estimate", async ({ page, request }) => {
  const service = api(request);
  const fixture = await service.source();
  const id = `browser.slots-${project()}`;
  const path = `/v1/models/${encodeURIComponent(id)}/options`;
  await service.remove(id);
  await service.register({ id, model_file: fixture.model_file, provider: "llama-cpp", options: { context_tokens: 1024, threads: null, gpu_layers: 0, parallel_slots: 1 }, command: fixture.command, args: [...fixture.args, "--ctx-size", "1024"] });
  const asked: string[] = [];
  page.on("request", (sent) => { if (sent.url().includes(`/models/${encodeURIComponent(id)}/fit`)) asked.push(new URL(sent.url()).searchParams.get("parallel_slots") ?? ""); });
  try {
    await open(page);
    const inspector = await openModel(page, id);
    await tab(page, "Model sections", "Settings").click();
    const panel = inspector.getByRole("region", { name: "Context and launch profile" });
    const slots = panel.getByLabel("Slots", { exact: true });
    await expect(slots).toHaveValue("1");
    await slots.fill("0");
    await panel.getByRole("button", { name: "Save", exact: true }).click();
    await expect(panel.getByRole("alert")).toContainText("Slots must be between 1 and 65536");
    await slots.fill("2");
    await expect.poll(() => asked).toContain("2");
    await expect(panel.getByLabel("Context per request", { exact: true })).toHaveValue("1024");
    await panel.getByRole("button", { name: "Save", exact: true }).click();
    await expect(toasts(page).getByRole("status")).toContainText(`Saved launch settings for ${id}.`);
    expect((await service.json<{ saved: { parallel_slots: number }; physical_slots: number }>(path))).toMatchObject({ saved: { parallel_slots: 2 }, physical_slots: 2 });
    await expect.poll(async () => (await service.model(id) as unknown as { max_inflight: number }).max_inflight).toBe(2);
    expect((await service.json<{ saved: { context_tokens: number } }>(path)).saved.context_tokens).toBe(2048);
    await expect(panel.getByLabel("Context per request", { exact: true })).toHaveValue("1024");
  } finally {
    await service.remove(id);
  }
});
