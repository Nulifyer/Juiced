import { describe, expect, test } from "bun:test";
import { cleanPredictions, type Model } from "../src/domain";
import { forcedNote, versionLabel } from "../src/LoadProblem";
import { codeMessage } from "../src/modelErrors";

const model: Model = { id: "qwen", policy: "on-demand", revision: 1, state: "failed", downloaded: true, loaded: false, pid: null, active_requests: 0, max_inflight: 1, resident_bytes: 1024, operations: ["chat/completions"], error: "engine_unsupported_model" };
const support = { engine: "llama.cpp", display: "llama.cpp", backend: "vulkan", package: "package-a", version: "llama.cpp-b13046", architecture: "qwen9", kind: "architecture", detail: "qwen9", log_line: "unknown model architecture: 'qwen9'", model: "qwen", failed_at_unix_ms: 1, message: "This llama.cpp build (version b13046) can't run qwen9. A newer build may.", update: { tag: "llama.cpp-b13146", tested: false }, tested_tag: "llama.cpp-b13046", updates_checked: true, alternatives: [{ engine: "ik_llama.cpp", display: "ik_llama.cpp", installed: false }] };

describe("load problems", () => {
  test("release tags read without the engine prefix", () => {
    expect(versionLabel("llama.cpp", "llama.cpp-b13146")).toBe("b13146");
    expect(versionLabel("ik_llama.cpp", "ik_llama.cpp-b5407")).toBe("b5407");
    expect(versionLabel("llama.cpp", "b13146")).toBe("b13146");
  });

  test("an engine refusal the console can read is kept and a malformed one is dropped", () => {
    expect(cleanPredictions({ ...model, engine_support: support }).engine_support?.update?.tag).toBe("llama.cpp-b13146");
    expect(cleanPredictions({ ...model, engine_support: { ...support, update: null, updates_checked: false } }).engine_support?.update).toBeNull();
    const broken = { ...support, alternatives: [{ engine: 3 }] } as unknown as Model["engine_support"];
    expect(cleanPredictions({ ...model, engine_support: broken }).engine_support).toBeUndefined();
    expect(cleanPredictions({ ...model, engine_support: { ...support, message: undefined } as unknown as Model["engine_support"] }).engine_support).toBeUndefined();
    expect(cleanPredictions(model).id).toBe("qwen");
  });

  test("a forced load says what it went past", () => {
    const forced = { ...model, loaded: true, state: "ready" as const, error: null, forced_load: { reasons: ["memory_estimate"], reservation_bytes: 12 * 1024 ** 3, free_bytes: 4 * 1024 ** 3, forced_at_unix_ms: 1 } };
    expect(forcedNote(forced)).toBe("Loaded anyway, past the memory estimate (12.0 GiB needed, 4.0 GiB free).");
    expect(forcedNote({ ...forced, forced_load: { ...forced.forced_load, reasons: ["engine_support", "memory_estimate"] } })).toBe("Loaded anyway, although this engine build refused the model before and past the memory estimate (12.0 GiB needed, 4.0 GiB free).");
    expect(forcedNote(model)).toBeNull();
    expect(cleanPredictions({ ...forced, forced_load: { reasons: "memory" } as unknown as Model["forced_load"] }).forced_load).toBeUndefined();
  });

  test("load failures after a download name the way forward", () => {
    expect(codeMessage("engine_unsupported_model")).toContain("update the engine");
    expect(codeMessage("resident_budget")).toContain("load it anyway");
  });
});
