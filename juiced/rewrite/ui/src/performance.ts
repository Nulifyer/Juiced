import { effortName } from "./api";
import type { RequestRecord } from "./domain";
import { samplerText } from "./modelDefaults";

export type Timing = { queue: number; prompt: number; generate: number; other: number; total: number };
export type ModelPerformance = {
  model: string; count: number; failed: number; medianMs: number | null;
  promptRate: number | null; decodeRate: number | null; cachedShare: number | null;
  reusedPromptMs: number | null; fullPromptMs: number | null; decodeTrend: number[];
};

export const pathNames: Record<string, string> = { "slot-hit": "Still loaded", restored: "Restored from disk", cold: "Processed in full", bypass: "Not cached" };

export function failed(record: RequestRecord): boolean {
  return (record.outcome !== "completed" && record.outcome !== "cancelled") || (record.status ?? 0) >= 400;
}

function processedTokens(record: RequestRecord): number | null {
  if (record.prompt_processed_tokens != null) return record.prompt_processed_tokens;
  if (record.input_tokens == null) return null;
  return Math.max(0, record.input_tokens - (record.cached_tokens ?? 0));
}

/** Splits elapsed time using the engine's own token rates; the remainder covers transport, restores and non-token work. */
export function timing(record: RequestRecord): Timing {
  const total = Math.max(0, record.elapsed_ms);
  const queue = Math.min(total, Math.max(0, record.queue_wait_ms ?? 0));
  const processed = processedTokens(record);
  let prompt = processed != null && record.prompt_tokens_per_second ? processed / record.prompt_tokens_per_second * 1000 : 0;
  let generate = record.output_tokens != null && record.decode_tokens_per_second ? record.output_tokens / record.decode_tokens_per_second * 1000 : 0;
  const room = total - queue, engine = prompt + generate;
  if (engine > room && engine > 0) { prompt *= room / engine; generate *= room / engine; }
  return { queue, prompt, generate, other: Math.max(0, total - queue - prompt - generate), total };
}

export function median(values: number[]): number | null {
  if (!values.length) return null;
  const sorted = [...values].sort((left, right) => left - right);
  const middle = sorted.length >> 1;
  return sorted.length % 2 ? sorted[middle]! : (sorted[middle - 1]! + sorted[middle]!) / 2;
}

const known = (values: (number | null | undefined)[]) => values.filter((value): value is number => value != null && Number.isFinite(value));

/** Records arrive newest first; trends read oldest to newest. */
export function modelPerformance(records: RequestRecord[]): ModelPerformance[] {
  const groups = new Map<string, RequestRecord[]>();
  for (const record of records) groups.set(record.model, [...groups.get(record.model) ?? [], record]);
  return [...groups].map(([model, all]) => {
    const ok = all.filter((record) => !failed(record) && record.outcome === "completed");
    const promptMs = (paths: string[]) => median(ok.filter((record) => record.session_cache && paths.includes(record.session_cache.path)).map((record) => timing(record).prompt));
    const cachedInput = ok.filter((record) => record.cached_tokens != null && record.input_tokens);
    const input = cachedInput.reduce((sum, record) => sum + record.input_tokens!, 0);
    return {
      model, count: all.length, failed: all.filter(failed).length, medianMs: median(ok.map((record) => record.elapsed_ms)),
      promptRate: median(known(ok.map((record) => record.prompt_tokens_per_second))),
      decodeRate: median(known(ok.map((record) => record.decode_tokens_per_second))),
      cachedShare: input ? cachedInput.reduce((sum, record) => sum + record.cached_tokens!, 0) / input : null,
      reusedPromptMs: promptMs(["slot-hit", "restored"]), fullPromptMs: promptMs(["cold", "bypass"]),
      decodeTrend: known(ok.map((record) => record.decode_tokens_per_second)).reverse(),
    };
  });
}

export function formatMs(ms: number | null): string {
  if (ms == null) return "—";
  if (ms < 1000) return `${Math.round(ms)} ms`;
  return `${(ms / 1000).toFixed(ms < 10_000 ? 2 : 1)} s`;
}

export const count = (value: number | null | undefined) => value == null ? "—" : value.toLocaleString("en-US");

