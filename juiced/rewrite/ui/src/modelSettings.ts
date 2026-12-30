export type TunedKey = "temperature" | "top_p" | "top_k" | "min_p" | "repeat_penalty" | "reasoning_budget" | "batch_threads" | "batch_size" | "ubatch_size" | "flash_attention" | "cache_type_k" | "cache_type_v" | "speculative" | "devices";
/** One launch setting as the service describes it in a model's `launch_fields`. */
export type EngineField = { key: string; label: string; help: string; kind: "count" | "signed" | "decimal" | "choice" | "list" | "name"; min: number; max: number; step?: number; multiple?: number; choices?: string[]; section: string; common: boolean };
export type Field = EngineField & { key: TunedKey };
export type TunedDraft = Record<TunedKey, string> & { extra: string };
export type TunedOptions = Record<TunedKey, number | string | null>;

/** The llama.cpp flags each setting writes; Juiced's launch defaults name the flag they set. */
const flags: Record<TunedKey, string[]> = {
  temperature: ["--temp", "--temperature"], top_p: ["--top-p"], top_k: ["--top-k"], min_p: ["--min-p"], repeat_penalty: ["--repeat-penalty"], reasoning_budget: ["--reasoning-budget"],
  batch_threads: ["--threads-batch", "-tb"], batch_size: ["--batch-size", "-b"], ubatch_size: ["--ubatch-size", "-ub"], flash_attention: ["--flash-attn", "-fa"], cache_type_k: ["--cache-type-k", "-ctk"], cache_type_v: ["--cache-type-v", "-ctv"], speculative: ["--spec-type"], devices: ["--device", "-dev"],
};
const keys = Object.keys(flags) as TunedKey[];

const text = (value: unknown) => typeof value === "number" ? String(value) : typeof value === "string" ? value : "";
const record = (value: unknown): Record<string, unknown> => value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {};

const fieldKinds = ["count", "signed", "decimal", "choice", "list", "name"];
export function parseLaunchFields(value: unknown): EngineField[] {
  return (Array.isArray(value) ? value : []).map(record).flatMap((field): EngineField[] => {
    if (typeof field.key !== "string" || typeof field.label !== "string" || !fieldKinds.includes(field.kind as string)) return [];
    const number = (key: string) => typeof field[key] === "number" ? field[key] as number : undefined;
    return [{
      key: field.key, label: field.label, help: text(field.help), kind: field.kind as EngineField["kind"], min: number("min") ?? 0, max: number("max") ?? 0, step: number("step"), multiple: number("multiple"),
      choices: Array.isArray(field.choices) ? field.choices.filter((choice): choice is string => typeof choice === "string") : undefined, section: text(field.section), common: field.tier === "common",
    }];
  });
}

/** The llama.cpp settings this console knows how to draft. */
export const tunedFields = (fields: readonly EngineField[]): Field[] => fields.filter((field): field is Field => keys.includes(field.key as TunedKey));

export function tunedDraft(saved: unknown, extra: readonly string[]): TunedDraft {
  const values = record(saved);
  return { ...Object.fromEntries(keys.map((key) => [key, text(values[key])])) as Record<TunedKey, string>, extra: joinArgs(extra) };
}

export function sameTuned(left: TunedDraft, right: TunedDraft): boolean {
  return left.extra === right.extra && keys.every((key) => left[key] === right[key]);
}

/** The KV cache precisions offered as one choice; both caches get the same type. */
export const kvChoices = [["f16", "16-bit"], ["q8_0", "8-bit"], ["q4_0", "4-bit"]] as const;
const quantized = (value: string) => value !== "" && !["f16", "bf16", "f32"].includes(value);

/** A launch-setting combination llama.cpp refuses, as a sentence to show beside the field. */
export function conflict(draft: TunedDraft): string | null {
  if (draft.flash_attention === "off" && quantized(draft.cache_type_v.trim())) return "8-bit and 4-bit KV caches need flash attention. Set it to Auto or On, or use a 16-bit cache.";
  return null;
}

