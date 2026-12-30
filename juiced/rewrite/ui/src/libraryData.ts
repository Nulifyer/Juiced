import { wordsMatch } from "./search";
export type QuantJob = { id: string; state: string; downloaded_bytes: number; expected_bytes: number | null };
export type QuantFile = { file: string; bytes: number | null; member: string | null };
/** A file a pull adds beside the model: a vision projector or an n-gram table. */
export type Companion = { file: string; bytes: number | null; label: string | null };
/** A series part filled by one of `candidates`; `file` is the one a pull takes unless another is chosen. */
/** A separate draft model for speculative decoding; `specType` is the llama.cpp `--spec-type` it drafts with. */
export type Drafter = Companion & { kind: "mtp" | "dflash" | "eagle3"; specType: string };
/** A LoRA adapter in the repository; `targets` are installed models of its architecture. */
export type Adapter = { file: string; bytes: number | null; architecture: string | null; adapterType: string | null; baseModel: string | null; targets: string[] };
export type TableSlot = { part: number; parts: number; file: string | null; candidates: Companion[] };
/**
 * `isDefault`: the service's host-rule pick, set only once sizes are known. `modelBytes` leaves out
 * an n-gram table, which runs from disk, so fit uses it; `bytes` is the whole download.
 * `tableInside`: the build likely holds its n-gram table in its own files, so `modelBytes`
 * counts it. `fitBytes` is what fit uses: `modelBytes`, less the service's estimate of a table
 * inside, so that fit is an estimate.
 */
export type Quant = { label: string; kind: "quant" | "bundle" | "checkpoint"; engine: string | null; engines: string[]; revision: string | null; nativeId: string | null; file: string; parts: number; bytes: number | null; modelBytes: number | null; fitBytes: number | null; isDefault: boolean; pullable: boolean; unsupported: string | null; mtp: boolean; table: TableSlot | null; tableInside: boolean; projectors: Companion[]; drafters: Drafter[]; defaultDrafter: string | null; tensors: TensorView | null; bitsPerWeight: number | null; bitsSource: "tensors" | "exl3_branch" | null; sizeBasis: "exact" | "estimate" | null; present: boolean; presentFiles: number; set: string | null; localPath: string | null; readOnly: boolean; sha256: string | null; files: QuantFile[]; jobs: QuantJob[]; users: string[] | null; traits: string[] };
/** A size from the parameter count and the smallest quant's bits per weight (`parameters`), or from the files (`files`). */
/** A GGUF build's tensor table: the bits per weight of its model tensors and their types by bytes. */
export type TensorType = { type: string; tensors: number; bytes: number; percent: number };
export type TensorView = { bitsPerWeight: number | null; parameters: number; bytes: number; types: TensorType[]; output: string | null; tableTensors: number; tableBytes: number; unknownTypes: number[] };
export type TensorRead = { residentBytes: number | null; tensors: TensorView };
export type Estimate = { bytes: number; label: string | null; basis: "files" | "parameters" };
/**
 * `listing` is a row from a hub page: file names without sizes until the repository is opened.
 * `metadataNote` says why some files are known by name only; `retryAfter` is in seconds.
 * `branches` names the branches a listed repository publishes its bitrates on; their files are
 * read when it is opened.
 */
export type LibraryModel = { id: string; repo: string; name: string; publisher: string | null; task: string | null; source: "huggingface" | "local" | "flm"; listing: boolean; downloads: number | null; likes: number | null; license: string | null; gated: boolean; architecture: string | null; estimate: Estimate | null; metadataNote: string | null; retryAfter: number | null; adapters: Adapter[]; quants: Quant[]; branches: string[] | null };
/**
 * `partial`: the service stopped at its page cap with fewer matches than asked for.
 * `engineNote`: how the hub was searched for an engine, or for a task, whose files no hub filter selects.
 */
export type SearchResult = { generation: number; offline: boolean; hub: string; authenticated: boolean; models: LibraryModel[]; next: string | null; partial: boolean; engineNote: string | null };
export type PullFile = { file: string; bytes: number | null; sha256: string | null; state: string; downloaded_bytes: number; job: string | null; error: string | null };
export type Pull = { id: string; state: string; error: string | null; repo: string; label: string | null; files: PullFile[]; set: string | null };

