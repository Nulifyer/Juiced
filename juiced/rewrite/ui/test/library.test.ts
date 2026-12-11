import { expect, test } from "bun:test";
import { effectiveSort, parseTensorRead, parseTensors, tensorsReadable, weightsText, withTensors, fitBudget, fitLabel, flmJob, flmResults, mergePages, metadataNoteText, npuEngine, parseFlm, parseSearch, progress, quantFit, quantKey, rowQuant, searchEngineOptions, searchPath, sorts, unsupportedText, type Search } from "../src/libraryData";

test("checkpoint variants keep their engine, member files and hub credential state", () => {
  const result = parseSearch({
    artifact_generation: 4, offline: false,
    sources: { huggingface: { status: "ok", authenticated: true } },
    data: [{ repo: "Qwen/Qwen3-0.6B", name: "Qwen3-0.6B", gated: false, quants: [{
      label: "Checkpoint", kind: "checkpoint", format: "transformers", engine: "vllm", file: "config.json", parts: 1, bytes: 1519182365, pullable: true,
      files: [{ file: "config.json", bytes: 726, member: "config.json" }, { file: "model.safetensors", bytes: 1503300328, member: "model.safetensors" }],
      local: { present: true, present_files: 2, set: "set-abc" },
    }, { label: "Q4_K_M", file: "m-Q4_K_M.gguf", bytes: 10 }] }],
  });
  expect(result.authenticated).toBe(true);
  const [checkpoint, quant] = result.models[0]!.quants;
  expect(checkpoint).toMatchObject({ kind: "checkpoint", engine: "vllm", set: "set-abc", present: true });
  expect(checkpoint!.files.map((file) => file.member)).toEqual(["config.json", "model.safetensors"]);
  expect(quant).toMatchObject({ kind: "quant", engine: null, files: [] });
});

test("a variant keeps its projectors, table slot, MTP head, model size and why it can't run", () => {
  const result = parseSearch({ data: [{ repo: "lab/Vision-Table-GGUF", metadata_note: "headers_rate_limited", retry_after: 42, quants: [
    { label: "IQ3_S", file: "m-IQ3_S-00001-of-00002.gguf", parts: 2, bytes: 30, model_bytes: 10, mtp: true, pullable: true,
      table: { part: 2, parts: 2, file: "ngram/t-BF16.gguf", candidates: [{ file: "ngram/t-BF16.gguf", bytes: 20, label: "BF16" }, { file: "ngram/t-Q8_0.gguf", bytes: 11, label: "Q8_0" }] },
      projectors: [{ file: "mmproj-F16.gguf", bytes: 4, label: "F16" }] },
    { label: "Q8_0", file: "speech-Q8_0.gguf", bytes: 5, unsupported: "no_engine", pullable: false },
    { label: "IQ1_M", file: "m-IQ1_M.gguf", bytes: 7, table_inside: true, resident_bytes: 4, pullable: true },
  ] }] });
  const model = result.models[0]!, [table, speech] = model.quants;
  expect(model).toMatchObject({ metadataNote: "headers_rate_limited", retryAfter: 42 });
  expect(table).toMatchObject({ bytes: 30, modelBytes: 10, mtp: true, unsupported: null, table: { part: 2, parts: 2, file: "ngram/t-BF16.gguf" }, projectors: [{ file: "mmproj-F16.gguf", bytes: 4, label: "F16" }] });
  expect(table!.table!.candidates.map((file) => file.label)).toEqual(["BF16", "Q8_0"]);
  expect(speech).toMatchObject({ modelBytes: 5, unsupported: "no_engine", table: null, projectors: [], mtp: false });
  expect(table!.tableInside).toBe(false);
  expect(model.quants[2]).toMatchObject({ tableInside: true, modelBytes: 7, fitBytes: 4 });
  expect(table).toMatchObject({ fitBytes: 10 });
  expect(rowQuant(model.quants, { gpu: 12, ram: 16 }), "fit counts the model without its table").toBe(table);
  expect(metadataNoteText(model.metadataNote, model.retryAfter)).toContain("Retry in 42 seconds");
  expect(unsupportedText("no_engine")).toBe("No Juiced engine runs this model's files.");
});

