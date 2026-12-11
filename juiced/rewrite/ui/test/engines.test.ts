import { describe, expect, test } from "bun:test";
import { checkedText, downloadSize, engineChoices, engineGroups, installBusy, lastFailure, modelEngine, parseEngines, shownByDefault } from "../src/engines";
import { engineBuilds, moveTarget } from "../src/EngineDetail";
import { parseSystemInfo } from "../src/hardware";

const describe_ = (engine: string, display: string, purpose: string, recipe: string) => ({ engine, display, purpose, recipe, tasks: [], formats: [], kind: engine === "vllm" ? "environment" : "binary", backends: [] });
const engines = parseEngines({
  generation: 3,
  engines: [describe_("llama.cpp", "llama.cpp", "Chat and embeddings", "llamacpp"), describe_("whisper.cpp", "whisper.cpp", "Speech to text", "whispercpp"), describe_("fastflowlm", "FastFlowLM", "Chat on the NPU", "flm"), describe_("vllm", "vLLM", "Chat with original checkpoints", "vllm")],
  installable: [
    { engine: "llama.cpp", backend: "cpu", availability: "available", recommended: false, installed_package: null, reasons: [], build: { archive_bytes: 22886629 } },
    { engine: "llama.cpp", backend: "rocm", availability: "available", recommended: true, installed_package: "package-rocm", reasons: [], build: { archive_bytes: 287482076, runtime: { archive_bytes: 1972096149 } } },
    { engine: "llama.cpp", backend: "cuda", availability: "unavailable", recommended: false, installed_package: null, reasons: [{ message: "No NVIDIA GPU detected." }], build: null },
    { engine: "whisper.cpp", backend: "vulkan", availability: "available", recommended: true, installed_package: null, reasons: [], build: { archive_bytes: 43770408 } },
    { engine: "fastflowlm", backend: "npu", availability: "unavailable", recommended: false, installed_package: null, reasons: [{ message: "No AMD NPU detected." }], build: { archive_bytes: 45752536 } },
    { engine: "llama.cpp", backend: "hrx", availability: "unavailable", recommended: false, installed_package: null, reasons: [{ message: "No AMD GPU detected." }], build: { archive_bytes: 37305496 } },
    { engine: "vllm", backend: "cuda", availability: "available", recommended: false, installed_package: null, reasons: [], build: { archive_bytes: 16671812, environment: { installed_bytes: 12884901888 } } },
  ],
  installed: [
    { package: "package-rocm", engine: "llama.cpp", backend: null, release: { backend: "rocm" }, models: [{ model: "a" }, { model: "b" }] },
    { package: "package-local", engine: "llama.cpp", backend: null, release: null, models: [{ model: "c" }] },
  ],
  jobs: [{ id: "job-1", engine: "whisper.cpp", backend: "vulkan", state: "downloading", downloaded_bytes: 10, total_bytes: 100 }],
});
const backends = parseSystemInfo({ devices: {}, backends: [
  { recipe: "llamacpp", display_name: "Llama.cpp GPU", backend: "metal", state: "unavailable", reasons: [{ code: "os", message: "Requires macOS." }] },
  { recipe: "llamacpp", display_name: "Llama.cpp GPU", backend: "system", state: "unknown", reasons: [] },
  { recipe: "vllm", display_name: "vLLM ROCm", backend: "rocm", tier: "experimental", state: "available", reasons: [] },
  { recipe: "ryzenai-llm", display_name: "Ryzen AI LLM", backend: "npu", tier: "core", state: "available", reasons: [] },
  { recipe: "llamacpp-hrx", display_name: "HRX GPU", backend: "hrx", tier: "experimental", state: "unavailable", reasons: [{ code: "no_amd_gpu", message: "No AMD GPU detected." }] },
] }).backends;

