import { parseSnapshot, type Snapshot, type Model } from "./domain";
import { multipartPayloadBytes } from "./speech";
import { REQUEST_LIMIT_BYTES, requestBytes, tooLarge, type MessageContent } from "./chatImages";
import { readContext, type ResponseContext } from "./performance";

export class ApiError extends Error {
  constructor(message: string, readonly status: number, readonly code: string, readonly body?: unknown) { super(message); }
}

/** The largest reply a chat test may ask for: the model's own output limit. */
export function chatTokenCeiling(model: Pick<Model, "request_limits">): number | null {
  const limit = model.request_limits?.output_tokens;
  return limit !== undefined && Number.isSafeInteger(limit) && limit > 0 ? limit : null;
}

const effortNames: Record<string, string> = { minimal: "Minimal", low: "Low", medium: "Medium", high: "High", xhigh: "Extra high", max: "Max" };
export const effortName = (level: string) => effortNames[level] ?? level;

/** The levels worth offering: a single level leaves nothing to choose. */
export function effortLevels(model: Pick<Model, "thinking">): string[] {
  const levels = model.thinking?.effort_levels;
  return Array.isArray(levels) && levels.length > 1 ? levels : [];
}

/** Thinking spends reply tokens before the answer starts, so a thinking reply gets a larger default. */
export function chatTestTokenLimit(model: Pick<Model, "request_limits">, thinking = false): number {
  const wanted = thinking ? 8192 : 1024;
  const limit = model.request_limits?.output_tokens;
  if (limit === undefined) return wanted;
  if (!Number.isSafeInteger(limit) || limit <= 0) throw new ApiError("The model's test limit is invalid. Refresh service state.", 0, "invalid_model_limits");
  return Math.min(wanted, limit);
}

export class Client {
  constructor(readonly base: string, private readonly key: string) {}
  get keyed(): boolean { return this.key !== ""; }

  async request<T>(path: string, body?: unknown, signal?: AbortSignal, session?: string): Promise<T> {
    return this.exchange(path, body === undefined ? undefined : JSON.stringify(body), body === undefined ? undefined : "application/json", signal, session);
  }

  async testChat(model: Pick<Model, "id" | "request_limits">, prompt: string, signal?: AbortSignal): Promise<string | null> {
    const response = await this.request<{ choices?: unknown }>("chat/completions", { model: model.id, messages: [{ role: "user", content: prompt }], stream: false, max_tokens: chatTestTokenLimit(model) }, signal);
    const choices = response && typeof response === "object" ? response.choices : undefined;
    const content = Array.isArray(choices) ? choices[0]?.message?.content : undefined;
    if (content === null || typeof content === "string") return content;
    throw new ApiError("The worker returned an unsupported chat response. Check the selected service's compatibility.", 200, "invalid_chat_response");
  }