test("EXL3 bitrates on their own branches stay distinct and keep their commit", () => {
  const branch = (label: string, revision: string) => ({ label, kind: "checkpoint", format: "exl3", engine: "exllamav3", revision, file: "config.json", parts: 1, bytes: 10, pullable: true, files: [] });
  const result = parseSearch({ data: [{ repo: "turboderp/Qwen3-0.6B-exl3", quants: [branch("4.0bpw", "c".repeat(40)), branch("6.0bpw", "d".repeat(40))] }] });
  const [four, six] = result.models[0]!.quants;
  expect(four).toMatchObject({ engine: "exllamav3", revision: "c".repeat(40) });
  expect(quantKey(four!)).not.toBe(quantKey(six!));
  expect(parseSearch({ data: [{ repo: "a/b", quants: [{ label: "Q4", file: "q.gguf" }] }] }).models[0]!.quants[0]!.revision).toBeNull();
});

const flm = parseFlm({
  available: true, validation: { problems: ["Memlock limits are too low."] },
  models: [
    { checkpoint: "gemma3:1b", installed: false, footprint_gb: 1.2, kind: "chat", labels: [], registered: [] },
    { checkpoint: "gemma3:4b", installed: true, footprint_gb: 4.4, kind: "chat", labels: ["vision"], registered: ["gemma3-4b-FLM"] },
    { checkpoint: "qwen3:8b", installed: false, footprint_gb: 5.4, kind: "chat", labels: ["reasoning"], registered: [] },
    { checkpoint: "embed-gemma:300m", installed: false, footprint_gb: 0.6, kind: "embeddings", labels: [], registered: [] },
  ],
  jobs: [{ checkpoint: "gemma3:1b", state: "failed", percent: null, error: "old" }, { checkpoint: "gemma3:1b", state: "pulling", percent: 40, then: { policy: "hot", state: "pending" } }],
});
const GiB = 1024 ** 3;
const quant = (label: string, gib: number | null, engine: string | null = null) => ({ ...parseSearch({ data: [{ repo: "a/b", quants: [{ label, file: `${label}.gguf`, bytes: gib === null ? null : gib * GiB, engine }] }] }).models[0]!.quants[0]! });

test("FastFlowLM chat checkpoints become one result per family with a quant per size", () => {
  const results = flmResults(flm, "", null);
  expect(results.map((item) => [item.name, item.source, item.publisher, item.task, item.quants.map((entry) => entry.label)])).toEqual([["gemma3", "flm", "FastFlowLM", "chat", ["1b", "4b"]], ["qwen3", "flm", "FastFlowLM", "chat", ["8b"]]]);
  const [small, large] = results[0]!.quants;
  expect(small).toMatchObject({ engine: npuEngine, file: "gemma3:1b", present: false, pullable: true, users: [] });
  expect(Math.round(progress(small!)!)).toBe(40);
  expect(large).toMatchObject({ file: "gemma3:4b", bytes: Math.round(4.4 * GiB), present: true, users: ["gemma3-4b-FLM"], traits: ["vision"] });
  expect(progress(large!)).toBeNull();
  expect(flmJob(flm, "gemma3:1b")?.state).toBe("pulling");
  expect(flm.problems).toEqual(["Memlock limits are too low."]);
});

test("FastFlowLM results follow the search text and the type, and need an available engine", () => {
  expect(flmResults(flm, "QWEN", null).map((item) => item.name)).toEqual(["qwen3"]);
  expect(flmResults(flm, "vision", "chat").flatMap((item) => item.quants.map((entry) => entry.file))).toEqual(["gemma3:4b"]);
  expect(flmResults(flm, "npu", null)).toHaveLength(2);
  expect(flmResults(flm, "", "embeddings")).toEqual([]);
  expect(flmResults(flm, "nothing-like-this", null)).toEqual([]);
  expect(flmResults({ ...flm, available: false }, "", null)).toEqual([]);
  expect(flmResults(null, "", null)).toEqual([]);
  const sized = (size: "small" | "medium" | "huge") => flmResults(flm, "", null, size).map((item) => [item.name, item.quants.map((entry) => entry.label)]);
  expect(sized("small"), "size tags are parameter counts").toEqual([["gemma3", ["1b"]]]);
  expect(sized("medium")).toEqual([["gemma3", ["4b"]], ["qwen3", ["8b"]]]);
  expect(sized("huge")).toEqual([]);
});

