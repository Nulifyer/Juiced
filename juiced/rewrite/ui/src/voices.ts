import { voiceAliases } from "./VoiceSelect";

export type VoiceRow = { list: string[]; saved: [string, string][]; fallback: string | null; error: string | null; aliases: Record<string, string[]> };

const words = (value: unknown): value is string => typeof value === "string";

/** One speech model's row of `juiced/voices`: the engine's voices, the saved ones and the default in use. */
export function parseVoiceRow(value: unknown): VoiceRow {
  const data = value && typeof value === "object" ? (value as { data?: unknown }).data : undefined;
  const row = (Array.isArray(data) ? data[0] : undefined) as { voices?: unknown; saved?: unknown; default?: unknown; error?: unknown } | undefined;
  return {
    list: Array.isArray(row?.voices) ? row.voices.filter(words).slice(0, 512) : [],
    saved: row?.saved && typeof row.saved === "object" ? Object.entries(row.saved).filter((entry): entry is [string, string] => words(entry[1])) : [],
    fallback: words(row?.default) ? row.default : null,
    error: words(row?.error) ? "Juiced couldn't read this model's voice pack, so its voices aren't listed. Download the model again." : null,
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

/** Why a name can't be saved, by the service's rule, or null. */
export function voiceNameProblem(name: string, list: string[]): string | null {
  const text = name.trim();
  if (!text) return null;
  if (text.toLowerCase() === "default") return "The name \"default\" is reserved.";
  if (!/^[\p{L}\p{N} _-]+$/u.test(text)) return "Use letters, digits, spaces, dashes or underscores.";
  return list.some((voice) => voice.toLowerCase() === text.toLowerCase()) ? "This model already has a voice with that name." : null;
}

export const MAX_DESCRIPTION_BYTES = 1024;
export const descriptionFits = (text: string) => new TextEncoder().encode(text.trim()).length <= MAX_DESCRIPTION_BYTES;

/** The draft that saving `voice` came from, when the form could have made it. */
export function splitMix(voice: string): { first: string; second: string; share: number } | null {
  const mix = /^([A-Za-z0-9_-]+)\.([1-9])\+([A-Za-z0-9_-]+)\.([1-9])$/.exec(voice);
  if (mix) return Number(mix[2]) + Number(mix[4]) === 10 ? { first: mix[1]!, second: mix[3]!, share: Number(mix[2]) } : null;
  return /^[A-Za-z0-9_-]+$/.test(voice) ? { first: voice, second: "", share: 5 } : null;
}
