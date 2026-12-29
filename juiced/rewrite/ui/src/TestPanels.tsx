import { useEffect, useRef, useState } from "react";
import { chatTestTokenLimit, replyLimitNote, type Client } from "./api";
import { bytes, eligible, offers, type Model } from "./domain";
import { Button, Empty } from "./ui";
import { ModelSelect } from "./ModelSelect";
import { AssistantBody, Composer, thinkingClock, useAttachments } from "./ChatParts";
import { withImages } from "./chatImages";
import { contextSummary, type ResponseContext } from "./performance";

type Vector = { values: number[]; norm: number };
const cosine = (left: Vector, right: Vector) => left.values.reduce((sum, value, index) => sum + value * (right.values[index] ?? 0), 0) / (left.norm * right.norm || 1);

export function EmbeddingsTest({ model: selected, client, online }: { model: Model; client: Client; online: boolean }) {
  const [text, setText] = useState("");
  const [vectors, setVectors] = useState<Vector[] | null>(null);
  const [inputs, setInputs] = useState<string[]>([]);
  const [elapsed, setElapsed] = useState<number | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  async function run() {
    const lines = text.split("\n").map((line) => line.trim()).filter(Boolean).slice(0, 16);
    if (lines.length === 0) return;
    setBusy(true); setError(""); setVectors(null);
    const started = performance.now();
    try {
      const response = await client.request<{ data?: { embedding?: number[] }[] }>("embeddings", { model: selected.id, input: lines });
      const data = (response.data ?? []).map((item) => { const values = Array.isArray(item.embedding) ? item.embedding.filter((value) => typeof value === "number") : []; return { values, norm: Math.hypot(...values) }; });
      if (data.length !== lines.length || data.some((item) => item.values.length === 0)) throw new Error("The model returned an unexpected embedding response.");
      setVectors(data); setInputs(lines); setElapsed(performance.now() - started);
    } catch (failure) { setError(failure instanceof Error ? failure.message : "The request failed."); }
    finally { setBusy(false); }
  }
  return <section className="test-panel" aria-label="Embeddings test">
    <label htmlFor="embedding-input">Texts, one per line</label>
    <textarea id="embedding-input" rows={5} value={text} placeholder={"A cat sits on the mat\nA kitten rests on a rug\nStock prices fell today"} onChange={(event) => setText(event.target.value)} />
    <div className="action-row"><Button variant="primary" disabled={!text.trim() || busy || !online} onClick={() => void run()}>{busy ? "Embedding…" : "Embed"}</Button>{vectors && <span className="muted">{vectors.length} vectors · {vectors[0]!.values.length} dimensions · {Math.round(elapsed ?? 0)} ms</span>}</div>
    {error && <p className="inline-error" role="alert">{error}</p>}
    {vectors && vectors.length > 1 && <div className="similarity" role="table" aria-label="Cosine similarity">
      <div role="row" className="similarity-row"><span role="columnheader" />{inputs.map((_, index) => <span role="columnheader" key={index}>{index + 1}</span>)}</div>
      {vectors.map((left, row) => <div role="row" className="similarity-row" key={row}><span role="rowheader" title={inputs[row]}>{row + 1}. {inputs[row]}</span>{vectors.map((right, column) => { const value = cosine(left, right); return <span role="cell" key={column} style={{ background: `rgba(140, 172, 241, ${Math.max(0, value) * 0.45})` }}>{value.toFixed(2)}</span>; })}</div>)}
    </div>}
    {vectors && <ul className="vector-preview">{vectors.map((vector, index) => <li key={index}><span className="muted">{index + 1}.</span> <code>[{vector.values.slice(0, 6).map((value) => value.toFixed(4)).join(", ")}, …]</code></li>)}</ul>}
  </section>;
}

type Panel = { model: Model; client: Client; online: boolean };
const failure = (error: unknown) => error instanceof Error ? error.message : "The request failed.";

