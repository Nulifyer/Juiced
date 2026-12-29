/** Juiced's launch defaults for one llama.cpp model, as `GET /models/{id}/options` reports them. */
export type DefaultSource = "juiced" | "family" | "model-file" | "repo" | "recipe" | "tuned";
export type DefaultState = "applied" | "overridden" | "shadowed" | "off";
export type Evidence = { kind: "measured" | "publisher" | "community"; host?: string; build?: string; quant?: string; source?: string };
export type DefaultEntry = { flag: string; value: string | null; source: DefaultSource; reason: string; state: DefaultState; evidence?: Evidence | null };
/** Sampler values Juiced adds to a request that sets none, by whether the model thinks first. */
export type RequestSampling = { state: DefaultState; reason: string; evidence: Evidence; thinking: Record<string, number> | null; no_thinking: Record<string, number> | null };
export type SamplerValue = { value: string | number; source: "saved" | "juiced" | "model-file" };
export type ModelDefaults = { available: boolean; enabled: boolean; tunedStale: boolean; tunedTrial: boolean; entries: DefaultEntry[]; sampler: Record<string, SamplerValue | null>; requestSampling: RequestSampling | null; engineBuild: string | null; speedMeasuredOn: string[] };

const sources: DefaultSource[] = ["juiced", "family", "model-file", "repo", "recipe", "tuned"];
const states: DefaultState[] = ["applied", "overridden", "shadowed", "off"];
const record = (value: unknown): Record<string, unknown> => value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {};

export const sourceLabels: Record<DefaultSource, string> = { juiced: "Juiced", family: "Model family", "model-file": "Model file", repo: "Model repository", recipe: "Tested recipe", tuned: "Measured here" };

export const evidenceLabels: Record<Evidence["kind"], string> = { measured: "Tested recipe", publisher: "Model card", community: "Community setup, not tested" };

export function entryLabel(entry: Pick<DefaultEntry, "source" | "evidence">): string {
  return entry.source === "recipe" && entry.evidence ? evidenceLabels[entry.evidence.kind] : sourceLabels[entry.source];
}

/** Where a recipe's value comes from, and whether this machine now runs another engine build. */
export function evidenceNote(evidence: Evidence | null | undefined, build: string | null): string {
  if (!evidence) return "";
  if (evidence.kind === "publisher") return "From the publisher's model card.";
  if (evidence.kind === "community") return "From someone else's setup. Juiced hasn't tested it.";
  const where = [evidence.host ? `a ${evidence.host}` : "a test machine", evidence.build && `engine build ${evidence.build}`, evidence.quant && `${evidence.quant} file`].filter(Boolean).join(", ");
  return `Measured on ${where}.${evidence.build && build && evidence.build !== build ? ` This machine runs engine build ${build}, so results may differ.` : ""}`;
}

const samplerNames: [string, string][] = [["temperature", "temperature"], ["top_p", "top P"], ["top_k", "top K"], ["min_p", "min P"], ["presence_penalty", "presence penalty"], ["repeat_penalty", "repetition penalty"]];

export function samplerText(values: Record<string, number>): string {
  return samplerNames.flatMap(([key, name]) => typeof values[key] === "number" ? [`${name} ${values[key]}`] : []).join(", ");
}

const backendNames: Record<string, string> = { rocm: "ROCm", vulkan: "Vulkan", cuda: "CUDA", metal: "Metal", cpu: "CPU" };

/** Why a model with measured speed settings runs without them here. */
export function elsewhereNote(defaults: ModelDefaults): string | null {
  if (!defaults.enabled || defaults.speedMeasuredOn.length === 0 || defaults.entries.some((entry) => entry.source === "tuned" && entry.state === "applied")) return null;
  return `Juiced measured its speed settings for this model on another setup (llama.cpp with ${defaults.speedMeasuredOn.map((name) => backendNames[name] ?? name).join(" or ")}), so this model runs without them. Tune for this machine finds the best ones.`;
}

const evidenceOrigins: Record<Evidence["kind"], string> = { measured: "a tested recipe", publisher: "the model card", community: "someone else's setup" };

/** The temperature requests really get with thinking off, while a recipe supplies it. */
export function noThinkingTemperature(defaults: ModelDefaults | null | undefined): string | null {
  const sampling = defaults?.requestSampling;
  const temperature = sampling?.no_thinking?.temperature;
  return sampling?.state === "applied" && typeof temperature === "number" ? `With thinking off, requests use ${temperature}, from ${evidenceOrigins[sampling.evidence.kind]}.` : null;
}

export type TuneSpeed = { prefill_tps: number; decode_tps: number; rewrite_tps: number; together_tps: number | null };
export type TuneView = { state: "idle" | "running" | "done" | "failed"; step?: string; error?: string; candidates: { label: string; speed: TuneSpeed; wrong: string[] }[]; arguments?: string[]; warning?: string };