/** "21:43:51" today, "Nov 15 21:43:51" on any other day. */
export function clock(ms: number, now = Date.now()): string {
  const at = new Date(ms), today = new Date(now);
  const time = at.toLocaleTimeString([], { hour12: false });
  const sameDay = at.getFullYear() === today.getFullYear() && at.getMonth() === today.getMonth() && at.getDate() === today.getDate();
  return sameDay ? time : `${at.toLocaleDateString("en-US", { month: "short", day: "numeric" })} ${time}`;
}

export function outcomeText(record: RequestRecord): string {
  if (record.outcome === "completed" && record.status) return String(record.status);
  return `${record.outcome.replaceAll("_", " ")}${record.status ? ` · ${record.status}` : ""}`;
}

/** Only prompts the engine did not read in full get a note. */
export function promptNote(record: RequestRecord): string | null {
  const session = record.session_cache;
  const cached = record.cached_tokens ? `${count(record.cached_tokens)} cached` : null;
  if (session?.path === "restored") return [session.restore_ms != null ? `restored in ${formatMs(session.restore_ms)}` : "restored", cached].filter(Boolean).join(" · ");
  if (session?.path === "slot-hit") return cached ?? "cached";
  return cached;
}

/** The context numbers Juiced adds to a chat or completion reply as `juiced_context`. */
export type ResponseContext = { capacity_tokens?: number; prompt_tokens?: number; evaluated_tokens?: number; cached_tokens?: number; generated_tokens?: number };

const contextKeys = ["capacity_tokens", "prompt_tokens", "evaluated_tokens", "cached_tokens", "generated_tokens"] as const;

export function readContext(value: unknown): ResponseContext | null {
  if (!value || typeof value !== "object") return null;
  const context: ResponseContext = {};
  for (const key of contextKeys) {
    const number = (value as Record<string, unknown>)[key];
    if (typeof number === "number" && Number.isSafeInteger(number) && number >= 0) context[key] = number;
  }
  return Object.keys(context).length ? context : null;
}

/** "5% of 32,768 context": how much of the slot the prompt and reply filled. */
export function contextFill(used: number | null | undefined, capacity: number | null | undefined): string | null {
  if (!capacity) return null;
  if (used == null) return `${count(capacity)} context`;
  const share = used / capacity * 100;
  const shown = share > 0 && share < 1 ? "<1" : String(Math.round(share));
  return `${shown}% of ${count(capacity)} context`;
}

/** One line for a reply: "1,650 prompt · 1,631 cached · 19 evaluated · 4 generated · 5% of 32,768 context". */
export function contextSummary(context: ResponseContext | null | undefined): string | null {
  if (!context) return null;
  const used = context.prompt_tokens != null && context.generated_tokens != null ? context.prompt_tokens + context.generated_tokens : context.prompt_tokens;
  const parts = [
    context.prompt_tokens != null ? `${count(context.prompt_tokens)} prompt` : null,
    context.cached_tokens ? `${count(context.cached_tokens)} cached` : null,
    context.evaluated_tokens != null && context.cached_tokens ? `${count(context.evaluated_tokens)} evaluated` : null,
    context.generated_tokens != null ? `${count(context.generated_tokens)} generated` : null,
    contextFill(used, context.capacity_tokens),
  ].filter(Boolean);
  return parts.length ? parts.join(" · ") : null;
}

/** The request history's share of the slot a request used. */
export function recordContext(record: RequestRecord): string | null {
  const used = record.input_tokens != null ? record.input_tokens + (record.output_tokens ?? 0) : null;
  return contextFill(used, record.context_tokens);
}

/** What Juiced added to a request that left it out. */
export function filledNote(record: RequestRecord): string | null {
  const { thinking, sampling } = record.filled ?? {};
  const parts = [thinking ? thinking === "none" ? "turned thinking off" : `set thinking to ${effortName(thinking)}` : null, sampling ? `added ${samplerText(sampling)}` : null].filter(Boolean);
  return parts.length ? `Juiced ${parts.join(" and ")}` : null;
}

const protocolNames: Record<string, string> = { openai: "OpenAI", ollama: "Ollama", anthropic: "Anthropic", automatic1111: "AUTOMATIC1111", mcp: "MCP", realtime: "Realtime", wyoming: "Wyoming", console: "Console", internal: "Juiced", native: "Juiced API" };

/** Who sent a request: its protocol and the API key's name. */
export function sender(record: RequestRecord): string | null {
  const protocol = record.protocol ? protocolNames[record.protocol] ?? record.protocol : null;
  return [protocol, record.key_name].filter(Boolean).join(" · ") || null;
}