  async streamChat(model: string, messages: { role: string; content: MessageContent }[], maxTokens: number, onUpdate: (update: ChatStreamUpdate) => void, signal?: AbortSignal, thinking?: boolean, effort?: string): Promise<ChatStreamUpdate> {
    const headers: Record<string, string> = { "Content-Type": "application/json", Accept: "text/event-stream" };
    if (this.key) headers.Authorization = `Bearer ${this.key}`;
    const body = { model, messages, stream: true, max_tokens: maxTokens, stream_options: { include_usage: true }, ...(thinking === undefined ? {} : { chat_template_kwargs: { enable_thinking: thinking } }), ...(effort ? { reasoning_effort: effort } : {}) };
    if (requestBytes(body) > REQUEST_LIMIT_BYTES) throw new ApiError(tooLarge, 413, "request_too_large");
    const response = await fetch(`${this.base}/v1/chat/completions`, { method: "POST", headers, signal, cache: "no-store", redirect: "error", body: JSON.stringify(body) });
    if (!response.ok || !response.body) {
      let message = `The request failed (${response.status}).`;
      try { const value = await response.json(); message = value?.error?.message ?? message; } catch { /* Error bodies are optional. */ }
      throw new ApiError(message, response.status, "chat_failed");
    }
    const state: ChatStreamUpdate = { content: "", reasoning: "", done: false, outputTokens: null, decodeRate: null, finish: null };
    const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
    let buffer = "", received = 0;
    try {
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        received += value.length;
        if (received > 4 * 1024 * 1024) throw new ApiError("The reply exceeds the 4 MiB test limit.", 200, "response_limit");
        buffer += value;
        let boundary;
        while ((boundary = buffer.indexOf("\n\n")) >= 0) {
          const event = buffer.slice(0, boundary); buffer = buffer.slice(boundary + 2);
          for (const line of event.split("\n")) {
            if (!line.startsWith("data:")) continue;
            const data = line.slice(5).trim();
            if (data === "[DONE]") { state.done = true; continue; }
            let chunk: any;
            try { chunk = JSON.parse(data); } catch { continue; }
            const delta = chunk?.choices?.[0]?.delta;
            if (typeof delta?.content === "string") state.content += delta.content;
            if (typeof delta?.reasoning_content === "string") state.reasoning += delta.reasoning_content;
            if (typeof chunk?.choices?.[0]?.finish_reason === "string") state.finish = chunk.choices[0].finish_reason;
            if (typeof chunk?.usage?.completion_tokens === "number") state.outputTokens = chunk.usage.completion_tokens;
            if (typeof chunk?.timings?.predicted_per_second === "number") state.decodeRate = chunk.timings.predicted_per_second;
            const context = readContext(chunk?.juiced_context);
            if (context) state.context = context;
          }
          onUpdate({ ...state });
        }
      }
    } finally { reader.releaseLock(); }
    state.done = true;
    return state;
  }

  stream(path: string, body: unknown, signal?: AbortSignal): Promise<Response> {
    const headers: Record<string, string> = { "Content-Type": "application/json", Accept: "text/event-stream" };
    if (this.key) headers.Authorization = `Bearer ${this.key}`;
    return fetch(`${this.base}/v1/${path}`, { method: "POST", headers, signal, cache: "no-store", redirect: "error", body: JSON.stringify(body) });
  }

  /** Reads a file: a POST with `body`, a GET without one. */
  async binary(path: string, body: unknown, signal?: AbortSignal, maximum = 48 * 1024 * 1024): Promise<Blob> {
    const headers: Record<string, string> = body === undefined ? {} : { "Content-Type": "application/json" };
    if (this.key) headers.Authorization = `Bearer ${this.key}`;
    const response = await fetch(`${this.base}/v1/${path}`, { method: body === undefined ? "GET" : "POST", headers, body: body === undefined ? undefined : JSON.stringify(body), signal, cache: "no-store", redirect: "error" });
    if (!response.ok) {
      let value: { error?: { message?: string; code?: string } } | undefined;
      try { value = await response.json(); } catch { /* Error bodies are optional. */ }
      throw new ApiError(value?.error?.message ?? `The request failed (${response.status}).`, response.status, value?.error?.code ?? "request_failed", value);
    }
    const declared = Number(response.headers.get("content-length") ?? 0);
    if (declared > maximum) throw new ApiError("The reply exceeds the test size limit.", response.status, "response_limit");
    const blob = await response.blob();
    if (blob.size > maximum) throw new ApiError("The reply exceeds the test size limit.", response.status, "response_limit");
    return blob;
  }

  async remove<T>(path: string, signal?: AbortSignal): Promise<T> {
    return this.exchange(path, undefined, undefined, signal, undefined, "DELETE");
  }

  async multipart<T>(path: string, body: FormData, signal?: AbortSignal): Promise<T> {
    multipartPayloadBytes(body);
    return this.exchange(path, body, undefined, signal);
  }

  private async exchange<T>(path: string, body: BodyInit | undefined, contentType?: string, signal?: AbortSignal, session?: string, method?: "DELETE"): Promise<T> {
    const headers: Record<string, string> = {};
    if (this.key) headers.Authorization = `Bearer ${this.key}`;
    if (session) headers["X-Juiced-Session"] = session;
    if (contentType) headers["Content-Type"] = contentType;
    const response = await fetch(`${this.base}/v1/${path}`, { method: method ?? (body === undefined ? "GET" : "POST"), headers, body, signal, cache: "no-store", redirect: "error" });
    const maximum = 8 * 1024 * 1024;
    const parts: Uint8Array[] = []; let size = 0;
    if (response.body) {
      const reader = response.body.getReader();
      try {
        while (true) {
          const { done, value } = await reader.read(); if (done) break;
          size += value.byteLength;
          if (size > maximum) { await reader.cancel(); throw new ApiError("The service response exceeds the 8 MiB limit. Retry with a smaller request.", response.status, "response_limit"); }
          parts.push(value);
        }
      } finally { reader.releaseLock(); }
    }
    const bytes = new Uint8Array(size); let offset = 0;
    for (const part of parts) { bytes.set(part, offset); offset += part.byteLength; }
    let value;
    try { value = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes)); }
    catch { throw new ApiError(`The service returned an unreadable response (${response.status}).`, response.status, "invalid_json"); }
    if (!response.ok) throw new ApiError(value?.error?.message ?? `The request failed (${response.status}).`, response.status, value?.error?.code ?? "request_failed", value);
    return value as T;
  }

  upload<T>(path: string, file: Blob, onProgress: (sent: number) => void, signal?: AbortSignal): Promise<T> {
    return new Promise((resolve, reject) => {
      const xhr = new XMLHttpRequest();
      xhr.open("POST", `${this.base}/v1/${path}`);
      if (this.key) xhr.setRequestHeader("Authorization", `Bearer ${this.key}`);
      xhr.setRequestHeader("Content-Type", "application/octet-stream");
      xhr.upload.onprogress = (event) => onProgress(event.loaded);
      const abort = () => xhr.abort();
      signal?.addEventListener("abort", abort, { once: true });
      xhr.onabort = () => reject(new DOMException("Upload cancelled.", "AbortError"));
      xhr.onerror = () => reject(new ApiError("The upload was interrupted. Check the connection and retry.", 0, "upload_network"));
      xhr.onload = () => {
        signal?.removeEventListener("abort", abort);
        let value: any;
        try { value = JSON.parse(xhr.responseText); } catch { return reject(new ApiError(`The service returned an unreadable response (${xhr.status}).`, xhr.status, "invalid_json")); }
        if (xhr.status < 200 || xhr.status >= 300) return reject(new ApiError(value?.error?.message ?? `The upload failed (${xhr.status}).`, xhr.status, value?.error?.code ?? "upload_failed", value));
        resolve(value as T);
      };
      xhr.send(file);
    });
  }

  async snapshot(signal?: AbortSignal): Promise<Snapshot> {
    const [catalog, state, requests] = await Promise.all([
      this.request("juiced/catalog", undefined, signal), this.request("juiced/state", undefined, signal), this.request("juiced/requests", undefined, signal),
    ]);
    return parseSnapshot(catalog, state, requests);
  }
}

export type ChatStreamUpdate = { content: string; reasoning: string; done: boolean; outputTokens: number | null; decodeRate: number | null; finish: string | null; context?: ResponseContext | null };

/** Why a finished reply is short when it ran out of reply tokens, or null when it ended on its own. */
export function replyLimitNote(final: Pick<ChatStreamUpdate, "content" | "reasoning" | "finish">, limit: number): string | null {
  if (final.finish !== "length") return null;
  const tokens = `${limit.toLocaleString()}-token`;
  if (final.content) return `The reply stopped at the ${tokens} limit. Raise Max reply to see the rest.`;
  return final.reasoning ? `Thinking used the whole ${tokens} limit before an answer. Raise Max reply or turn Thinking off.` : `The reply stopped at the ${tokens} limit before any text.`;
}
