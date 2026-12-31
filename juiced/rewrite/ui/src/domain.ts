import type { Evidence } from "./modelDefaults";
import type { Residency } from "./Residency";
import { parseRelease, type ReleaseNotice } from "./release";

export type Policy = "disabled" | "on-demand" | "hot";
export const policyNames: Record<Policy, string> = { disabled: "Disabled", "on-demand": "On demand", hot: "Hot" };
export type ThinkingChoice = { value: string; request: Record<string, unknown> };
export type Model = {
  id: string;
  artifact_set?: string;
  runtime_package?: string;
  policy: Policy;
  revision: number;
  state: "ready" | "loading" | "unloaded" | "missing-weights" | "failed" | "stopping" | "cleanup-pending";
  downloaded: boolean;
  loaded: boolean;
  pid: number | null;
  active_requests: number;
  max_inflight: number;
  resident_bytes: number | null;
  operations: string[];
  error: string | null;
  startup_waiting?: boolean;
  cleanup_retry_available?: boolean;
  uncertain_requests?: number;
  uncertain_state_operations?: number;
  request_limits?: { input_bytes: number; batch: number; output_tokens: number };
  residency?: Residency;
  /** The worker binds a vision projector, so chat messages may include images. */
  vision?: boolean;
  /** `choices` are the ways to ask the model to think, each with the request fields that do it. `effort_levels` is null until the engine has reported them. */
  thinking?: { choices?: ThinkingChoice[] | null; default_choice?: string | null; effort_levels?: string[] | null; supported?: boolean | null; request_control?: string | null; default?: string | null; default_level?: string | null; recipe?: { level: string; reason: string; evidence?: Evidence | null } | null } | null;
  engine?: string | null;
  context?: { per_request_tokens?: number | null } | null;
  /** Numbers in one vector of an embedding model. */
  embedding_dimensions?: number;
  /** What a speech model takes: its longest clip and the languages it knows. */
  speech?: { max_seconds: number; languages: string[] };
  /** The language a transcription runs with when the request names none. */
  default_language?: string;
  /** The voice speech runs with when the request names none. */
  default_voice?: string;
  /** Names clients may send as a voice, with what each stands for. */
  saved_voices?: Record<string, string>;
  /** While loading, when the service started the engine process. */
  loading_started_unix_ms?: number;
  /** How long the last successful load on this engine took. */
  last_load_ms?: number;
  /** What the running engine holds now; `total_bytes` is null when a part is unknown. */
  measured_memory?: MeasuredMemory;
  /** Present while a load the operator forced past a prediction runs. */
  forced_load?: ForcedLoad;
  /** This model's engine build refused its architecture before, with what to do about it. */
  engine_support?: EngineSupport;
};
export type MeasuredMemory = { total_bytes: number | null; process_bytes: number; gpu_bytes: number | null; gpu_shared_bytes: number; npu_bytes: number };
export type ForcedLoad = { reasons: string[]; reservation_bytes: number; free_bytes: number; forced_at_unix_ms: number };
export type EngineSupport = {
  engine: string; display: string; backend: string | null; package: string; version: string | null; architecture: string | null;
  kind: string; detail: string; log_line: string; model: string; failed_at_unix_ms: number; message: string;
  update: { tag: string } | null;
  alternatives: { engine: string; display: string; installed: boolean }[];
};
export type SessionCache = { path: string; key: string | null; slot: number; restore_ms?: number; saved_previous: boolean };
export type RequestRecord = {
  id: number; model: string; alias?: string; operation: string; outcome: string; status: number | null; elapsed_ms: number; queue_wait_ms?: number; completed_at_ms?: number;
  input_tokens?: number | null; output_tokens?: number | null; decode_tokens_per_second?: number | null; prompt_tokens_per_second?: number | null;
  prompt_processed_tokens?: number | null; cached_tokens?: number | null; session_cache?: SessionCache;
  /** Tokens one request could hold on the engine that served it. */
  context_tokens?: number | null;
  protocol?: string | null; key_name?: string | null; captured?: boolean;
  /** What Juiced added because the request left it out. */
  filled?: { thinking?: string; sampling?: Record<string, number> };
};
export type CacheControlMemory = { state: "accounted" | "unavailable" | "legacy"; reason: string | null; metadata_bytes: number; scratch_bytes: number; reserved_bytes: number; outstanding_bytes: number; active_operations: number; bounds?: { bootstrap_bytes: number; metadata_bytes: number; scratch_bytes: number; state_scratch_bytes: number; page_scratch_bytes: number; response_bytes: number } };
export type RuntimeControlMemory = { state: "accounted" | "legacy"; metadata_bytes: number; binding_bytes: number; binding_count: number; scratch_bytes: number; active_operations: number; reserved_bytes: number; outstanding_bytes: number; bounds: { metadata_bytes: number; bootstrap_bytes: number; import_bytes: number; response_work_bytes: number; response_bytes: number; binding_work_bytes: number } };
export type Resources = { resident_budget_bytes: number | null; reserved_bytes: number; measured_memory_bytes: number | null; reservation_source: string; active_requests: number; paused?: boolean; cache_control_memory?: CacheControlMemory; runtime_control_memory?: RuntimeControlMemory };
export type Snapshot = { models: Model[]; requests: RequestRecord[]; resources: Resources; version: string; release: ReleaseNotice | null };

