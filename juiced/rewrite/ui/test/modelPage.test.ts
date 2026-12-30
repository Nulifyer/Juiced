import { expect, test } from "bun:test";
import type { Model } from "../src/domain";
import { aliasThinkingChoices, missingAliasLevel, languageChoices, modelExample, readyLine, thinkingChoices, tokenCount } from "../src/modelPage";
import { hiddenSettings } from "../src/ContextInspector";
import { parseLaunchFields, tunedDraft, tunedFields } from "../src/modelSettings";
import launchFields from "../../service/src/launch_fields.json";

const model = (values: Partial<Model>) => ({ id: "m", operations: ["chat/completions"], max_inflight: 1, loaded: true, ...values }) as Model;

test("the ready line says what a chat model does as it is set up", () => {
  expect(readyLine(model({ max_inflight: 2, vision: true, context: { per_request_tokens: 32768 } as Model["context"], thinking: { supported: true, default: "on", default_level: "low" } as Model["thinking"] }))).toBe("Chat with images. 32K context per request, 2 requests at once. Thinks at Low by default.");
  expect(readyLine(model({ thinking: { supported: true, default: "on", default_level: "none" } as Model["thinking"] }))).toBe("Chat. 1 request at once. Thinking is off by default.");
  expect(readyLine(model({ operations: ["embeddings"], embedding_dimensions: 1024 }))).toBe("Turns text into vectors of 1,024 numbers.");
  expect(tokenCount(4000)).toBe("4,000");
});

test("Thinking is offered only when the model has something to choose", () => {
  const thinking = (values: object) => model({ thinking: { supported: true, request_control: null, default: "on", default_level: null, effort_levels: [], ...values } as unknown as Model["thinking"] });
  expect(thinkingChoices(model({}))).toBeNull();
  expect(thinkingChoices(thinking({}))).toBeNull();
  expect(thinkingChoices(thinking({ supported: false, effort_levels: ["low"] }))).toBeNull();
  expect(thinkingChoices(thinking({ effort_levels: ["low", "high"] }))?.choices.map(([value]) => value)).toEqual(["", "none", "low", "high"]);
  expect(thinkingChoices(thinking({ default_level: "medium", effort_levels: ["low"] }))).toMatchObject({ value: "medium" });
});

test("example requests quote the model ID and mention a key only when one is needed", () => {
  const open = modelExample(model({ id: "it's" }), "http://host:1", false)!;
  expect(open.text).toContain(`"model":"it'\\''s"`);
  expect(open.text).not.toContain("Authorization");
  const keyed = modelExample(model({ operations: ["audio/transcriptions"] }), "http://host:1", true)!;
  expect(keyed.endpoint).toBe("http://host:1/v1/audio/transcriptions");
  expect(keyed.text).toContain("Bearer YOUR_API_KEY");
});

test("a saved language the list lacks is still offered", () => {
  expect(languageChoices("gsw").some(([code]) => code === "gsw")).toBe(true);
  expect(languageChoices(null).find(([code]) => code === "de")).toEqual(["de", "German"]);
});

test("saved settings that only Advanced shows are named", () => {
  const draft = { context: "", threads: "8", gpu: "0", slots: "" };
  expect(hiddenSettings({ ...tunedDraft({}, []), temperature: "0.5", top_k: "20", cache_type_k: "q8_0", cache_type_v: "q8_0" }, draft, true, tunedFields(parseLaunchFields(launchFields.llama)))).toEqual(["CPU only", "threads", "Top K", "KV cache"]);
});

test("a tested thinking level is the default until the model has its own", () => {
  const thinking = { supported: true, request_control: "reasoning_effort", default: null, default_level: null, effort_levels: ["low", "xhigh"], recipe: { level: "low", reason: "Faster." } };
  const tested = model({ thinking: thinking as unknown as Model["thinking"] });
  expect(thinkingChoices(tested)?.choices[0]).toEqual(["", "Tested default (Low)"]);
  expect(readyLine(tested)).toContain("Thinks at Low by default.");
  expect(readyLine(model({ thinking: { ...thinking, default_level: "xhigh" } as unknown as Model["thinking"] }))).not.toContain("at Low");
});

test("a speech model says its longest clip and offers only its languages", () => {
  const speech = model({ operations: ["audio/transcriptions"], speech: { max_seconds: 35, languages: ["en", "de"] } });
  expect(readyLine(speech)).toBe("Speech to text in 2 languages. Clips can be up to 35 seconds long.");
  expect(languageChoices(null, speech.speech!.languages).map(([code]) => code)).toEqual(["en", "de"]);
});

test("an alias offers a model's levels and keeps a saved one the model lost", () => {
  const thinking = { supported: true, request_control: "reasoning_effort", default: null, default_level: null, effort_levels: ["low", "high"] };
  const levels = model({ thinking: thinking as unknown as Model["thinking"] });
  expect(aliasThinkingChoices(levels, null)?.map(([level]) => level)).toEqual(["", "none", "low", "high"]);
  expect(aliasThinkingChoices(undefined, null)).toBeNull();
  expect(aliasThinkingChoices(undefined, "low")).toEqual([["", "As requested"], ["low", "Always low"]]);
  const running = model({ thinking: levels.thinking, loaded: true });
  expect(aliasThinkingChoices(running, "xhigh")?.at(-1)).toEqual(["xhigh", "Always extra high (not on this model)"]);
  expect(missingAliasLevel(running, "low")).toBeNull();
  expect(missingAliasLevel({ ...running, loaded: false }, "xhigh")).toBeNull();
});