const text = (value: unknown) => typeof value === "string" ? value : null;
const number = (value: unknown) => typeof value === "number" && Number.isFinite(value) ? value : null;
function record(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("The service returned an invalid library response.");
  return value as Record<string, unknown>;
}
const list = (value: unknown, limit: number) => Array.isArray(value) ? value.slice(0, limit).map(record) : [];
const companion = (file: Record<string, unknown>): Companion => ({ file: text(file.file) ?? "", bytes: number(file.bytes), label: text(file.label) });
export function parseTensors(value: unknown): TensorView | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  const item = value as Record<string, unknown>;
  const bits = number(item.bits_per_weight);
  return {
    bitsPerWeight: bits !== null && bits > 0 ? bits : null, parameters: number(item.parameters) ?? 0, bytes: number(item.bytes) ?? 0,
    types: list(item.types, 64).map((kind) => ({ type: text(kind.type) ?? "?", tensors: number(kind.tensors) ?? 0, bytes: number(kind.bytes) ?? 0, percent: number(kind.percent) ?? 0 })),
    output: text(item.output), tableTensors: number(item.table_tensors) ?? 0, tableBytes: number(item.table_bytes) ?? 0,
    unknownTypes: Array.isArray(item.unknown_types) ? item.unknown_types.filter((id): id is number => Number.isSafeInteger(id)).slice(0, 16) : [],
  };
}

export function parseTensorRead(value: unknown): TensorRead {
  const item = record(value), tensors = parseTensors(item.tensors);
  if (!tensors) throw new Error("The service returned an invalid tensor table.");
  return { residentBytes: number(item.resident_bytes), tensors };
}

/** A GGUF build whose tensor table Discover can read: bits per weight are unknown until then. */
export function tensorsReadable(quant: Pick<Quant, "kind" | "unsupported" | "file" | "tensors">): boolean {
  return quant.kind === "quant" && !quant.unsupported && !quant.tensors && /\.gguf$/i.test(quant.file);
}

/** The quant once its tensor table is read: exact bits per weight and an exact embedded-table size. */
export function withTensors(quant: Quant, read: TensorRead): Quant {
  const { tensors } = read;
  return { ...quant, tensors, bitsPerWeight: tensors.bitsPerWeight, bitsSource: tensors.bitsPerWeight === null ? null : "tensors", fitBytes: read.residentBytes ?? quant.fitBytes, sizeBasis: "exact", tableInside: tensors.tableBytes > 0 };
}

export const bitsText = (bits: number) => `${bits.toFixed(2)} bpw`;

/** "4.83 bpw, mostly Q4_K (71%), Q6_K output". Null while the bits per weight are unknown. */
export function weightsText(quant: Pick<Quant, "tensors" | "bitsPerWeight">): string | null {
  const tensors = quant.tensors, bits = tensors?.bitsPerWeight ?? quant.bitsPerWeight;
  const main = tensors?.types[0];
  const parts = [
    bits !== null ? bitsText(bits) : tensors ? "bpw unknown" : null,
    main && tensors.bytes > 0 ? `mostly ${main.type} (${Math.round(main.bytes * 100 / tensors.bytes)}%)` : null,
    tensors?.output ? `${tensors.output} output` : null,
  ].filter(Boolean);
  const unknown = (tensors?.unknownTypes ?? []).map((id) => `uses ggml type ${id}, unknown to Juiced`);
  return parts.length ? [parts.join(", "), ...unknown].join("; ") : null;
}

const draftKinds = ["mtp", "dflash", "eagle3"] as const;
const drafter = (file: Record<string, unknown>): Drafter | null => {
  const kind = draftKinds.find((name) => name === file.kind);
  return kind && text(file.file) ? { ...companion(file), kind, specType: text(file.spec_type) ?? `draft-${kind}` } : null;
};
const strings = (value: unknown, limit: number) => Array.isArray(value) ? value.filter((item): item is string => typeof item === "string").slice(0, limit) : [];
function tableSlot(value: unknown): TableSlot | null {
  if (!value || typeof value !== "object") return null;
  const slot = record(value), candidates = list(slot.candidates, 16).map(companion).filter((file) => file.file);
  return candidates.length ? { part: number(slot.part) ?? 2, parts: number(slot.parts) ?? 2, file: text(slot.file), candidates } : null;
}