describe("engine groups", () => {
  const groups = engineGroups(engines, backends);
  const llama = groups.find((group) => group.key === "llama.cpp")!;
  test("text engines group under their engine, and Python environments show their installed size", () => {
    expect(groups.filter((group) => group.chips.some((chip) => chip.backend === "hrx")).map((group) => group.key)).toEqual(["llama.cpp"]);
    const vllm = groups.find((group) => group.key === "vllm")!;
    expect(vllm).toMatchObject({ name: "vLLM", purpose: "Chat with original checkpoints" });
    expect(vllm.chips.map((chip) => [chip.label, chip.state, chip.download_bytes])).toEqual([["CUDA", "installable", 12884901888], ["ROCm", "no-installer", null]]);
  });
  test("download sizes include the bundled runtime and pick a readable unit", () => {
    expect(engines.installable[1]!.archive_bytes).toBe(287482076 + 1972096149);
    expect(engines.installable[0]!.archive_bytes).toBe(22886629);
    expect([2727511, 22886629, 132320778, 1069727615, 287482076 + 1972096149, 4000, null].map(downloadSize)).toEqual(["2.6 MiB", "21.8 MiB", "126.2 MiB", "1.0 GiB", "2.1 GiB", "3.9 KiB", ""]);
  });
  test("installed builds lead, carry model counts and keep the recommended mark", () => {
    expect(llama.chips.map((chip) => [chip.label, chip.state])).toEqual([["ROCm", "installed"], ["Imported", "installed"], ["CPU", "installable"], ["CUDA", "unavailable"], ["HRX", "unavailable"], ["Metal", "unavailable"]]);
    expect(llama.chips[0]).toMatchObject({ recommended: true, models: 2 });
    expect(llama.chips[1]!.models).toBe(1);
    expect(llama.chips.find((chip) => chip.backend === "metal")!.reason).toBe("Requires macOS.");
  });
  test("active jobs show as installing and builds that can't install here stay hidden by default", () => {
    expect(groups.find((group) => group.key === "whisper.cpp")!.chips[0]!.state).toBe("installing");
    expect(groups.find((group) => group.key === "fastflowlm")!.chips.some(shownByDefault)).toBe(false);
    const ryzenai = groups.find((group) => group.key === "recipe:ryzenai-llm")!;
    expect(ryzenai).toMatchObject({ installable: false, name: "Ryzen AI LLM", purpose: "No installer yet" });
    expect(ryzenai.chips[0]!.state).toBe("no-installer");
    expect(groups.at(-1)!.key).toBe("recipe:ryzenai-llm");
    expect(groups.flatMap((group) => group.chips).some((chip) => chip.backend === "system")).toBe(false);
  });
});

describe("engine builds", () => {
  const builds = engineBuilds({ ...engines, installed: [...engines.installed, { package: "package-old", engine: "llama.cpp", backend: "rocm", tag: "b1338", models: ["d"] }] }, "llama.cpp");
  test("an older build moves its models to the current build of the same backend", () => {
    const old = builds.find((build) => build.package === "package-old")!;
    expect(builds.map((build) => [build.package, build.current])).toEqual([["package-rocm", true], ["package-local", false], ["package-old", false]]);
    expect(moveTarget(builds, old)?.package).toBe("package-rocm");
    expect(moveTarget(builds, builds[0])).toBeNull();
    expect(moveTarget(builds, builds[1])).toBeNull();
  });
  test("a model names the engine build it runs on", () => {
    expect(modelEngine(engines, { id: "a" })).toEqual({ engine: "llama.cpp", display: "llama.cpp", backend: "ROCm", tag: null });
    expect(modelEngine(engines, { id: "z", runtime_package: "package-local" })?.engine).toBe("llama.cpp");
    expect(modelEngine(engines, { id: "z" })).toBeNull();
  });
});

describe("failed installs", () => {
  const failed = { ...engines, jobs: [...engines.jobs, { id: "job-0", engine: "llama.cpp", backend: "cpu", state: "failed", downloaded_bytes: 5, total_bytes: 9, error: "engine_hash_mismatch", package: null }] };
  test("the last failed install stays on its build until a later install replaces it", () => {
    expect(lastFailure(failed, "llama.cpp", "cpu")).toBe("the download did not match its published checksum. (engine_hash_mismatch)");
    const chip = engineGroups(failed, []).find((group) => group.key === "llama.cpp")!.chips.find((entry) => entry.backend === "cpu")!;
    expect([chip.state, chip.failure]).toEqual(["installable", lastFailure(failed, "llama.cpp", "cpu")]);
    const retried = { ...failed, jobs: [...failed.jobs, { ...failed.jobs.at(-1)!, id: "job-1", state: "downloading", error: null }] };
    expect(lastFailure(retried, "llama.cpp", "cpu")).toBeNull();
    expect(installBusy(retried)).toBe(true);
    expect(lastFailure(failed, "llama.cpp", "rocm")).toBeNull();
  });
});