export function bytes(value: number | null): string {
  if (value === null) return "Unavailable";
  if (value < 1000) return `${Math.round(value)} B`;
  // The next unit starts at 1000 so a list never shows four-digit "1007.8 MiB" beside "1.0 GiB".
  if (value < 1000 * 1024) return `${(value / 1024).toFixed(1)} KiB`;
  if (value < 1000 * 1024 ** 2) return `${(value / 1024 ** 2).toFixed(1)} MiB`;
  if (value < 1000 * 1024 ** 3) return `${(value / 1024 ** 3).toFixed(1)} GiB`;
  return `${(value / 1024 ** 4).toFixed(1)} TiB`;
}

/** Where a running model's memory sits, largest part first. */
export function memoryParts(memory: MeasuredMemory): string {
  const parts: [string, number | null][] = [["GPU", memory.gpu_bytes], ["shared with the GPU", memory.gpu_shared_bytes], ["engine process", memory.process_bytes], ["NPU", memory.npu_bytes]];
  const shown = parts.filter((part): part is [string, number] => (part[1] ?? 0) >= 1024 ** 2 * 100).sort((left, right) => right[1] - left[1]).map(([name, size]) => `${bytes(size)} ${name}`);
  return [...shown, ...(memory.gpu_bytes === null ? ["GPU memory unknown"] : [])].join(", ");
}

/** A running model that holds clearly more than Juiced set aside for it. */
export function overReserved(model: Model): boolean {
  const used = model.measured_memory?.total_bytes ?? 0;
  const reserved = model.resident_bytes ?? 0;
  return reserved > 0 && used > reserved * 1.1 && used - reserved > 512 * 1024 ** 2;
}

/** Two sizes in one unit read as one figure: "59.4 / 80.0 GiB". */
export function bytesPair(used: number, total: number, joiner = " / "): string {
  const left = bytes(used), right = bytes(total);
  const unit = left.slice(left.indexOf(" "));
  return right.endsWith(unit) ? `${left.slice(0, -unit.length)}${joiner}${right}` : `${left}${joiner}${right}`;
}

export type HotFit = { bytes: number; free: number; fit: "fits" | "evicts" | "over" };

/** Juiced makes room only by unloading idle On demand models; Hot and busy ones stay. */
export function hotFit(model: Model, models: Model[], resources: Resources | undefined): HotFit | null {
  const budget = resources?.resident_budget_bytes;
  if (!resources || !budget || !model.resident_bytes) return null;
  const free = Math.max(0, budget - resources.reserved_bytes);
  const adds = model.loaded ? 0 : model.resident_bytes;
  if (adds <= free) return { bytes: model.resident_bytes, free, fit: "fits" };
  const idle = models.filter((other) => other.id !== model.id && other.loaded && other.policy === "on-demand" && other.active_requests === 0).reduce((sum, other) => sum + (other.resident_bytes ?? 0), 0);
  return { bytes: model.resident_bytes, free, fit: adds <= free + idle ? "evicts" : "over" };
}

export function hotFitNote(model: Model, fit: HotFit): string {
  if ((model.policy === "hot" && model.loaded) || fit.fit === "fits") return `Memory ${bytes(fit.bytes)} · ${bytes(fit.free)} free`;
  if (fit.fit === "evicts") return `Memory ${bytes(fit.bytes)}. Only ${bytes(fit.free)} is free, so Hot unloads idle On demand models first.`;
  return `Memory ${bytes(fit.bytes)}. Only ${bytes(fit.free)} is free, so Hot won't load until a Hot or busy model unloads.`;
}

export function hotOption(model: Model, fit: HotFit | null): string {
  if (!fit || model.policy === "hot") return "Hot";
  return `Hot · ${bytes(fit.bytes)}, ${fit.fit === "fits" ? "fits" : fit.fit === "evicts" ? "unloads idle models" : "doesn't fit"}`;
}