export function parseSearch(value: unknown): SearchResult {
  const item = record(value), sources = record(item.sources ?? {}), hub = record(sources.huggingface ?? {}), page = record(item.page ?? {});
  return {
    generation: number(item.artifact_generation) ?? 0, offline: item.offline === true, hub: text(hub.status) ?? "unavailable", authenticated: hub.authenticated === true, next: text(page.next_cursor), partial: page.partial === true, engineNote: text(item.engine_note),
    models: list(item.data, 64).map((model) => {
      const estimate = model.estimate && typeof model.estimate === "object" ? record(model.estimate) : null;
      return {
      id: text(model.id) ?? text(model.repo) ?? "", repo: text(model.repo) ?? "", name: text(model.name) ?? text(model.repo) ?? "", publisher: text(model.publisher), task: text(model.task),
      source: model.source === "local" ? "local" as const : "huggingface" as const, listing: model.metadata === "listing",
      downloads: number(model.downloads), likes: number(model.likes), license: text(model.license), gated: model.gated === true, architecture: text(model.architecture),
      estimate: estimate && number(estimate.bytes) !== null ? { bytes: number(estimate.bytes)!, label: text(estimate.label), basis: estimate.basis === "files" ? "files" as const : "parameters" as const } : null,
      metadataNote: text(model.metadata_note), retryAfter: number(model.retry_after),
      branches: Array.isArray(model.branches) ? model.branches.filter((name: unknown): name is string => typeof name === "string").slice(0, 64) : null,
      adapters: list(model.adapters, 16).filter((adapter) => text(adapter.file)).map((adapter) => ({ file: text(adapter.file)!, bytes: number(adapter.bytes), architecture: text(adapter.architecture), adapterType: text(adapter.adapter_type), baseModel: text(adapter.base_model), targets: strings(adapter.targets, 64) })),
      quants: list(model.quants, 64).map((quant) => {
        const local = record(quant.local ?? {});
        return {
          label: text(quant.label) ?? "Unknown", kind: quant.kind === "checkpoint" || quant.kind === "bundle" ? quant.kind : "quant", engine: text(quant.engine), engines: Array.isArray(quant.engines) ? quant.engines.filter((name: unknown): name is string => typeof name === "string").slice(0, 16) : [], revision: text(quant.revision), nativeId: text(quant.native_id), file: text(quant.file) ?? "", parts: number(quant.parts) ?? 1, bytes: number(quant.bytes), modelBytes: number(quant.model_bytes) ?? number(quant.bytes), fitBytes: number(quant.resident_bytes) ?? number(quant.model_bytes) ?? number(quant.bytes), isDefault: !!quant.default && typeof quant.default === "object", pullable: quant.pullable === true,
          unsupported: text(quant.unsupported), mtp: quant.mtp === true, table: tableSlot(quant.table), tableInside: quant.table_inside === true, projectors: list(quant.projectors, 16).map(companion).filter((file) => file.file),
          drafters: list(quant.drafters, 16).map(drafter).filter((file): file is Drafter => file !== null), defaultDrafter: text(quant.default_drafter),
          tensors: parseTensors(quant.tensors), bitsPerWeight: number(quant.bits_per_weight), bitsSource: quant.bits_source === "tensors" || quant.bits_source === "exl3_branch" ? quant.bits_source : null, sizeBasis: quant.size_basis === "exact" || quant.size_basis === "estimate" ? quant.size_basis : null,
          present: local.present === true, presentFiles: number(local.present_files) ?? 0, set: text(local.set), localPath: text(local.path), readOnly: local.read_only === true, sha256: text(quant.sha256),
          files: list(quant.files, 64).map((file) => ({ file: text(file.file) ?? "", bytes: number(file.bytes), member: text(file.member) })),
          jobs: list(quant.jobs, 16).map((job) => ({ id: text(job.id) ?? "", state: text(job.state) ?? "", downloaded_bytes: number(job.downloaded_bytes) ?? 0, expected_bytes: number(job.expected_bytes) })),
          users: null, traits: [],
        };
      }),
      };
    }),
  };
}

