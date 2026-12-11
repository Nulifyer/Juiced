/** Engine launch settings the service declares per engine: the console renders them without
 * knowing the engine. */
export type SettingKind = "count" | "decimal" | "bytes" | "choice" | "switch";
export type SettingField = { key: string; group: string; label: string; help: string; kind: SettingKind; min?: number; max?: number; choices?: string[]; advanced: boolean };
export type EngineSettings = { groups: { id: string; label: string }[]; fields: SettingField[]; values: Record<string, unknown> };
export type SettingsDraft = Record<string, string>;

const kinds: SettingKind[] = ["count", "decimal", "bytes", "choice", "switch"];
const GIB = 1024 ** 3;
const record = (value: unknown): Record<string, any> | null => value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, any> : null;

export function parseEngineSettings(value: unknown): EngineSettings | null {
  const item = record(value);
  const schema = record(item?.schema);
  if (!item || !schema || !Array.isArray(schema.groups) || !Array.isArray(schema.fields)) return null;
  const groups = schema.groups.map(record).filter((group): group is Record<string, any> => !!group && typeof group.id === "string").map((group) => ({ id: group.id as string, label: typeof group.label === "string" ? group.label : group.id }));
  const fields = schema.fields.map(record).filter((field): field is Record<string, any> => !!field && typeof field.key === "string" && kinds.includes(field.kind)).map((field) => ({
    key: field.key, group: typeof field.group === "string" ? field.group : "", label: typeof field.label === "string" ? field.label : field.key, help: typeof field.help === "string" ? field.help : "",
    kind: field.kind as SettingKind, min: typeof field.min === "number" ? field.min : undefined, max: typeof field.max === "number" ? field.max : undefined,
    choices: Array.isArray(field.choices) ? field.choices.filter((choice: unknown): choice is string => typeof choice === "string") : undefined, advanced: field.advanced === true,
  }));
  return { groups, fields, values: record(item.values) ?? {} };
}

function text(field: SettingField, value: unknown): string {
  if (value === null || value === undefined) return "";
  if (field.kind === "switch") return value === true ? "on" : value === false ? "off" : "";
  if (field.kind === "bytes" && typeof value === "number") return String(Math.round(value / GIB * 100) / 100);
  return typeof value === "number" || typeof value === "string" ? String(value) : "";
}

export function settingsDraft(settings: EngineSettings): SettingsDraft {
  return Object.fromEntries(settings.fields.map((field) => [field.key, text(field, settings.values[field.key])]));
}

function parsed(field: SettingField, raw: string): unknown {
  const value = raw.trim();
  if (!value) return null;
  if (field.kind === "switch") return value === "on";
  if (field.kind === "choice") {
    if (!field.choices?.includes(value)) throw new Error(`${field.label} must be one of ${field.choices?.join(", ")}.`);
    return value;
  }
  const number = Number(value);
  if (!/^-?(\d+\.?\d*|\.\d+)$/.test(value) || !Number.isFinite(number)) throw new Error(`${field.label} must be a number, or empty for the default.`);
  if (field.kind === "bytes") {
    const bytes = Math.round(number * GIB);
    if ((field.min !== undefined && bytes < field.min) || (field.max !== undefined && bytes > field.max)) throw new Error(`${field.label} must be from ${(field.min ?? 0) / GIB} to ${(field.max ?? 0) / GIB} GiB.`);
    return bytes;
  }
  if (field.kind === "count" && !Number.isSafeInteger(number)) throw new Error(`${field.label} must be a whole number, or empty for the default.`);
  if ((field.min !== undefined && number < field.min) || (field.max !== undefined && number > field.max)) throw new Error(`${field.label} must be from ${field.min} to ${field.max}.`);
  return number;
}

/** The changed settings only: a value sets one, `null` restores the engine default. */
export function settingsPatch(settings: EngineSettings, saved: SettingsDraft, draft: SettingsDraft): Record<string, unknown> {
  return Object.fromEntries(settings.fields.filter((field) => (draft[field.key] ?? "") !== (saved[field.key] ?? "")).map((field) => [field.key, parsed(field, draft[field.key] ?? "")]));
}
