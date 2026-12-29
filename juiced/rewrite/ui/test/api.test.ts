import { afterEach, expect, spyOn, test } from "bun:test";
import { chatTestTokenLimit, chatTokenCeiling, Client, effortLevels, replyLimitNote } from "../src/api";

let fetchSpy: ReturnType<typeof spyOn> | undefined;
afterEach(() => fetchSpy?.mockRestore());

test("credentials use only the authorization header and cancellation is forwarded", async () => {
  let seenUrl = "";
  let seen: RequestInit | undefined;
  fetchSpy = spyOn(globalThis, "fetch").mockImplementation(Object.assign(async (url: Parameters<typeof fetch>[0], options?: Parameters<typeof fetch>[1]) => {
    seenUrl = String(url); seen = options;
    return Response.json({ ok: true });
  }, { preconnect: fetch.preconnect }));
  const controller = new AbortController();
  const client = new Client("http://localhost:13306", "private-key");
  await client.request("load", { model: "one" }, controller.signal);
  expect(seenUrl).toBe("http://localhost:13306/v1/load");
  expect(seen?.headers).toEqual({ Authorization: "Bearer private-key", "Content-Type": "application/json" });
  expect(seen?.body).toBe('{"model":"one"}');
  expect(seen?.signal).toBe(controller.signal);
  expect(seen?.redirect).toBe("error");
});

test("structured conflict errors preserve the server's recovery instruction", async () => {
  fetchSpy = spyOn(globalThis, "fetch").mockResolvedValue(Response.json({ error: { code: "revision_conflict", message: "Refresh and review current policy." } }, { status: 409 }));
  await expect(new Client("", "").request("juiced/policy", {})).rejects.toMatchObject({ status: 409, code: "revision_conflict", message: "Refresh and review current policy." });
});

test("unreadable responses produce a bounded actionable error", async () => {
  fetchSpy = spyOn(globalThis, "fetch").mockResolvedValue(new Response("private stack trace", { status: 502 }));
  await expect(new Client("", "").request("health")).rejects.toMatchObject({ status: 502, code: "invalid_json", message: "The service returned an unreadable response (502)." });
});

test("session-bound completion sends the opaque identifier only in its header", async () => {
  let seenUrl = ""; let seen: RequestInit | undefined;
  fetchSpy = spyOn(globalThis, "fetch").mockImplementation(Object.assign(async (url: Parameters<typeof fetch>[0], options?: Parameters<typeof fetch>[1]) => {
    seenUrl = String(url); seen = options;
    return Response.json({ choices: [{ text: "fixture" }] });
  }, { preconnect: fetch.preconnect }));
  await new Client("", "operator-key").request("completions", { model: "one", prompt: "temporary", stream: false }, undefined, "opaque-context");
  expect(seenUrl).toBe("/v1/completions");
  expect(seen?.headers).toEqual({ Authorization: "Bearer operator-key", "X-Juiced-Session": "opaque-context", "Content-Type": "application/json" });
  expect(seen?.body).not.toContain("opaque-context");
  expect(seen?.body).not.toContain("operator-key");
});

test("snapshot polling forwards one cancellation signal to every inventory request", async () => {
  const seen: (AbortSignal | null | undefined)[] = [];
  fetchSpy = spyOn(globalThis, "fetch").mockImplementation(Object.assign(async (_url: Parameters<typeof fetch>[0], options?: Parameters<typeof fetch>[1]) => {
    seen.push(options?.signal);
    return Response.json({});
  }, { preconnect: fetch.preconnect }));
  const controller = new AbortController();
  await expect(new Client("", "").snapshot(controller.signal)).rejects.toThrow("matching Juiced service");
  expect(seen).toEqual([controller.signal, controller.signal, controller.signal]);
});


test("temporary chat uses an explicit reply bound within the service profile and forwards cancellation", async () => {
  const calls: RequestInit[] = [];
  fetchSpy = spyOn(globalThis, "fetch").mockImplementation(Object.assign(async (_url: Parameters<typeof fetch>[0], options?: Parameters<typeof fetch>[1]) => {
    calls.push(options!);
    return Response.json({ choices: [{ message: { content: "fixture" } }] });
  }, { preconnect: fetch.preconnect }));
  const client = new Client("", "private-key");
  const controller = new AbortController();
  for (const limit of [undefined, 8, 128]) {
    const request_limits = limit === undefined ? undefined : { input_bytes: 65536, batch: 1, output_tokens: limit };
    expect(await client.testChat({ id: "one", request_limits }, "  preserve this prompt  ", controller.signal)).toBe("fixture");
  }
  expect(calls.map((call) => JSON.parse(String(call.body)).max_tokens)).toEqual([1024, 8, 128]);
  for (const call of calls) {
    expect(JSON.parse(String(call.body)).messages).toEqual([{ role: "user", content: "  preserve this prompt  " }]);
    expect(call.signal).toBe(controller.signal);
    expect(call.body).not.toContain("private-key");
  }
});