export function RerankTest({ model, client, online }: Panel) {
  const [query, setQuery] = useState("");
  const [text, setText] = useState("");
  const [ranked, setRanked] = useState<{ text: string; score: number }[] | null>(null);
  const [elapsed, setElapsed] = useState(0);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const documents = text.split("\n").map((line) => line.trim()).filter(Boolean).slice(0, 32);
  async function run() {
    setBusy(true); setError(""); setRanked(null);
    const started = performance.now();
    try {
      const response = await client.request<{ results?: { index?: unknown; relevance_score?: unknown }[] }>("rerank", { model: model.id, query: query.trim(), documents });
      const results = (response.results ?? []).flatMap((item) => typeof item.index === "number" && typeof item.relevance_score === "number" && documents[item.index] !== undefined ? [{ text: documents[item.index]!, score: item.relevance_score }] : []);
      if (results.length !== documents.length) throw new Error("The model returned an unexpected rerank response.");
      setRanked(results.sort((left, right) => right.score - left.score)); setElapsed(performance.now() - started);
    } catch (caught) { setError(failure(caught)); }
    finally { setBusy(false); }
  }
  return <section className="test-panel" aria-label="Rerank test">
    <label htmlFor="rerank-query">Query</label>
    <input id="rerank-query" value={query} placeholder="How do cats sleep?" onChange={(event) => setQuery(event.target.value)} />
    <label htmlFor="rerank-documents">Documents, one per line</label>
    <textarea id="rerank-documents" rows={5} value={text} placeholder={"Cats nap through most of the day\nStock prices fell today\nA kitten rests on a rug"} onChange={(event) => setText(event.target.value)} />
    <div className="action-row"><Button variant="primary" disabled={!query.trim() || documents.length === 0 || busy || !online} onClick={() => void run()}>{busy ? "Ranking…" : "Rank"}</Button>{ranked && <span className="muted">{ranked.length} documents · {Math.round(elapsed)} ms</span>}</div>
    {error && <p className="inline-error" role="alert">{error}</p>}
    {ranked && <ol className="score-list" aria-label="Ranked documents">{ranked.map((item, index) => <li key={index}><span>{item.text}</span><code>{item.score.toFixed(3)}</code></li>)}</ol>}
  </section>;
}

export function ClassifyTest({ model, client, online }: Panel) {
  const [text, setText] = useState("");
  const [labels, setLabels] = useState<[string, number][] | null>(null);
  const [elapsed, setElapsed] = useState(0);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  async function run() {
    setBusy(true); setError(""); setLabels(null);
    const started = performance.now();
    try {
      const response = await client.request<{ labels?: Record<string, unknown> }>("classify", { model: model.id, input: text.trim() });
      const scores = Object.entries(response.labels ?? {}).filter((entry): entry is [string, number] => typeof entry[1] === "number");
      if (scores.length === 0) throw new Error("The model returned no label scores.");
      setLabels(scores.sort((left, right) => right[1] - left[1]).slice(0, 20)); setElapsed(performance.now() - started);
    } catch (caught) { setError(failure(caught)); }
    finally { setBusy(false); }
  }
  return <section className="test-panel" aria-label="Classify test">
    <label htmlFor="classify-input">Text</label>
    <textarea id="classify-input" rows={4} value={text} placeholder="Your parcel is waiting, confirm your card" onChange={(event) => setText(event.target.value)} />
    <div className="action-row"><Button variant="primary" disabled={!text.trim() || busy || !online} onClick={() => void run()}>{busy ? "Classifying…" : "Classify"}</Button>{labels && <span className="muted">{Math.round(elapsed)} ms</span>}</div>
    {error && <p className="inline-error" role="alert">{error}</p>}
    {labels && <ol className="score-list" aria-label="Label scores">{labels.map(([label, score]) => <li key={label}><span>{label}</span><code>{score.toFixed(3)}</code></li>)}</ol>}
  </section>;
}

type Column = { model: string; content: string; reasoning: string; since?: number; thoughtMs?: number; tokens: number | null; rate: number | null; context?: ResponseContext | null; firstToken: number | null; total: number | null; error: string; note?: string | null; streaming: boolean };