export function operationEligible(model: Model, operation: string): boolean {
  return model.policy !== "disabled" && model.downloaded && model.state !== "stopping" && model.state !== "cleanup-pending" && model.operations.includes(operation);
}

export function eligible(model: Model): boolean {
  return operationEligible(model, "chat/completions");
}

export function loadReason(model: Model): string | undefined {
  if (model.state === "stopping") return "Wait for the owned worker to confirm exit. Its reservation is retained.";
  if (model.state === "cleanup-pending") return "The previous worker has not confirmed exit. Retry cleanup with Unload.";
  if (!model.downloaded) return "The model file is missing on the server.";
  if (model.policy === "disabled") return "Disabled. Choose On demand or Hot to load it.";
  if (model.loaded) return "This worker is already loaded.";
  if (model.startup_waiting) return "This worker is waiting to start.";
  if (model.state === "loading") return "This worker is starting.";
}

export function workerReady(model: Model): boolean {
  return model.loaded && model.state === "ready";
}

/** Stopping a transcription stops its engine; the next request starts it again, so nothing failed. */
export function transcriptionStopped(model: Model): boolean {
  return model.state === "failed" && model.error === "speech_transfer_uncertain";
}

export function workerTone(model: Model): "good" | "warning" | "bad" | "quiet" {
  if (model.state === "cleanup-pending" || model.state === "stopping") return "warning";
  return workerReady(model) ? "good" : model.error && !transcriptionStopped(model) ? "bad" : "quiet";
}

export function workerState(model: Model): string {
  return model.startup_waiting ? "Waiting to start" : model.state;
}

const stateNames: Record<Model["state"], string> = { ready: "Loaded", loading: "Loading", unloaded: "Not loaded", "missing-weights": "Weights missing", failed: "Failed", stopping: "Stopping", "cleanup-pending": "Cleanup pending" };

/** A model's state in the console's words: "Loaded", "Not loaded", "Weights missing". */
export function stateLabel(model: Model): string {
  if (transcriptionStopped(model)) return "Stopped";
  return model.startup_waiting ? "Waiting to start" : stateNames[model.state] ?? model.state;
}

export function unloadReason(model: Model): string | undefined {
  if (model.state === "stopping") return "An exit confirmation attempt is already in progress.";
  if (model.state === "cleanup-pending" && model.cleanup_retry_available === true) return undefined;
  if (!model.loaded) return "This worker is not loaded.";
  if (model.active_requests > 0) return "Wait for active requests to finish.";
  if (model.policy === "hot") return "Change to On demand before unloading.";
}

export const services = [["chat", "Chat"], ["transcription", "Speech to text"], ["speech", "Text to speech"], ["images", "Images"], ["videos", "Video"], ["embeddings", "Embeddings"], ["rerank", "Rerank"], ["classify", "Classify"], ["audio", "Audio"], ["3d", "3D"]] as const;
export type Service = typeof services[number][0];
const serviceOperations: Record<Service, string[]> = { chat: ["chat/completions", "completions", "responses"], transcription: ["audio/transcriptions"], speech: ["audio/speech"], images: ["images/generations", "images/edits"], videos: ["videos"], embeddings: ["embeddings"], rerank: ["rerank"], classify: ["classify"], audio: ["audio/generations"], "3d": ["3d/generations"] };

/** The tasks a model serves, named the way the console names them. */
export function taskNames(model: Model): string[] {
  return services.filter(([id]) => offers(model, id)).map(([, label]) => label);
}
export function offers(model: Model, service: Service): boolean {
  return model.operations.some((operation) => serviceOperations[service].includes(operation));
}