export function tunedOptions(draft: TunedDraft, fields: readonly Field[]): TunedOptions {
  const refused = conflict(draft);
  if (refused) throw new Error(refused);
  return Object.fromEntries(fields.map((field) => {
    const value = draft[field.key].trim();
    if (!value) return [field.key, null];
    if (field.kind === "list") {
      if (!/^(none|[A-Za-z]\w*\d(,[A-Za-z]\w*\d)*)$/.test(value)) throw new Error(`${field.label} must be device names such as CUDA0, separated by commas.`);
      return [field.key, value];
    }
    if (field.kind === "choice") {
      if (!field.choices!.includes(value)) throw new Error(`${field.label} must be one of ${field.choices!.join(", ")}.`);
      return [field.key, value];
    }
    const number = Number(value);
    const whole = field.kind !== "decimal";
    if (!/^-?(\d+\.?\d*|\.\d+)$/.test(value) || !Number.isFinite(number) || (whole && !Number.isSafeInteger(number)) || number < field.min || number > field.max)
      throw new Error(`${field.label} must be ${whole ? "a whole number" : "a number"} from ${field.min} to ${field.max}, or empty for the default.`);
    return [field.key, number];
  })) as TunedOptions;
}

/** What an empty field falls back to: the value the profile already passes, then Juiced's or the
 * model file's default, else the engine default. */
type Applied = { flag: string; value: string | null; state: string; source: string };
const appliedNames: Record<string, string> = { juiced: "Juiced", family: "model family", "model-file": "model file", repo: "model repository", recipe: "tested recipe", tuned: "measured here" };

/** The value an empty setting runs with and where it comes from: the profile, Juiced's applied defaults, the model file, then the engine. */
export function fallback(key: TunedKey, effective: unknown, defaults: unknown, model?: Record<string, { value: string | number; source: string } | null>, applied: readonly Applied[] = []): string {
  const found = resolve(key, effective, defaults, model, applied);
  return found ? `${found.value} (${found.source})` : "Engine default";
}

/** The value an empty setting runs with, and who chose it, or null when only the engine knows. */
export function resolve(key: TunedKey, effective: unknown, defaults: unknown, model?: Record<string, { value: string | number; source: string } | null>, applied: readonly Applied[] = []): { value: string; source: string } | null {
  const current = record(effective)[key], engine = record(defaults)[key];
  if (current !== undefined && current !== null) return { value: text(current), source: "profile" };
  const juiced = applied.find((entry) => entry.state === "applied" && entry.value !== null && flags[key].includes(entry.flag));
  if (juiced) return { value: juiced.value!, source: appliedNames[juiced.source] ?? "Juiced" };
  const chosen = model?.[key];
  if (chosen && chosen.source !== "saved") return { value: text(chosen.value), source: chosen.source === "model-file" ? "model file" : "Juiced" };
  if (engine !== undefined && engine !== null) return { value: text(engine), source: "engine default" };
  return null;
}

/** The launch values without the saved ones, which is what an emptied field falls back to. */
export function unsaved(effective: unknown, saved: unknown): Record<string, unknown> {
  const kept = record(saved);
  return Object.fromEntries(Object.entries(record(effective)).filter(([key]) => kept[key] === undefined || kept[key] === null));
}

export type Speed = { k: string; v: string; flash: string; ubatch: string | null; speculative: string; draftsByDefault: boolean; kind: string | null; refused: string | null; origin: (key: TunedKey) => string | null };
const origins: Record<string, string> = { profile: "From this model's launch arguments", "model file": "From the model file", "model repository": "From the model repository", "tested recipe": "From a tested recipe", "model family": "Juiced default for this model family", "measured here": "Measured on this machine", Juiced: "Juiced default" };

/** What the Speed and memory settings run with, counting values the draft leaves to defaults. */
export function speedState(draft: TunedDraft, effective: unknown, saved: unknown, defaults: unknown, model?: Record<string, { value: string | number; source: string } | null>, applied: readonly Applied[] = []): Speed {
  const base = unsaved(effective, saved);
  const inherited = (key: TunedKey) => resolve(key, base, defaults, model, applied);
  const value = (key: TunedKey, otherwise: string) => draft[key].trim() || inherited(key)?.value || otherwise;
  const v = value("cache_type_v", "f16"), flash = value("flash_attention", "auto");
  const baseline = inherited("speculative")?.value ?? (drafts(applied) ? "on" : "none");
  const known = [draft.speculative, text(record(saved).speculative), text(record(effective).speculative), ...applied.filter((entry) => entry.flag === "--spec-type").map((entry) => entry.value ?? "")].map((item) => item.trim()).find((item) => item && item !== "none");
  return {
    k: value("cache_type_k", "f16"), v, flash, ubatch: draft.ubatch_size.trim() || inherited("ubatch_size")?.value || null,
    speculative: draft.speculative.trim() || baseline, draftsByDefault: baseline !== "none", kind: known ?? (baseline !== "none" ? baseline : null),
    refused: conflict({ ...draft, cache_type_v: v, flash_attention: flash }),
    origin: (key) => { const from = inherited(key)?.source; return !from || from === "engine default" ? null : origins[from] ?? `From ${from}`; },
  };
}