describe("engine choices", () => {
  test("lists the base engine first, then the engines offered in its place", () => {
    const engines = parseEngines({ generation: 1, engines: [
      { engine: "llama.cpp", display: "llama.cpp", recipe: "llamacpp" },
      { engine: "mistralrs", display: "mistral.rs", recipe: "mistralrs", alternative_to: "llama.cpp" },
      { engine: "ds4", display: "DwarfStar4", recipe: "ds4" },
    ], installable: [], installed: [], jobs: [] });
    expect(engineChoices(engines, "llama.cpp")).toEqual(["llama.cpp", "mistralrs"]);
    expect(engineChoices(engines, "whisper.cpp")).toEqual(["whisper.cpp"]);
    expect(engines.descriptors[1]!.alternativeTo).toBe("llama.cpp");
  });
  test("an engine that runs only some GGUF architectures is offered when the file's is one of them or unknown", () => {
    const engines = parseEngines({ generation: 1, engines: [
      { engine: "llama.cpp", display: "llama.cpp", recipe: "llamacpp" },
      { engine: "mistralrs", display: "mistral.rs", recipe: "mistralrs", alternative_to: "llama.cpp" },
      { engine: "strata", display: "Strata", recipe: "strata", alternative_to: "llama.cpp", architectures: ["qwen35moe"] },
    ], installable: [], installed: [], jobs: [] });
    expect(engineChoices(engines, "llama.cpp", "qwen35moe")).toEqual(["llama.cpp", "mistralrs", "strata"]);
    expect(engineChoices(engines, "llama.cpp", "qwen3")).toEqual(["llama.cpp", "mistralrs"]);
    expect(engineChoices(engines, "llama.cpp", null)).toEqual(["llama.cpp", "mistralrs", "strata"]);
  });
});

describe("upstream updates", () => {
  const document = (row: Record<string, unknown>, updates: unknown = { checked_at_unix_ms: 1_000_000, checking: false, failed_repositories: ["pwilkin/openmoss"] }) => parseEngines({
    generation: 4,
    engines: [describe_("llama.cpp", "llama.cpp", "Chat and embeddings", "llamacpp")],
    installable: [{ engine: "llama.cpp", backend: "vulkan", availability: "available", recommended: true, reasons: [], build: { tag: "b13100", archive_bytes: 50 }, ...row }],
    installed: [{ package: "package-old", engine: "llama.cpp", release: { backend: "vulkan", tag: "b13035" }, models: [{ model: "a" }] }],
    jobs: [],
    updates,
  });
  test("a newer upstream release is an update from the installed build, naming the tested one", () => {
    const engines = document({ installed_package: null, tested_tag: "b13035", upstream: { published_at: "2026-12-08T01:02:03Z", release_url: "https://github.com/ggml-org/llama.cpp/releases/tag/b13100" } });
    const chip = engineGroups(engines, [])[0]!.chips.find((entry) => entry.key === "llama.cpp:vulkan")!;
    expect(chip).toMatchObject({ state: "installable", version: "b13100", replaces: "b13035", tested: "b13035", upstream: { published_at: "2026-12-08T01:02:03Z" } });
    expect(engines.updates).toEqual({ checked_at_unix_ms: 1_000_000, checking: false, failed: ["pwilkin/openmoss"] });
  });
  test("the tested release is offered as before when no upstream release is newer", () => {
    const chip = engineGroups(document({ installed_package: null, build: { tag: "b13035" } }, undefined), [])[0]!.chips.find((entry) => entry.key === "llama.cpp:vulkan")!;
    expect(chip).toMatchObject({ tested: null, upstream: null, version: "b13035" });
  });
  test("the toolbar says when Juiced last looked upstream", () => {
    expect(checkedText({ checked_at_unix_ms: null, checking: false, failed: [] })).toBe("Not checked for updates yet");
    expect(checkedText({ checked_at_unix_ms: 0, checking: true, failed: [] })).toBe("Checking for updates…");
    expect(checkedText({ checked_at_unix_ms: 0, checking: false, failed: [] }, 20_000)).toBe("Checked for updates just now");
    expect(checkedText({ checked_at_unix_ms: 0, checking: false, failed: [] }, 5 * 60_000)).toBe("Checked for updates 5 min ago");
    expect(checkedText({ checked_at_unix_ms: 0, checking: false, failed: [] }, 3 * 3_600_000)).toBe("Checked for updates 3 h ago");
  });
});