test("a quant's fit names where it runs on this machine", () => {
  const machine = { gpu: 8 * GiB, ram: 32 * GiB };
  expect(quantFit(4 * GiB, null, machine)).toBe("gpu");
  expect(quantFit(7.5 * GiB, null, machine), "weights need headroom above their size").toBe("memory");
  expect(quantFit(20 * GiB, "vllm", machine), "a GPU-only engine never falls back to the CPU").toBe("none");
  expect(quantFit(40 * GiB, null, machine)).toBe("none");
  expect(quantFit(null, null, machine)).toBe("unknown");
  expect(quantFit(4 * GiB, npuEngine, machine)).toBe("npu");
  expect(quantFit(40 * GiB, npuEngine, machine)).toBe("none");
  expect(fitLabel("gpu", null, machine)).toEqual(["Fits in GPU memory", "good"]);
  expect(fitLabel("memory", null, machine)).toEqual(["Too big for the GPU; runs partly on CPU", "warning"]);
  expect(fitLabel("memory", null, { gpu: null, ram: 32 * GiB })).toEqual(["Runs on the CPU", "warning"]);
  expect(fitLabel("none", "vllm", { gpu: null, ram: 32 * GiB })).toEqual(["Needs a supported GPU", "bad"]);
  expect(fitLabel("none", "vllm", machine)).toEqual(["Too big for the GPU", "bad"]);
  expect(fitLabel("npu", npuEngine, machine)).toEqual(["Runs on the NPU", "good"]);
});

test("a listed repository keeps its estimate and is marked as a listing until it is opened", () => {
  const result = parseSearch({ page: { limit: 12, next_cursor: "c1", pages_read: 3, partial: true }, data: [
    { repo: "a/listed", metadata: "listing", parameters: 8e9, estimate: { bytes: 4.9e9, label: "Q4_K_M", basis: "parameters" }, quants: [{ label: "Q4_K_M", file: "m-Q4_K_M.gguf", bytes: null, native_id: null }] },
    { repo: "a/known", metadata: "huggingface", estimate: { bytes: 1e9, label: "Q8_0", basis: "files" }, quants: [{ label: "Kokoro", kind: "bundle", file: "kokoro.gguf", bytes: 1e9, native_id: "kokoro-v1", default: { fits: true } }] },
    { repo: "a/none", estimate: { label: "Q4_K_M" } },
  ] });
  expect([result.next, result.partial]).toEqual(["c1", true]);
  expect(result.models.map((item) => [item.listing, item.estimate])).toEqual([
    [true, { bytes: 4.9e9, label: "Q4_K_M", basis: "parameters" }],
    [false, { bytes: 1e9, label: "Q8_0", basis: "files" }],
    [false, null],
  ]);
  expect(result.models[1]!.quants[0]!.nativeId, "a known bundle names the model it adds").toBe("kokoro-v1");
  expect(result.models.map((item) => item.quants.map((entry) => entry.isDefault)), "only the service marks a default").toEqual([[false], [true], []]);
});