function parseCacheControl(value: unknown): CacheControlMemory | undefined {
  if (value === undefined) return undefined;
  const invalid = () => new Error("The service returned invalid cache memory reservations. Refresh or check the service version.");
  if (!value || typeof value !== "object") throw invalid();
  const v = value as Record<string, unknown>;
  const nonnegative = (n: unknown): n is number => typeof n === "number" && Number.isSafeInteger(n) && n >= 0;
  if (typeof v.state !== "string" || !["accounted", "unavailable", "legacy"].includes(v.state) || ![v.metadata_bytes, v.scratch_bytes, v.reserved_bytes, v.outstanding_bytes, v.active_operations].every(nonnegative)) throw invalid();
  const resident = v.metadata_bytes as number, scratch = v.scratch_bytes as number;
  if (resident + scratch !== v.reserved_bytes || v.outstanding_bytes !== v.reserved_bytes) throw invalid();
  if (v.state === "accounted") {
    const bounds = v.bounds as Record<string, unknown> | undefined;
    if (!bounds || ![bounds.bootstrap_bytes, bounds.metadata_bytes, bounds.scratch_bytes, bounds.state_scratch_bytes, bounds.page_scratch_bytes, bounds.response_bytes].every((n) => nonnegative(n) && n > 0) || (bounds.page_scratch_bytes as number) > (bounds.state_scratch_bytes as number) || (bounds.state_scratch_bytes as number) > (bounds.scratch_bytes as number) || bounds.metadata_bytes !== resident || (bounds.bootstrap_bytes as number) < resident || scratch < (v.active_operations as number) * (bounds.page_scratch_bytes as number) || scratch > (v.active_operations as number) * (bounds.scratch_bytes as number)) throw invalid();
  } else if (resident !== 0 || scratch !== 0 || v.active_operations !== 0) throw invalid();
  if (v.state === "unavailable" && (typeof v.reason !== "string" || !/^[a-z_]{1,128}$/.test(v.reason))) throw invalid();
  return { ...v, reason: typeof v.reason === "string" ? v.reason : null } as CacheControlMemory;
}

function parseRuntimeControl(value: unknown): RuntimeControlMemory | undefined {
  if (value === undefined) return undefined;
  const invalid = () => new Error("The service returned invalid runtime memory reservations. Refresh or check the service version.");
  if (!value || typeof value !== "object" || Array.isArray(value)) throw invalid();
  const v = value as Record<string, unknown>;
  const nonnegative = (n: unknown): n is number => typeof n === "number" && Number.isSafeInteger(n) && n >= 0;
  if (!["accounted", "legacy"].includes(v.state as string) || ![v.metadata_bytes, v.binding_bytes, v.binding_count, v.scratch_bytes, v.active_operations, v.reserved_bytes, v.outstanding_bytes].every(nonnegative)) throw invalid();
  const bytes = (v.metadata_bytes as number) + (v.binding_bytes as number) + (v.scratch_bytes as number);
  const bounds = v.bounds as Record<string, unknown> | undefined;
  if (!bounds || ![bounds.metadata_bytes, bounds.bootstrap_bytes, bounds.import_bytes, bounds.response_work_bytes, bounds.response_bytes, bounds.binding_work_bytes].every(n => nonnegative(n) && n > 0) || (bounds.bootstrap_bytes as number) < (bounds.metadata_bytes as number) || (bounds.response_work_bytes as number) < (bounds.response_bytes as number) || (bounds.import_bytes as number) < (bounds.response_work_bytes as number) || bytes !== v.reserved_bytes || v.outstanding_bytes !== v.reserved_bytes || (v.active_operations === 0 && v.scratch_bytes !== 0) || (v.binding_count === 0 && v.binding_bytes !== 0)) throw invalid();
  if (v.state === "legacy" && bytes !== 0) throw invalid();
  if (v.state === "accounted" && ((v.metadata_bytes !== 0 && v.metadata_bytes !== bounds.metadata_bytes) || (v.active_operations !== 0 && v.scratch_bytes === 0) || (v.binding_count !== 0 && v.binding_bytes === 0))) throw invalid();
  return value as RuntimeControlMemory;
}

const text = (value: unknown) => typeof value === "string";
const optionalText = (value: unknown) => value === null || typeof value === "string";

/** Drops an engine refusal or forced-load record the console can't read, keeping the model. */
export function cleanPredictions(model: Model): Model {
  const support = model.engine_support as unknown as Record<string, unknown> | undefined;
  const update = support?.update as Record<string, unknown> | null | undefined;
  const supportValid = !!support && typeof support === "object" && text(support.engine) && text(support.display) && text(support.message) && text(support.kind) && optionalText(support.backend) && optionalText(support.version)
    && (update === null || (!!update && text(update.tag)))
    && Array.isArray(support.alternatives) && support.alternatives.every((other) => other && text(other.engine) && text(other.display) && typeof other.installed === "boolean");
  const forced = model.forced_load as unknown as Record<string, unknown> | undefined;
  const forcedValid = !!forced && Array.isArray(forced.reasons) && forced.reasons.every(text) && Number.isSafeInteger(forced.reservation_bytes) && Number.isSafeInteger(forced.free_bytes);
  const { engine_support: _support, forced_load: _forced, ...rest } = model;
  return { ...rest, ...(supportValid ? { engine_support: model.engine_support } : {}), ...(forcedValid ? { forced_load: model.forced_load } : {}) };
}

