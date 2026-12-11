import { describe, expect, test } from "bun:test";
import { parseEngineSettings, settingsDraft, settingsPatch } from "../src/engineSettingsData";

const settings = parseEngineSettings({
  schema: {
    groups: [{ id: "context", label: "Context and requests" }, { id: "kv_cache", label: "KV cache" }],
    fields: [
      { key: "context_tokens", group: "context", label: "Context", help: "", kind: "count", min: 256, max: 1048576, advanced: false },
      { key: "kv_cache_bytes", group: "kv_cache", label: "KV cache size", help: "", kind: "bytes", min: 67108864, max: 1099511627776, advanced: false },
      { key: "kv_cache_type", group: "kv_cache", label: "KV cache precision", help: "", kind: "choice", choices: ["auto", "fp8"], advanced: false },
      { key: "prefix_caching", group: "prompt_cache", label: "Prefix caching", help: "", kind: "switch", advanced: false },
      { key: "temperature", group: "sampling", label: "Temperature", help: "", kind: "decimal", min: 0, max: 100, advanced: false },
      { key: "ignored", kind: "mystery" },
    ],
  },
  values: { context_tokens: 4096, kv_cache_bytes: 1073741824, kv_cache_type: null, prefix_caching: false, temperature: null },
})!;

describe("engine settings", () => {
  test("the service schema becomes a draft with GiB, switches and empty defaults", () => {
    expect(settings.fields.map((field) => field.key)).toEqual(["context_tokens", "kv_cache_bytes", "kv_cache_type", "prefix_caching", "temperature"]);
    expect(settingsDraft(settings)).toEqual({ context_tokens: "4096", kv_cache_bytes: "1", kv_cache_type: "", prefix_caching: "off", temperature: "" });
    expect(parseEngineSettings({ values: {} })).toBeNull();
  });
  test("only changed settings are sent, empty restores the default, and bad values say why", () => {
    const saved = settingsDraft(settings);
    expect(settingsPatch(settings, saved, { ...saved, kv_cache_bytes: "2.5", kv_cache_type: "fp8", prefix_caching: "on", context_tokens: "" })).toEqual({ context_tokens: null, kv_cache_bytes: 2684354560, kv_cache_type: "fp8", prefix_caching: true });
    expect(settingsPatch(settings, saved, saved)).toEqual({});
    expect(() => settingsPatch(settings, saved, { ...saved, context_tokens: "12.5" })).toThrow("whole number");
    expect(() => settingsPatch(settings, saved, { ...saved, context_tokens: "100" })).toThrow("from 256");
    expect(() => settingsPatch(settings, saved, { ...saved, kv_cache_type: "q4_0" })).toThrow("one of auto, fp8");
    expect(() => settingsPatch(settings, saved, { ...saved, temperature: "hot" })).toThrow("a number");
  });
});