test("a result row offers one quant: on disk, downloading, the default, then the best fit", () => {
  const machine = { gpu: 8 * GiB, ram: 32 * GiB };
  const offered = (quants: ReturnType<typeof quant>[]) => rowQuant(quants, machine)?.label;
  expect(offered([quant("Q2_K", 2), { ...quant("Q4_K_M", 4), isDefault: true }, quant("Q8_0", 6), quant("F16", 12)]), "the service's default for this host").toBe("Q4_K_M");
  expect(offered([quant("Q2_K", 2), quant("Q4_K_M", 4), quant("Q8_0", 6), quant("F16", 40)]), "no quant name is preferred: the largest that fits").toBe("Q8_0");
  expect(offered([quant("IQ3_M", 3), quant("IQ4_XS", 5), quant("BF16", 50)]), "the largest that fits").toBe("IQ4_XS");
  expect(offered([quant("Q8_0", 60), quant("F16", 50)]), "nothing fits: the smallest").toBe("F16");
  expect(offered([quant("Q4_K_M", 4), { ...quant("Q6_K", 6), jobs: [{ id: "j", state: "downloading", downloaded_bytes: 0, expected_bytes: 6 }] }])).toBe("Q6_K");
  expect(offered([quant("Q4_K_M", 4), { ...quant("Q8_0", 6), present: true }]), "what is on disk comes first").toBe("Q8_0");
  expect(offered([])).toBeUndefined();
});

test("every filter but the NPU and the order go to the service", () => {
  const none: Search = { query: "", task: null, engine: null, sort: null, size: null, fitBytes: null };
  expect(searchPath(none), "no text lists what is trending").toBe("juiced/library/search?limit=12&sort=trending");
  expect(searchPath({ ...none, query: " qwen3 coder " }), "text ranks by best match").toBe("juiced/library/search?limit=12&q=qwen3+coder&sort=match");
  expect(searchPath({ ...none, task: "embeddings", engine: "onnxruntime", size: "medium", fitBytes: 8.5 * 2 ** 30, sort: "likes" })).toBe("juiced/library/search?limit=12&task=embeddings&engine=onnxruntime&sort=likes&size=medium&fit_bytes=9126805504");
  expect(searchPath({ ...none, task: "chat" }, "abc=="), "the next page keeps the filter").toBe("juiced/library/search?limit=12&task=chat&sort=trending&cursor=abc%3D%3D");
  expect(searchPath({ ...none, sort: "match" }), "best match needs text").toContain("sort=trending");
  expect(searchPath({ ...none, task: "chat" })).not.toContain("source=");
});

test("the order is the chosen one, or best match with text and trending without", () => {
  expect(effectiveSort(null, "")).toBe("trending");
  expect(effectiveSort(null, "qwen")).toBe("match");
  expect(effectiveSort("match", "  ")).toBe("trending");
  expect(effectiveSort("downloads", "qwen")).toBe("downloads");
  expect(sorts.map(([id]) => id)).toEqual(["trending", "downloads", "likes", "updated", "created", "match"]);
});

test("a hardware filter becomes the memory budget the service filters by", () => {
  expect(fitBudget("gpu", { gpu: 8 * GiB, ram: 32 * GiB })).toBe(8 * GiB);
  expect(fitBudget("gpu", { gpu: null, ram: 32 * GiB })).toBeNull();
  expect(fitBudget("memory", { gpu: 8 * GiB, ram: 32 * GiB }), "memory includes what fits the GPU").toBe(32 * GiB);
  expect(fitBudget("memory", { gpu: 96 * GiB, ram: 32 * GiB })).toBe(96 * GiB);
  expect(fitBudget("memory", { gpu: null, ram: null }), "an unknown machine sends no budget").toBeNull();
  expect(fitBudget("npu", { gpu: 8 * GiB, ram: 32 * GiB }), "NPU models are listed locally").toBeNull();
  expect(fitBudget(null, { gpu: 8 * GiB, ram: 32 * GiB })).toBeNull();
});

test("pages of one search merge in order and list a repository once", () => {
  const page = (models: unknown[], next: string | null, generation = 1) => parseSearch({ artifact_generation: generation, data: models, page: { next_cursor: next } });
  const merged = mergePages([
    page([{ repo: "ggerganov/whisper.cpp" }, { repo: "a/one" }], "c1", 7),
    page([{ repo: "A/One" }, { repo: "ggerganov/whisper.cpp" }, { repo: "a/two" }], "c2", 9),
    parseSearch({ artifact_generation: 9, data: [{ repo: "a/three" }], page: { next_cursor: null, partial: true } }),
  ])!;
  expect(merged.models.map((item) => item.id)).toEqual(["ggerganov/whisper.cpp", "a/one", "a/two", "a/three"]);
  expect([merged.generation, merged.next, merged.partial], "the first page's state and the last page's cursor").toEqual([7, null, true]);
  expect(mergePages([])).toBeNull();
});