export function parsePull(value: unknown): Pull {
  const item = record(value);
  return {
    id: text(item.pull) ?? "", state: text(item.state) ?? "unknown", error: text(item.error), repo: text(item.repo) ?? "", label: text(item.label), set: text(item.set),
    files: list(item.files, 64).map((file) => ({ file: text(file.file) ?? "", bytes: number(file.bytes), sha256: text(file.sha256), state: text(file.state) ?? "", downloaded_bytes: number(file.downloaded_bytes) ?? 0, job: text(file.job), error: text(file.error) })),
  };
}

export function progress(quant: Quant): number | null {
  const active = quant.jobs.filter((job) => !["complete", "cancelled", "failed", "quarantined"].includes(job.state));
  if (active.length === 0) return null;
  const done = quant.jobs.reduce((total, job) => total + job.downloaded_bytes, 0);
  return quant.bytes ? Math.min(100, done / quant.bytes * 100) : 0;
}

/**
 * The few quants a model's quant list shows before the rest: what is on disk, downloading, a
 * checkpoint or the service's default; else those nearest in size to this machine's best fit.
 */
export function featured(quants: Quant[], machine: Machine | null = null, count = 4): Quant[] {
  const bySize = (left: Quant, right: Quant) => (left.bytes ?? Infinity) - (right.bytes ?? Infinity);
  const picked = quants.filter((quant) => quant.present || quant.jobs.length > 0 || quant.kind === "checkpoint" || quant.isDefault);
  if (picked.length) return picked.slice(0, 6).sort(bySize);
  const sized = quants.filter((quant) => quant.bytes !== null).sort(bySize);
  const anchor = (machine ? sized.filter((quant) => fits(quant, machine)).at(-1) : undefined) ?? sized[Math.floor((sized.length - 1) / 2)];
  if (!anchor) return quants.slice(0, count);
  const distance = (quant: Quant) => Math.abs(quant.bytes! - anchor.bytes!);
  return sized.map((quant, index) => [quant, index] as const).sort(([left, a], [right, b]) => distance(left) - distance(right) || a - b).slice(0, count).map(([quant]) => quant).sort(bySize);
}

/** Repositories publish several files under one quant label, so the file identifies a quant. */
export const quantKey = (quant: Quant) => `${quant.kind}:${quant.engine ?? ""}:${quant.revision ? `${quant.label}@` : ""}${quant.file || quant.label}`;

/** Names for quants whose label another quant shares: the part of the file name that tells them apart. */
export function quantNames(quants: Quant[]): Map<Quant, string> {
  const groups = new Map<string, Quant[]>();
  for (const quant of quants) if (quant.file) groups.set(quant.label, [...(groups.get(quant.label) ?? []), quant]);
  const names = new Map<Quant, string>();
  for (const group of groups.values()) {
    if (group.length < 2) continue;
    const full = group.map((quant) => (quant.file.split("/").pop() ?? quant.file).replace(/\.(gguf|bin|safetensors|onnx|ort)$/i, ""));
    let shared = 0;
    while (shared < full[0]!.length && full.every((name) => name[shared] === full[0]![shared])) shared++;
    // Only a long shared start is cut, at a separator, keeping enough of each name to read as a quant.
    let cut = 0;
    for (let index = 0; shared >= 16 && index < shared; index++) if ("-_.".includes(full[0]![index]!) && full.every((name) => name.length - index - 1 >= 8)) cut = index + 1;
    group.forEach((quant, index) => names.set(quant, full[index]!.slice(cut)));
  }
  return names;
}

export const tasks = [["chat", "Chat"], ["embeddings", "Embeddings"], ["rerank", "Rerank"], ["transcription", "Speech to text"], ["tts", "Text to speech"], ["image", "Images"], ["video", "Video"], ["audio-generation", "Audio"], ["3d", "3D"], ["classify", "Classify"]] as const;
/** Engines Discover can narrow to; the checkpoint engines list original model folders. */
export const searchEngines = [["llama.cpp", "llama.cpp (GGUF)"], ["vllm", "vLLM"], ["exllamav3", "ExLlamaV3 (EXL3)"], ["onnxruntime", "ONNX Runtime"], ["thenoise", "TheNoise"]] as const;