/** The speculative value that turns drafting on or off from the current state. */
export function draftToggle(speed: Speed, on: boolean): string {
  if (on) return speed.draftsByDefault ? "" : speed.kind ?? "draft-mtp";
  return speed.draftsByDefault ? "none" : "";
}

export type BackendDevice = { name: string; description: string; total_bytes: number; free_bytes: number };
export function parseDevices(value: unknown): BackendDevice[] {
  const list = record(value).devices;
  return (Array.isArray(list) ? list : []).flatMap((item) => {
    const device = record(item);
    return typeof device.name === "string" && typeof device.description === "string" && typeof device.total_bytes === "number" && typeof device.free_bytes === "number" ? [device as BackendDevice] : [];
  });
}

/** The device list a selection saves: empty when every device is chosen. */
export function chosenDevices(all: readonly BackendDevice[], picked: readonly string[]): string {
  const kept = all.map((device) => device.name).filter((name) => picked.includes(name));
  return kept.length === all.length ? "" : kept.join(",");
}

/** Whether the model drafts tokens by default, from an MTP head, an attached drafter or a recipe. */
export const drafts = (applied: readonly Applied[]) => applied.some((entry) => entry.flag === "--spec-type" && entry.state !== "off" && entry.value !== null && entry.value !== "none");

// Argument text uses shell-style quoting but is never evaluated by a shell.
export function splitArgs(source: string): string[] {
  const tokens: string[] = [];
  let token = "", quote = "", escaped = false, started = false;
  for (const character of source) {
    if (escaped) { token += character; escaped = false; started = true; }
    else if (character === "\\" && quote !== "'") { escaped = true; started = true; }
    else if (quote) { if (character === quote) quote = ""; else token += character; }
    else if (character === "'" || character === '"') { quote = character; started = true; }
    else if (/\s/.test(character)) { if (started) { tokens.push(token); token = ""; started = false; } }
    else { token += character; started = true; }
  }
  if (escaped || quote) throw new Error("Close the quote in the extra arguments before saving.");
  if (started) tokens.push(token);
  return tokens;
}

export function joinArgs(tokens: readonly string[]): string {
  return tokens.map((token) => /^[A-Za-z0-9_./:=,+@%-]+$/.test(token) ? token : `'${token.replace(/'/g, `'\\''`)}'`).join(" ");
}

export function engineDraft(fields: EngineField[], values: unknown): Record<string, string> {
  const current = record(values);
  return Object.fromEntries(fields.map((field) => [field.key, text(current[field.key])]));
}

/** A merge patch with only the changed keys; empty clears a key back to the engine default. */
export function enginePatch(fields: EngineField[], saved: Record<string, string>, draft: Record<string, string>): Record<string, number | string | null> {
  const patch: Record<string, number | string | null> = {};
  for (const field of fields) {
    const value = (draft[field.key] ?? "").trim();
    if (value === (saved[field.key] ?? "").trim()) continue;
    if (!value) { patch[field.key] = null; continue; }
    if (field.kind === "name") {
      if (!/^[A-Za-z0-9_+.-]{1,32}$/.test(value)) throw new Error(`${field.label} must be a short name of letters, digits and _ + . -.`);
      patch[field.key] = value; continue;
    }
    const number = Number(value);
    const whole = field.kind !== "decimal";
    if (!Number.isFinite(number) || (whole && !Number.isSafeInteger(number)) || number < field.min || number > field.max || (field.multiple !== undefined && number % field.multiple !== 0))
      throw new Error(`${field.label} must be ${whole ? "a whole number" : "a number"} from ${field.min} to ${field.max}${field.multiple ? `, a multiple of ${field.multiple}` : ""}.`);
    patch[field.key] = number;
  }
  return patch;
}