export function parseTune(value: unknown): TuneView {
  const body = record(value);
  const state = ["idle", "running", "done", "failed"].includes(body.state as string) ? body.state as TuneView["state"] : "idle";
  const result = record(body.result);
  const list = Array.isArray(body.candidates) ? body.candidates : Array.isArray(record(result.measurements).candidates) ? record(result.measurements).candidates as unknown[] : [];
  const candidates = list.flatMap((item) => {
    const entry = record(item), speed = record(entry.speed);
    const number = (key: string) => typeof speed[key] === "number" ? speed[key] as number : 0;
    const wrong = Array.isArray(entry.wrong) ? entry.wrong.filter((item): item is string => typeof item === "string") : [];
    return typeof entry.label === "string" ? [{ label: entry.label, speed: { prefill_tps: number("prefill_tps"), decode_tps: number("decode_tps"), rewrite_tps: number("rewrite_tps"), together_tps: typeof speed.together_tps === "number" ? speed.together_tps : null }, wrong }] : [];
  });
  return { state, step: typeof body.step === "string" ? body.step : undefined, error: typeof body.error === "string" ? body.error : undefined, candidates, arguments: Array.isArray(result.arguments) ? result.arguments.filter((item): item is string => typeof item === "string") : undefined, warning: typeof result.warning === "string" ? result.warning : undefined };
}

function parseEvidence(value: unknown): Evidence | null {
  const item = record(value);
  if (!["measured", "publisher", "community"].includes(item.kind as string)) return null;
  const text = (key: string) => typeof item[key] === "string" ? item[key] as string : undefined;
  return { kind: item.kind as Evidence["kind"], host: text("host"), build: text("build"), quant: text("quant"), source: text("source") };
}

function parseRequestSampling(value: unknown): RequestSampling | null {
  const item = record(value), evidence = parseEvidence(item.evidence);
  if (!evidence || typeof item.reason !== "string" || !states.includes(item.state as DefaultState)) return null;
  const set = (key: string) => {
    const values = Object.entries(record(item[key])).filter((entry): entry is [string, number] => typeof entry[1] === "number");
    return values.length ? Object.fromEntries(values) : null;
  };
  return { state: item.state as DefaultState, reason: item.reason, evidence, thinking: set("thinking"), no_thinking: set("no_thinking") };
}

export function parseModelDefaults(value: unknown): ModelDefaults | null {
  const body = record(value);
  if (typeof body.available !== "boolean" || typeof body.enabled !== "boolean" || !Array.isArray(body.entries)) return null;
  const entries = body.entries.flatMap((item): DefaultEntry[] => {
    const entry = record(item);
    if (typeof entry.flag !== "string" || !(entry.value === null || typeof entry.value === "string") || !sources.includes(entry.source as DefaultSource) || typeof entry.reason !== "string" || !states.includes(entry.state as DefaultState)) return [];
    return [{ ...entry, evidence: parseEvidence(entry.evidence) } as DefaultEntry];
  });
  const sampler = Object.fromEntries(Object.entries(record(body.sampler)).map(([key, item]) => {
    const value = record(item);
    const ok = (typeof value.value === "string" || typeof value.value === "number") && ["saved", "juiced", "model-file"].includes(value.source as string);
    return [key, ok ? value as SamplerValue : null];
  }));
  return { available: body.available, enabled: body.enabled, tunedStale: body.tuned_stale === true, tunedTrial: body.tuned_trial === true, entries, sampler, requestSampling: parseRequestSampling(body.request_sampling), engineBuild: typeof body.engine_build === "string" ? body.engine_build : null, speedMeasuredOn: Array.isArray(body.speed_measured_on) ? body.speed_measured_on.filter((item): item is string => typeof item === "string") : [] };
}

export function argument(entry: Pick<DefaultEntry, "flag" | "value">): string {
  return entry.value === null ? entry.flag : `${entry.flag} ${entry.value}`;
}

/** A stable name for what Juiced adds right now, to notice when a release changes it. */
export function appliedKey(defaults: ModelDefaults): string {
  return defaults.entries.filter((entry) => entry.state === "applied").map(argument).join("\n");
}

/** Arguments added since this client last recorded the defaults. Nothing is new before a first record. */
export function changedSince(defaults: ModelDefaults, seen: string | null): string[] {
  if (!defaults.enabled || seen === null || seen === appliedKey(defaults)) return [];
  const before = new Set((seen ?? "").split("\n").filter(Boolean));
  return defaults.entries.filter((entry) => entry.state === "applied" && !before.has(argument(entry)) && entry.source !== "juiced").map(argument);
}