/** Discover's Engine filter: every engine Juiced knows, with its formats, marking the ones not installed here. FastFlowLM has its own NPU entry. */
export function searchEngineOptions(engines: { descriptors: { engine: string; display: string; formats: string[] }[]; installed: { engine: string | null }[] } | null | undefined): [string, string][] {
  if (!engines?.descriptors.length) return searchEngines.map(([id, label]) => [id, label]);
  const installed = new Set(engines.installed.map((row) => row.engine));
  return engines.descriptors.filter((row) => row.engine !== "fastflowlm").map((row) => [row.engine, `${row.display} (${row.formats.join(", ")})${installed.has(row.engine) ? "" : " · not installed"}`]);
}
export const engineNames: Record<string, string> = { flm: "FastFlowLM", "llama.cpp": "llama.cpp", vllm: "vLLM", onnxruntime: "ONNX Runtime", thenoise: "TheNoise", mistralrs: "mistral.rs", exllamav3: "ExLlamaV3", sglang: "SGLang", ktransformers: "KTransformers", strata: "Strata", "ik_llama.cpp": "ik_llama.cpp", "sd.cpp": "sd.cpp", "whisper.cpp": "whisper.cpp", kokoros: "Kokoro", moonshine: "Moonshine", "parakeet.cpp": "Parakeet", "futo-transcribe.cpp": "FUTO transcribe", "acestep.cpp": "ACE-Step", "thinksound.cpp": "ThinkSound", "trellis.cpp": "TRELLIS", openmoss: "OpenMOSS" };

/** FastFlowLM's engine id in Discover; its models run on the NPU. */
export const npuEngine = "flm";

export type FlmPolicy = "disabled" | "on-demand" | "hot";
export type FlmCheckpoint = { checkpoint: string; installed: boolean; footprint_gb: number | null; kind: string; labels: string[]; registered: string[] };
export type FlmThen = { policy: FlmPolicy; state: "pending" | "done" | "failed"; model: string | null; message: string | null };
export type FlmJob = { checkpoint: string; state: string; percent: number | null; error: string | null; then: FlmThen | null };
export type Flm = { available: boolean; problems: string[]; models: FlmCheckpoint[]; jobs: FlmJob[]; listError: string | null };

const flmPolicies: FlmPolicy[] = ["disabled", "on-demand", "hot"];
export function parseFlm(value: unknown): Flm {
  const body = value && typeof value === "object" ? value as Record<string, any> : {};
  const items = (entries: unknown) => Array.isArray(entries) ? entries.slice(0, 512).filter((item) => item && typeof item === "object") : [];
  const strings = (entries: unknown, limit: number) => Array.isArray(entries) ? entries.filter((item): item is string => typeof item === "string").slice(0, limit) : [];
  const then = (item: any): FlmThen | null => item && typeof item === "object" ? { policy: flmPolicies.includes(item.policy) ? item.policy : "on-demand", state: item.state === "done" || item.state === "failed" ? item.state : "pending", model: text(item.model), message: text(item.message) } : null;
  return {
    available: body.available === true,
    problems: strings(body.validation?.problems, 16),
    models: items(body.models).map((item: any) => ({ checkpoint: String(item.checkpoint ?? ""), installed: item.installed === true, footprint_gb: number(item.footprint_gb), kind: String(item.kind ?? "chat"), labels: strings(item.labels, 16), registered: strings(item.registered, 16) })).filter((item) => item.checkpoint),
    jobs: items(body.jobs).map((item: any) => ({ checkpoint: String(item.checkpoint ?? ""), state: String(item.state ?? ""), percent: number(item.percent), error: text(item.error), then: then(item.then) })),
    listError: text(body.list_error),
  };
}

/** The newest FastFlowLM download of a checkpoint. */
export const flmJob = (flm: Flm, checkpoint: string) => [...flm.jobs].reverse().find((job) => job.checkpoint === checkpoint);

/**
 * FastFlowLM's chat checkpoints as search results: one model per family, one quant per size tag.
 * Only chat checkpoints can be added, so the others are left out.
 */