test("the engine filter lists every engine and each file names the engines that run it", () => {
  const listed = parseSearch({ data: [{ repo: "a/b", quants: [{ label: "Q4", file: "q.gguf", engines: ["llama.cpp", "mistralrs", 7] }] }] });
  expect(listed.models[0]!.quants[0]!.engines).toEqual(["llama.cpp", "mistralrs"]);
  expect(parseSearch({ data: [{ repo: "a/b", quants: [{ label: "Q4", file: "q.gguf" }] }] }).models[0]!.quants[0]!.engines).toEqual([]);
  expect(searchEngineOptions(null)[0]).toEqual(["llama.cpp", "llama.cpp (GGUF)"]);
  const engines = { descriptors: [
    { engine: "llama.cpp", display: "llama.cpp", formats: ["GGUF"] },
    { engine: "fastflowlm", display: "FastFlowLM", formats: ["FLM"] },
    { engine: "whisper.cpp", display: "whisper.cpp", formats: ["whisper GGML"] },
  ], installed: [{ engine: "llama.cpp" }] };
  expect(searchEngineOptions(engines)).toEqual([["llama.cpp", "llama.cpp (GGUF)"], ["whisper.cpp", "whisper.cpp (whisper GGML) · not installed"]]);
});

const tensorView = { bits_per_weight: 5.12, parameters: 24832, bytes: 15904, tensors: 4, output: "Q6_K", table_tensors: 1, table_bytes: 8704, unknown_types: [77],
  types: [{ type: "Q4_K", tensors: 2, bytes: 11392, percent: 71.6 }, { type: "Q6_K", tensors: 1, bytes: 4320, percent: 27.2 }, { type: "F32", tensors: 1, bytes: 192, percent: 1.2 }] };

test("bits per weight come from a read tensor table or an EXL3 branch, never from a GGUF label", () => {
  const result = parseSearch({ data: [{ repo: "lab/Inside-GGUF", quants: [
    { label: "Q4_K_M", file: "Inside-Q4_K_M.gguf", bytes: 24608, table_inside: true, resident_bytes: 15904, size_basis: "exact", tensors: tensorView, bits_per_weight: 5.12, bits_source: "tensors", pullable: true },
    { label: "Q8_0", file: "Inside-Q8_0.gguf", bytes: 40000, table_inside: true, resident_bytes: 30000, size_basis: "estimate", pullable: true },
    { label: "4.0bpw", kind: "checkpoint", format: "exl3", engine: "exllamav3", file: "config.json", bytes: 10, bits_per_weight: 4, bits_source: "exl3_branch", pullable: true, files: [] },
  ] }] });
  const [read, unread, exl3] = result.models[0]!.quants;
  expect(read).toMatchObject({ bitsPerWeight: 5.12, bitsSource: "tensors", sizeBasis: "exact", fitBytes: 15904, tensors: { output: "Q6_K", tableBytes: 8704, unknownTypes: [77] } });
  expect(weightsText(read!)).toBe("5.12 bpw, mostly Q4_K (72%), Q6_K output; uses ggml type 77, unknown to Juiced");
  expect(unread).toMatchObject({ bitsPerWeight: null, tensors: null, sizeBasis: "estimate" });
  expect(weightsText(unread!), "Q8_0 says nothing about the build's bits").toBeNull();
  expect(tensorsReadable(unread!)).toBe(true);
  expect(tensorsReadable(read!)).toBe(false);
  expect(tensorsReadable(exl3!)).toBe(false);
  expect(weightsText(exl3!), "EXL3 bitrates read like measured ones").toBe("4.00 bpw");
});

