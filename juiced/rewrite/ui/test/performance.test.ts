import { describe, expect, test } from "bun:test";
import type { RequestRecord } from "../src/domain";
import { clock, contextSummary, failed, formatMs, modelPerformance, outcomeText, promptNote, readContext, recordContext, sender, timing } from "../src/performance";

const chat = (id: number, fields: Partial<RequestRecord>): RequestRecord => ({ id, model: "Ornith-1.5-35B-A3B-GGUF", operation: "chat/completions", outcome: "completed", status: 200, elapsed_ms: 1000, queue_wait_ms: 0, ...fields });
const cold = chat(13, { elapsed_ms: 16866, input_tokens: 6477, output_tokens: 110, cached_tokens: 0, prompt_processed_tokens: 6477, prompt_tokens_per_second: 507.50559004439674, decode_tokens_per_second: 27.11526425193215, session_cache: { key: "prefix", path: "cold", slot: 1, saved_previous: false } });
const hit = chat(18, { elapsed_ms: 3047, input_tokens: 6727, output_tokens: 69, cached_tokens: 6642, prompt_processed_tokens: 85, prompt_tokens_per_second: 185.8967769872912, decode_tokens_per_second: 26.688090400411625, session_cache: { key: "prefix", path: "slot-hit", slot: 1, saved_previous: false } });
const speech = chat(19, { model: "kokoro-v1", operation: "audio/speech", elapsed_ms: 698, decode_tokens_per_second: null, prompt_tokens_per_second: null, input_tokens: null, output_tokens: null });

describe("request timing", () => {
  test("splits a cold prompt into prompt and generate time from engine rates", () => {
    const parts = timing(cold);
    expect(Math.round(parts.prompt)).toBe(12762);
    expect(Math.round(parts.generate)).toBe(4057);
    expect(parts.queue).toBe(0);
    expect(Math.round(parts.other)).toBe(47);
  });
  test("a reused prompt only spends time on its new tokens", () => {
    expect(Math.round(timing(hit).prompt)).toBe(457);
  });
  test("queue wait comes first and engine time never exceeds the remainder", () => {
    const parts = timing(chat(1, { elapsed_ms: 1000, queue_wait_ms: 600, input_tokens: 1000, prompt_tokens_per_second: 1000, output_tokens: 10, decode_tokens_per_second: 10 }));
    expect(parts.queue).toBe(600);
    expect(parts.prompt + parts.generate).toBeCloseTo(400);
    expect(parts.other).toBe(0);
  });
  test("work without token rates is all Other", () => {
    expect(timing(speech)).toEqual({ queue: 0, prompt: 0, generate: 0, other: 698, total: 698 });
  });
});

describe("model performance", () => {
  test("compares reused and full prompt time and counts cached prompt tokens", () => {
    const summaries = modelPerformance([speech, hit, cold]);
    const ornith = summaries.find((entry) => entry.model === cold.model), kokoro = summaries.find((entry) => entry.model === "kokoro-v1");
    expect(ornith!.count).toBe(2);
    expect(Math.round(ornith!.reusedPromptMs!)).toBe(457);
    expect(Math.round(ornith!.fullPromptMs!)).toBe(12762);
    expect(ornith!.cachedShare).toBeCloseTo(6642 / (6727 + 6477));
    expect(ornith!.decodeTrend).toEqual([cold.decode_tokens_per_second!, hit.decode_tokens_per_second!]);
    expect(kokoro!.decodeRate).toBeNull();
    expect(kokoro!.medianMs).toBe(698);
  });
  test("failures count separately and stay out of medians", () => {
    const [summary] = modelPerformance([chat(2, { outcome: "upstream_error", status: 502, elapsed_ms: 90000 }), chat(1, { elapsed_ms: 1000 })]);
    expect(summary!.failed).toBe(1);
    expect(summary!.medianMs).toBe(1000);
    expect(failed(chat(3, { outcome: "completed", status: 500 }))).toBe(true);
    expect(failed(chat(4, { outcome: "cancelled", status: null }))).toBe(false);
  });
  test("formats durations compactly", () => {
    expect([formatMs(698), formatMs(3047), formatMs(16866), formatMs(null)]).toEqual(["698 ms", "3.05 s", "16.9 s", "—"]);
  });
});

describe("request rows", () => {
  test("rows from another day carry the date", () => {
    const now = new Date(2026, 10, 16, 2, 2, 26).getTime();
    expect(clock(new Date(2026, 10, 16, 1, 0, 0).getTime(), now)).toBe("01:00:00");
    expect(clock(new Date(2026, 10, 15, 21, 43, 51).getTime(), now)).toBe("Nov 15 21:43:51");
    expect(clock(new Date(2025, 10, 16, 1, 0, 0).getTime(), now)).toBe("Nov 16 01:00:00");
  });
  test("a completed request shows only its status", () => {
    expect(outcomeText(chat(1, {}))).toBe("200");
    expect(outcomeText(chat(1, { outcome: "upstream_error", status: 502 }))).toBe("upstream error · 502");
    expect(outcomeText(chat(1, { outcome: "cancelled", status: null }))).toBe("cancelled");
  });
  test("only reused prompts get a note", () => {
    expect(promptNote(cold)).toBeNull();
    expect(promptNote(hit)).toBe("6,642 cached");
    expect(promptNote(chat(1, { session_cache: { key: "prefix", path: "restored", slot: 1, saved_previous: false, restore_ms: 250 } }))).toBe("restored in 250 ms");
    expect(promptNote(chat(1, { session_cache: { key: "prefix", path: "bypass", slot: 1, saved_previous: false } }))).toBeNull();
  });
  test("the sender names the protocol and key, never more", () => {
    expect(sender(chat(1, { protocol: "ollama", key_name: "Home Assistant" }))).toBe("Ollama · Home Assistant");
    expect(sender(chat(1, { protocol: "console", key_name: null }))).toBe("Console");
    expect(sender(chat(1, {}))).toBeNull();
  });
});

describe("context numbers", () => {
  test("a reply's context reads as one line and leaves out what the engine didn't report", () => {
    const context = readContext({ capacity_tokens: 32768, prompt_tokens: 1650, evaluated_tokens: 19, cached_tokens: 1631, generated_tokens: 4, extra: 1 });
    expect(context).toEqual({ capacity_tokens: 32768, prompt_tokens: 1650, evaluated_tokens: 19, cached_tokens: 1631, generated_tokens: 4 });
    expect(contextSummary(context)).toBe("1,650 prompt · 1,631 cached · 19 evaluated · 4 generated · 5% of 32,768 context");
    expect(contextSummary(readContext({ prompt_tokens: 9, generated_tokens: 3 }))).toBe("9 prompt · 3 generated");
    expect(contextSummary(readContext({ capacity_tokens: 4096 }))).toBe("4,096 context");
    expect(readContext({ prompt_tokens: -1, cached_tokens: "3" })).toBeNull();
    expect(readContext(null)).toBeNull();
  });
  test("request history shows how much of the slot a request filled", () => {
    expect(recordContext(chat(1, { input_tokens: 30, output_tokens: 2, context_tokens: 32768 }))).toBe("<1% of 32,768 context");
    expect(recordContext(chat(1, { input_tokens: 2000, output_tokens: 48, context_tokens: 4096 }))).toBe("50% of 4,096 context");
    expect(recordContext(chat(1, { input_tokens: 2000 }))).toBeNull();
  });
});