export function flmResults(flm: Flm | null, query: string, task: string | null, size: SizeBucket | null = null): LibraryModel[] {
  if (!flm?.available || (task !== null && task !== "chat")) return [];
  const families = new Map<string, Quant[]>();
  for (const item of flm.models) {
    if (item.kind !== "chat") continue;
    const cut = item.checkpoint.indexOf(":"), family = cut > 0 ? item.checkpoint.slice(0, cut) : item.checkpoint;
    if (!wordsMatch(`${item.checkpoint} ${item.labels.join(" ")} fastflowlm flm npu`, query)) continue;
    if (size && !inSize(parameterCount(cut > 0 ? item.checkpoint.slice(cut + 1) : item.checkpoint), size)) continue;
    // FastFlowLM reports the footprint in GiB, the unit the service reserves for it.
    const bytes = item.footprint_gb === null ? null : Math.round(item.footprint_gb * 1024 ** 3);
    const job = flmJob(flm, item.checkpoint);
    const jobs = job?.state === "pulling" ? [{ id: item.checkpoint, state: "downloading", downloaded_bytes: (bytes ?? 0) * (job.percent ?? 0) / 100, expected_bytes: bytes }] : [];
    families.set(family, [...(families.get(family) ?? []), {
      label: cut > 0 ? item.checkpoint.slice(cut + 1) : item.checkpoint, kind: "quant", engine: npuEngine, engines: [npuEngine], revision: null, nativeId: null, file: item.checkpoint, parts: 1, bytes, modelBytes: bytes, fitBytes: bytes, isDefault: false, pullable: true, unsupported: null, mtp: false, table: null, tableInside: false, projectors: [], drafters: [], defaultDrafter: null, tensors: null, bitsPerWeight: null, bitsSource: null, sizeBasis: null,
      present: item.installed, presentFiles: item.installed ? 1 : 0, set: null, localPath: null, readOnly: false, sha256: null, files: [], jobs, users: item.registered, traits: item.labels,
    }]);
  }
  return [...families].map(([family, quants]) => ({ id: `flm:${family}`, repo: `flm:${family}`, name: family, publisher: "FastFlowLM", task: "chat", source: "flm" as const, listing: false, downloads: null, likes: null, license: null, gated: false, architecture: null, estimate: null, metadataNote: null, retryAfter: null, adapters: [], quants, branches: null }));
}

export type Machine = { gpu: number | null; ram: number | null };
export type Fit = "gpu" | "memory" | "npu" | "none" | "unknown";
export type FitTone = "good" | "warning" | "bad" | "quiet";
const gpuOnly = new Set(["vllm", "sglang", "strata", "exllamav3", "thenoise"]);
/** Weights need room above their file size for context and compute buffers. */
const headroom = 1.15;

/** Why the service can't run a variant, in the console's words. */
export function unsupportedText(reason: string): string {
  if (reason === "no_engine") return "No Juiced engine runs this model's files.";
  if (reason === "needs_joining") return "Published as raw byte pieces that must be joined into one file first. Juiced can't join them.";
  return "Juiced can't run this file.";
}

/** Why some files in an opened repository are known by name only. */
export function metadataNoteText(note: string | null, retryAfter: number | null): string | null {
  if (note === "headers_rate_limited") return `Hugging Face is limiting requests, so some files are sorted by name only.${retryAfter ? ` Retry in ${retryAfter} seconds for exact details.` : ""}`;
  if (note === "headers_unread") return "Some file headers couldn't be read, so those files are sorted by name only.";
  if (note === "headers_capped") return "This repository has many files. Only some headers were read; the rest are sorted by name.";
  return null;
}

/** Where a quant of this size would run on this machine. */
export function quantFit(bytes: number | null, engine: string | null | undefined, machine: Machine): Fit {
  if (engine === npuEngine) return bytes === null || machine.ram === null || bytes <= machine.ram ? "npu" : "none";
  if (bytes === null) return "unknown";
  const needed = bytes * headroom;
  if (machine.gpu !== null && needed <= machine.gpu) return "gpu";
  if (engine && gpuOnly.has(engine)) return "none";
  return machine.ram !== null && needed <= machine.ram ? "memory" : "none";
}

export function fitLabel(fit: Fit, engine: string | null | undefined, machine: Machine): [string, FitTone] {
  if (fit === "unknown") return ["Size unknown", "quiet"];
  if (fit === "npu") return ["Runs on the NPU", "good"];
  if (fit === "gpu") return ["Fits in GPU memory", "good"];
  if (fit === "memory") return [machine.gpu ? "Too big for the GPU; runs partly on CPU" : "Runs on the CPU", "warning"];
  if (engine && gpuOnly.has(engine)) return [machine.gpu ? "Too big for the GPU" : "Needs a supported GPU", "bad"];
  return ["Likely too big for this machine", "bad"];
}

