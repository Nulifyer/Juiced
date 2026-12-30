import { voiceAliases } from "./VoiceSelect";

export type VoiceRow = { list: string[]; saved: [string, string][]; fallback: string | null; aliases: Record<string, string[]> };

const words = (value: unknown): value is string => typeof value === "string";

/** One speech model's row of `juiced/voices`: the engine's voices, the saved ones and the default in use. */
export function parseVoiceRow(value: unknown): VoiceRow {
  const data = value && typeof value === "object" ? (value as { data?: unknown }).data : undefined;
  const row = (Array.isArray(data) ? data[0] : undefined) as { voices?: unknown; saved?: unknown; default?: unknown } | undefined;
  return {
    list: Array.isArray(row?.voices) ? row.voices.filter(words).slice(0, 512) : [],
    saved: row?.saved && typeof row.saved === "object" ? Object.entries(row.saved).filter((entry): entry is [string, string] => words(entry[1])) : [],
    fallback: words(row?.default) ? row.default : null,
    aliases: voiceAliases(value),
  };
}

/** A blend as the engine takes it, with `share` tenths of the first voice. */
export const mixVoices = (first: string, second: string, share: number) => second && second !== first ? `${first}.${share}+${second}.${10 - share}` : first;

/** `af_sarah.4+af_nicole.6` in words; anything else as it is. */
export function voiceMeaning(voice: string): string {
  const parts = voice.split("+").map((part) => /^([A-Za-z0-9_-]+)\.(\d)$/.exec(part));
  return parts.length > 1 && parts.every((part) => part !== null) ? parts.map((part) => `${part![1]} ${part![2]}0%`).join(", ") : voice;
}