test("malformed chat content becomes a static compatibility error instead of rendered object data", async () => {
  fetchSpy = spyOn(globalThis, "fetch").mockResolvedValue(Response.json({ choices: [{ message: { content: { private: "PRIVATE_UPSTREAM_MARKER" } } }] }));
  await expect(new Client("", "").testChat({ id: "one" }, "temporary")).rejects.toMatchObject({ code: "invalid_chat_response", status: 200 });
  try { await new Client("", "").testChat({ id: "one" }, "temporary"); } catch (error) { expect(String(error)).not.toContain("PRIVATE_UPSTREAM_MARKER"); }
});

test("a streamed chat keeps the context numbers of its final chunk", async () => {
  const events = [
    `data: ${JSON.stringify({ choices: [{ index: 0, delta: { content: "Hi" }, finish_reason: null }] })}\n\n`,
    `data: ${JSON.stringify({ choices: [{ index: 0, delta: {}, finish_reason: "stop" }], usage: { completion_tokens: 1 }, juiced_context: { capacity_tokens: 4096, prompt_tokens: 12, cached_tokens: 8, evaluated_tokens: 4, generated_tokens: 1 } })}\n\n`,
    "data: [DONE]\n\n",
  ].join("");
  fetchSpy = spyOn(globalThis, "fetch").mockResolvedValue(new Response(events, { headers: { "content-type": "text/event-stream" } }));
  const final = await new Client("", "").streamChat("one", [{ role: "user", content: "hello" }], 16, () => {});
  expect(final.content).toBe("Hi");
  expect(final.context).toEqual({ capacity_tokens: 4096, prompt_tokens: 12, cached_tokens: 8, evaluated_tokens: 4, generated_tokens: 1 });
});

test("a chosen thinking level is sent and offered only when there is a choice", async () => {
  const bodies: Record<string, unknown>[] = [];
  fetchSpy = spyOn(globalThis, "fetch").mockImplementation(Object.assign(async (_: Parameters<typeof fetch>[0], options?: Parameters<typeof fetch>[1]) => {
    bodies.push(JSON.parse(String(options?.body)));
    return new Response("data: [DONE]\n\n", { headers: { "content-type": "text/event-stream" } });
  }, { preconnect: fetch.preconnect }));
  const client = new Client("", "");
  await client.streamChat("one", [], 16, () => {}, undefined, undefined, "xhigh");
  await client.streamChat("one", [], 16, () => {});
  expect(bodies[0].reasoning_effort).toBe("xhigh");
  expect(bodies[1]).not.toHaveProperty("reasoning_effort");
  expect(effortLevels({ thinking: { effort_levels: ["low", "high"] } })).toEqual(["low", "high"]);
  expect(effortLevels({ thinking: { effort_levels: ["low"] } })).toEqual([]);
  expect(effortLevels({ thinking: { effort_levels: null } })).toEqual([]);
  expect(effortLevels({})).toEqual([]);
});

test("a thinking reply gets a larger default and no service limit means no ceiling", () => {
  expect(chatTestTokenLimit({})).toBe(1024);
  expect(chatTestTokenLimit({}, true)).toBe(8192);
  expect(chatTestTokenLimit({ request_limits: { input_bytes: 1, batch: 1, output_tokens: 2048 } }, true)).toBe(2048);
  expect(chatTokenCeiling({})).toBeNull();
  expect(chatTokenCeiling({ request_limits: { input_bytes: 1, batch: 1, output_tokens: 2048 } })).toBe(2048);
});

test("a reply cut at the token limit says why instead of looking empty", () => {
  expect(replyLimitNote({ content: "", reasoning: "planning", finish: "length" }, 1024)).toBe("Thinking used the whole 1,024-token limit before an answer. Raise Max reply or turn Thinking off.");
  expect(replyLimitNote({ content: "def main", reasoning: "", finish: "length" }, 1024)).toContain("stopped at the 1,024-token limit");
  expect(replyLimitNote({ content: "", reasoning: "", finish: "length" }, 16)).toBe("The reply stopped at the 16-token limit before any text.");
  expect(replyLimitNote({ content: "done", reasoning: "", finish: "stop" }, 1024)).toBeNull();
});