/** Parameter-count classes; the hub applies them, so every page is already narrowed. */
export const sizeBuckets = [["small", "Under 4B parameters"], ["medium", "4B to 14B"], ["large", "14B to 40B"], ["huge", "Over 40B"]] as const;
export type SizeBucket = typeof sizeBuckets[number][0];
const sizeBounds: Record<SizeBucket, [number, number]> = { small: [0, 4e9], medium: [4e9, 14e9], large: [14e9, 40e9], huge: [40e9, Infinity] };
/** A size tag such as `8b` or `300m` as a parameter count. */
export function parameterCount(tag: string): number | null {
  const match = /^(\d+(?:\.\d+)?)([bm])$/i.exec(tag.trim());
  return match ? Number(match[1]) * (match[2]!.toLowerCase() === "b" ? 1e9 : 1e6) : null;
}
export const inSize = (parameters: number | null, size: SizeBucket) => parameters !== null && parameters >= sizeBounds[size][0] && parameters < sizeBounds[size][1];
export type FitFilter = "gpu" | "memory" | "npu";
/** Hub orders. Best match needs search text: it re-ranks each page by how well names match. */
export const sorts = [["trending", "Trending"], ["downloads", "Most downloads"], ["likes", "Most liked"], ["updated", "Recently updated"], ["created", "Newest"], ["match", "Best match"]] as const;
export type Sort = typeof sorts[number][0];
/** The order a search uses: the chosen one, or best match with text and trending without. */
export const effectiveSort = (sort: Sort | null, query: string): Sort => sort === "match" && !query.trim() ? "trending" : sort ?? (query.trim() ? "match" : "trending");

/** The memory a hardware filter allows; the service keeps repositories whose smallest variant fits it. */
export function fitBudget(fit: FitFilter | null, machine: Machine): number | null {
  if (fit === "gpu") return machine.gpu;
  if (fit === "memory") return Math.max(machine.gpu ?? 0, machine.ram ?? 0) || null;
  return null;
}

function fits(quant: Quant, machine: Machine) { if (quant.unsupported) return false; const fit = quantFit(quant.fitBytes, quant.engine, machine); return fit === "gpu" || fit === "memory" || fit === "npu"; }

/**
 * The one quant a result row offers: what is on disk, then what is downloading, then the service's
 * default for this host, then the largest that fits this machine, then the smallest.
 */
export function rowQuant(quants: Quant[], machine: Machine): Quant | undefined {
  const bySize = [...quants].sort((left, right) => (left.modelBytes ?? Infinity) - (right.modelBytes ?? Infinity));
  const fitting = bySize.filter((quant) => fits(quant, machine));
  return quants.find((quant) => quant.present) ?? quants.find((quant) => progress(quant) !== null)
    ?? quants.find((quant) => quant.isDefault)
    ?? fitting.at(-1) ?? bySize[0];
}

export type Search = { query: string; task: string | null; engine: string | null; sort: Sort | null; size: SizeBucket | null; fitBytes: number | null };
export const searchPageSize = 12;
/** One page of a search; every filter but the NPU goes to the service, which fills the page. */
export function searchPath(search: Search, cursor?: string): string {
  const params = new URLSearchParams({ limit: String(searchPageSize) });
  if (search.query.trim()) params.set("q", search.query.trim());
  if (search.task) params.set("task", search.task);
  if (search.engine) params.set("engine", search.engine);
  params.set("sort", effectiveSort(search.sort, search.query));
  if (search.size) params.set("size", search.size);
  if (search.fitBytes) params.set("fit_bytes", String(Math.floor(search.fitBytes)));
  if (cursor) params.set("cursor", cursor);
  return `juiced/library/search?${params}`;
}
/** One repository with its exact files, sizes and digests. */
export const repoPath = (repo: string) => `juiced/library/search?${new URLSearchParams({ repo })}`;

/** Pages of one search as a single result: models in page order, a repository listed once. */
export function mergePages(pages: SearchResult[]): SearchResult | null {
  const first = pages[0];
  if (!first) return null;
  const repos = new Set<string>(), models: LibraryModel[] = [];
  for (const model of pages.flatMap((page) => page.models)) {
    const repo = model.repo.toLowerCase();
    if (repos.has(repo)) continue;
    repos.add(repo); models.push(model);
  }
  const last = pages.at(-1)!;
  return { ...first, models, next: last.next, partial: last.partial };
}