export function CompareTest({ models, client, online }: { models: Model[]; client: Client; online: boolean }) {
  const ready = models.filter((model) => eligible(model) && offers(model, "chat")).sort((left, right) => Number(right.loaded) - Number(left.loaded) || left.id.localeCompare(right.id));
  const [picked, setPicked] = useState<string[]>(() => ready.slice(0, 2).map((model) => model.id));
  const [prompt, setPrompt] = useState("");
  const [columns, setColumns] = useState<Column[]>([]);
  const controllers = useRef<AbortController[]>([]);
  useEffect(() => () => controllers.current.forEach((controller) => controller.abort()), [client]);
  const busy = columns.some((column) => column.streaming);
  const chosen = picked.filter((id, index) => id && picked.indexOf(id) === index).map((id) => ready.find((model) => model.id === id)).filter((model): model is Model => !!model);
  const vision = chosen.length >= 2 && chosen.every((model) => model.vision === true);
  const attachments = useAttachments(vision);
  async function run() {
    if (busy || chosen.length < 2 || (!prompt.trim() && attachments.list.length === 0)) return;
    controllers.current = chosen.map(() => new AbortController());
    setColumns(chosen.map((model) => ({ model: model.id, content: "", reasoning: "", tokens: null, rate: null, firstToken: null, total: null, error: "", streaming: true })));
    const messages = [{ role: "user", content: withImages(prompt.trim(), attachments.list) }];
    await Promise.all(chosen.map(async (model, index) => {
      const started = performance.now();
      const clock = thinkingClock();
      const update = (patch: Partial<Column>) => setColumns((current) => current.map((column, at) => at === index ? { ...column, ...patch } : column));
      let first: number | null = null;
      try {
        const limit = chatTestTokenLimit(model, true);
        const final = await client.streamChat(model.id, messages, limit, (state) => { if (first === null && (state.content || state.reasoning)) { first = performance.now() - started; update({ firstToken: first }); } update({ content: state.content, reasoning: state.reasoning, ...clock.observe(state.reasoning, !!state.content) }); }, controllers.current[index]!.signal);
        update({ content: final.content, note: replyLimitNote(final, limit), reasoning: final.reasoning, thoughtMs: clock.finish(), tokens: final.outputTokens, rate: final.decodeRate, context: final.context, total: performance.now() - started, streaming: false });
      } catch (failure) { update({ streaming: false, thoughtMs: clock.finish(), error: controllers.current[index]?.signal.aborted ? "Stopped." : failure instanceof Error ? failure.message : "The request failed." }); }
    }));
  }
  if (ready.length < 2) return <Empty title="Add another chat model to compare">Compare needs at least two chat models that are Hot or On demand.</Empty>;
  return <section className="test-panel compare" aria-label="Compare models">
    <div className="toolbar compare-pickers">{[0, 1, 2].slice(0, Math.min(3, ready.length)).map((slot) => <ModelSelect key={slot} aria-label={`Model ${slot + 1}`} models={ready} value={picked[slot] ?? ""} disabled={busy} leading={slot < 2 ? [] : [["", "No third model"]]} onChange={(id) => setPicked((current) => { const next = [...current]; next[slot] = id; return next; })} />)}</div>
    {chosen.some((model) => !model.loaded) && <p className="field-help">Loads {chosen.filter((model) => !model.loaded).map((model) => `${model.id}${model.resident_bytes ? ` (${bytes(model.resident_bytes)})` : ""}`).join(" and ")} first.</p>}
    <Composer label="Prompt" placeholder={vision ? "Ask all selected models, or add images" : "Ask all selected models the same thing"} value={prompt} onChange={setPrompt} onSubmit={() => void run()} busy={busy} onStop={() => controllers.current.forEach((controller) => controller.abort())} canSend={(!!prompt.trim() || attachments.list.length > 0) && online && new Set(picked.filter(Boolean)).size >= 2} attachments={attachments} vision={vision} submitLabel="Compare" />
    {columns.length > 0 && <div className="compare-grid" style={{ gridTemplateColumns: `repeat(${columns.length}, minmax(0, 1fr))` }}>{columns.map((column) => <article className="panel compare-column" key={column.model} aria-label={column.model}>
      <header className="panel-head"><h3 className="break-word">{column.model}</h3></header>
      <dl className="compare-stats"><div><dt>Total</dt><dd>{column.total === null ? "—" : `${(column.total / 1000).toFixed(1)} s`}</dd></div><div><dt>First token</dt><dd>{column.firstToken === null ? "—" : `${Math.round(column.firstToken)} ms`}</dd></div><div><dt>Speed</dt><dd>{column.rate ? `${Math.round(column.rate)} tok/s` : "—"}</dd></div></dl>
      {column.context && <p className="compare-context">{contextSummary(column.context)}</p>}
      {column.note && <p className="inline-warning">{column.note}</p>}
      {column.error && <p className="inline-error" role="alert">{column.error}</p>}
      {!column.error && <div className="compare-text"><AssistantBody text={column.content} reasoning={column.reasoning} streaming={column.streaming} since={column.since} thoughtMs={column.thoughtMs} empty="Waiting…" /></div>}
    </article>)}</div>}
  </section>;
}