test("a tensor read makes the size exact and the embedded table known", () => {
  const unread = parseSearch({ data: [{ repo: "lab/Inside-GGUF", quants: [{ label: "Q8_0", file: "Inside-Q8_0.gguf", bytes: 40000, table_inside: true, resident_bytes: 30000, size_basis: "estimate" }] }] }).models[0]!.quants[0]!;
  const read = withTensors(unread, parseTensorRead({ resident_bytes: 31296, size_basis: "exact", tensors: { ...tensorView, unknown_types: [] } }));
  expect(read).toMatchObject({ fitBytes: 31296, sizeBasis: "exact", tableInside: true, bitsPerWeight: 5.12, bitsSource: "tensors" });
  const plain = withTensors(unread, parseTensorRead({ resident_bytes: 40000, tensors: { ...tensorView, table_bytes: 0, table_tensors: 0 } }));
  expect(plain.tableInside, "a read that finds no table clears the guess").toBe(false);
  expect(() => parseTensorRead({ resident_bytes: 1 })).toThrow();
  expect(parseTensors({ bits_per_weight: 0, types: "bad" })).toMatchObject({ bitsPerWeight: null, types: [] });
});

test("an engine search says how it was made, and a repository with bitrates on branches names them", () => {
  const result = parseSearch({ engine_note: "Juiced lists repositories tagged whisper.cpp.", page: { next_cursor: "3.c1" }, data: [
    { repo: "a/bits-exl3", metadata: "listing", branches: ["3.0bpw", "4.0bpw", 7], quants: [] },
    { repo: "a/plain", quants: [] },
  ] });
  expect([result.engineNote, result.next]).toEqual(["Juiced lists repositories tagged whisper.cpp.", "3.c1"]);
  expect(result.models.map((item) => item.branches)).toEqual([["3.0bpw", "4.0bpw"], null]);
  expect(parseSearch({ data: [] }).engineNote).toBeNull();
  expect(mergePages([result, { ...result, engineNote: null, models: [] }])!.engineNote, "the first page's note stays").toBe(result.engineNote);
});

test("a variant lists its drafters with their kind and the default, and a repository its adapters with their targets", () => {
  const result = parseSearch({ data: [{ repo: "lab/Draft-GGUF", adapters: [
    { file: "Draft-LoRA.gguf", bytes: 900, architecture: "qwen3", adapter_type: "lora", alpha: "16", base_model: "lab/Draft", targets: ["draft-q4", 7] },
    { bytes: 3 },
  ], quants: [
    { label: "Q4_K_M", file: "Draft-Q4_K_M.gguf", bytes: 10, default_drafter: "dflash-Draft-Q8_0.gguf", drafters: [
      { file: "dflash-Draft-Q8_0.gguf", bytes: 7, label: "Q8_0", kind: "dflash", spec_type: "draft-dflash" },
      { file: "MTP/mtp-Draft-Q8_0.gguf", bytes: 2, label: "Q8_0", kind: "mtp" },
      { file: "odd.gguf", bytes: 1, kind: "medusa" },
    ] },
  ] }] });
  const model = result.models[0]!, quant = model.quants[0]!;
  expect(quant.drafters).toEqual([
    { file: "dflash-Draft-Q8_0.gguf", bytes: 7, label: "Q8_0", kind: "dflash", specType: "draft-dflash" },
    { file: "MTP/mtp-Draft-Q8_0.gguf", bytes: 2, label: "Q8_0", kind: "mtp", specType: "draft-mtp" },
  ]);
  expect(quant.defaultDrafter).toBe("dflash-Draft-Q8_0.gguf");
  expect(model.adapters).toEqual([{ file: "Draft-LoRA.gguf", bytes: 900, architecture: "qwen3", adapterType: "lora", baseModel: "lab/Draft", targets: ["draft-q4"] }]);
  expect(parseSearch({ data: [{ repo: "lab/Plain", quants: [{ file: "p.gguf" }] }] }).models[0]).toMatchObject({ adapters: [], quants: [{ drafters: [], defaultDrafter: null }] });
});