export function parseSnapshot(catalog: unknown, state: unknown, requests: unknown): Snapshot {
  const c = catalog as { schema_version?: unknown; data?: unknown };
  const s = state as { schema_version?: unknown; implementation?: unknown; version?: unknown; resources?: Resources; release?: unknown };
  const r = requests as { data?: unknown };
  if (c?.schema_version !== 1 || s?.schema_version !== 1 || s?.implementation !== "rust-experiment" || !Array.isArray(c.data) || !Array.isArray(r?.data) || typeof s.version !== "string" || !s.resources) {
    throw new Error("This console needs a matching Juiced service. Check the service URL.");
  }
  const positive = (value: unknown) => typeof value === "number" && Number.isSafeInteger(value) && value > 0;
  const limitsValid = (value: unknown) => {
    if (value === undefined) return true;
    if (value === null || typeof value !== "object") return false;
    const limits = value as Record<string, unknown>;
    return positive(limits.input_bytes) && positive(limits.batch) && positive(limits.output_tokens);
  };
  for (const model of c.data) {
    if (!model || typeof model.id !== "string" || !Object.hasOwn(policyNames, model.policy) || !Number.isSafeInteger(model.revision) || !limitsValid(model.request_limits) || (model.artifact_set !== undefined && (typeof model.artifact_set !== "string" || !/^set-[a-f0-9]{64}$/.test(model.artifact_set))) || (model.runtime_package !== undefined && (typeof model.runtime_package !== "string" || !/^package-[a-f0-9]{64}$/.test(model.runtime_package))) || (model.startup_waiting !== undefined && typeof model.startup_waiting !== "boolean") || (model.vision !== undefined && typeof model.vision !== "boolean") || (model.cleanup_retry_available !== undefined && typeof model.cleanup_retry_available !== "boolean") || (model.uncertain_requests !== undefined && (!Number.isSafeInteger(model.uncertain_requests) || model.uncertain_requests < 0)) || (model.uncertain_state_operations !== undefined && (!Number.isSafeInteger(model.uncertain_state_operations) || model.uncertain_state_operations < 0)) || !Array.isArray(model.operations) || !model.operations.every((operation: unknown) => typeof operation === "string")) {
      throw new Error("The service returned an invalid model catalog. Refresh or check the service version.");
    }
  }
  if (!r.data.every((record) => record && typeof record.model === "string" && typeof record.operation === "string" && typeof record.outcome === "string" && Number.isSafeInteger(record.id) && Number.isFinite(record.elapsed_ms))) {
    throw new Error("The service returned invalid request metadata. Refresh or check the service version.");
  }
  const control = parseCacheControl(s.resources.cache_control_memory);
  const runtime = parseRuntimeControl(s.resources.runtime_control_memory);
  return { models: c.data.map(cleanPredictions), resources: { ...s.resources, ...(control ? { cache_control_memory: control } : {}), ...(runtime ? { runtime_control_memory: runtime } : {}) }, version: s.version, release: parseRelease(s.release), requests: r.data };
}

export function normalizeBase(value: string): string {
  if (!value.trim()) return "";
  const url = new URL(value.trim());
  if (!["http:", "https:"].includes(url.protocol) || url.username || url.password || url.search || url.hash || url.pathname !== "/") {
    throw new Error("Use an HTTP or HTTPS service origin without credentials, path, query or fragment.");
  }
  return url.origin;
}

export type Suitability = {
  schema_version: 1;
  read_only: true;
  resources: {
    fit: "unknown";
    blockers: string[];
    declared_budget: { available_bytes: number | null; additional_worker_bytes: number | null; fits_additional_reservation: boolean | null };
  };
};

export function parseSuitability(value: unknown): Suitability {
  const object = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === "object" && !Array.isArray(value);
  const bytes = (value: unknown) => value === null || (Number.isSafeInteger(value) && (value as number) >= 0);
  if (object(value) && value.schema_version === 1 && value.read_only === true && object(value.resources)) {
    const resources = value.resources;
    const budget = resources.declared_budget;
    if (resources.fit === "unknown" && Array.isArray(resources.blockers) && resources.blockers.every((code) => typeof code === "string") && object(budget) && bytes(budget.available_bytes) && bytes(budget.additional_worker_bytes) && (budget.fits_additional_reservation === null || typeof budget.fits_additional_reservation === "boolean")) return value as Suitability;
  }
  throw new Error("This service returned an unsupported suitability contract. Check the service version.");
}
