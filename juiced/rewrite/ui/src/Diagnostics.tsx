import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import type { Client } from "./api";
import { Sparkline } from "./charts";
import { bytes, type Model, type RequestRecord, type Snapshot } from "./domain";
import { memorySize, parseLogPage, percent, rate, type LogLine, type StatsPoint, type SystemStats } from "./live";
import { clock, count, failed, filledNote, formatMs, modelPerformance, outcomeText, promptNote, recordContext, sender, timing } from "./performance";
import { Badge, Button, Empty, HelpTip, Switch } from "./ui";
import { ModelSelect } from "./ModelSelect";

type Tab = "performance" | "requests" | "logs";
type Props = { client: Client; snapshot: Snapshot; stats: SystemStats | null; history: StatsPoint[]; tab: Tab };

export function Diagnostics({ client, snapshot, stats, history, tab }: Props) {
  return <>
    {tab === "performance" && <Performance snapshot={snapshot} stats={stats} history={history} />}
    {tab === "requests" && <Requests client={client} snapshot={snapshot} />}
    {tab === "logs" && <Logs client={client} models={snapshot.models} />}
  </>;
}

function Performance({ snapshot, stats, history }: { snapshot: Snapshot; stats: SystemStats | null; history: StatsPoint[] }) {
  const gpu = stats?.gpus[0];
  const resources = snapshot.resources;
  const models = modelPerformance(snapshot.requests);
  const charts = [
    ["CPU", percent(stats?.cpu_percent), history.map((point) => point.cpu)],
    ["Memory", `${memorySize(stats?.memory?.used_bytes)} / ${memorySize(stats?.memory?.total_bytes)}`, history.map((point) => point.memory)],
    ["GPU", gpu ? percent(gpu.gpu_percent) : "No GPU", history.map((point) => point.gpu)],
    ["GPU memory", gpu ? `${memorySize(gpu.memory_used_bytes)} / ${memorySize(gpu.memory_total_bytes)}` : "No GPU", history.map((point) => point.vram)],
  ] as const;
  const cache = resources.cache_control_memory, runtime = resources.runtime_control_memory;
  return <div className="performance">
    <section className="panel" aria-label="Model performance">
      <header className="panel-head"><h2>By model</h2><span className="muted">{snapshot.requests.length ? `Last ${snapshot.requests.length} ${snapshot.requests.length === 1 ? "request" : "requests"}` : ""}</span></header>
      {models.length === 0 ? <p className="muted panel-empty">Send a request to see timings.</p> : <div className="data-table stacked perf-table" role="table" aria-label="Model performance">
        <div role="row" className="data-head">
          <span role="columnheader">Model</span><span role="columnheader" className="numeric">Requests</span><span role="columnheader" className="numeric">Typical time</span>
          <span role="columnheader" className="numeric">Prompt time <HelpTip label="Prompt time">Median time spent reading the prompt. Reused: the engine still had the conversation, or restored it, and read only the new part. Full: it read the whole prompt.</HelpTip></span>
          <span role="columnheader" className="numeric">Cached</span><span role="columnheader" className="numeric">Speed</span><span role="columnheader">Generate trend</span>
        </div>
        {models.map((model) => <div role="row" className="data-row" key={model.model}>
          <span role="cell" className="break-word">{model.model}</span>
          <span role="cell" className="numeric" data-label="Requests">{model.count}{model.failed > 0 && <span className="cell-note tone-bad">{model.failed} failed</span>}</span>
          <span role="cell" className="numeric" data-label="Typical time">{formatMs(model.medianMs)}</span>
          <span role="cell" className={`numeric ${model.reusedPromptMs == null && model.fullPromptMs == null ? "no-data" : ""}`} data-label="Prompt time">{model.reusedPromptMs == null && model.fullPromptMs == null ? "—" : <>{model.reusedPromptMs != null && <span>{formatMs(model.reusedPromptMs)} reused</span>}{model.fullPromptMs != null && <span className="cell-note">{formatMs(model.fullPromptMs)} full</span>}</>}</span>
          <span role="cell" className={`numeric ${model.cachedShare == null ? "no-data" : ""}`} data-label="Cached">{model.cachedShare == null ? "—" : `${Math.round(model.cachedShare * 100)}%`}</span>
          <span role="cell" className={`numeric ${model.decodeRate == null ? "no-data" : ""}`} data-label="Speed">{model.decodeRate == null ? "—" : <>{rate(model.decodeRate)}{model.promptRate != null && <span className="cell-note">prompt {rate(model.promptRate)}</span>}</>}</span>
          <span role="cell" className={`trend-cell ${model.decodeTrend.length > 1 ? "" : "no-data"}`} data-label="Generate trend">{model.decodeTrend.length > 1 ? <Sparkline values={model.decodeTrend} max={0} height={28} label={`Generate speed over recent requests for ${model.model}`} /> : null}</span>
        </div>)}
      </div>}
    </section>
    <div className="stat-grid" aria-label="Resource history">{charts.map(([label, value, series]) => <article className="chart-card" key={label} aria-label={label}><div className="stat-head"><span>{label}</span><strong>{value}</strong></div><Sparkline values={[...series]} height={72} label={`${label} over the last two minutes`} /></article>)}</div>
    {(cache?.state === "accounted" || runtime?.state === "accounted") && <section className="panel" aria-label="Control memory">
      <header className="panel-head"><h2>Control memory</h2></header>
      <dl className="fact-grid">
        {cache?.state === "accounted" && <><div><dt>Cache metadata</dt><dd>{bytes(cache.metadata_bytes)}</dd></div><div><dt>Cache work</dt><dd>{bytes(cache.scratch_bytes)}</dd></div></>}
        {runtime?.state === "accounted" && <><div><dt>Runtime metadata</dt><dd>{bytes(runtime.metadata_bytes)}</dd></div><div><dt>Runtime bindings</dt><dd>{bytes(runtime.binding_bytes)}</dd></div><div><dt>Runtime work</dt><dd>{bytes(runtime.scratch_bytes)}</dd></div></>}
      </dl>
    </section>}
  </div>;
}

const segments = [["queue", "Queue"], ["prompt", "Prompt"], ["generate", "Generate"], ["other", "Other"]] as const;

function TimingBar({ request, longest }: { request: RequestRecord; longest: number }) {
  const parts = timing(request);
  const detail = segments.filter(([key]) => parts[key] >= 1).map(([key, label]) => `${label} ${formatMs(parts[key])}`).join(" · ");
  return <span className="timing" title={detail}>
    <span className="timing-track"><span className="timing-bar" role="img" aria-label={detail || formatMs(parts.total)} style={{ width: `${Math.max(2, parts.total / longest * 100)}%` }}>
      {segments.map(([key]) => parts[key] / Math.max(1, parts.total) >= 0.005 && <span key={key} className={`segment ${key}`} style={{ flexGrow: parts[key], flexBasis: 0 }} />)}
    </span></span>
    <span className="timing-total">{formatMs(parts.total)}</span>
  </span>;
}

type Captured = { request: CapturedPart; response: CapturedPart };
type CapturedPart = { text: string | null; bytes: number; truncated: boolean; assembled: boolean; content_type?: string };

function CapturePart({ label, part }: { label: string; part: CapturedPart }) {
  const note = [part.assembled ? "streamed text" : null, part.truncated ? `first 64 KiB of ${bytes(part.bytes)}` : null].filter(Boolean).join(" · ");
  return <div className="capture-part">
    <h3>{label}{note && <span className="muted"> · {note}</span>}</h3>
    {part.text == null ? <p className="muted">{part.content_type ?? "Binary"} body, {bytes(part.bytes)}. Not captured.</p> : <pre>{part.text || "Empty"}</pre>}
  </div>;
}

function CaptureView({ client, id }: { client: Client; id: number }) {
  const [state, setState] = useState<Captured | string | null>(null);
  useEffect(() => {
    const controller = new AbortController();
    client.request(`juiced/requests/${id}/capture`, undefined, controller.signal)
      .then((value) => setState(value as Captured))
      .catch((failure) => { if (!controller.signal.aborted) setState(failure instanceof Error ? failure.message : "The capture is unavailable."); });
    return () => controller.abort();
  }, [client, id]);
  if (state == null) return <p className="muted">Loading…</p>;
  if (typeof state === "string") return <p className="inline-error" role="alert">{state}</p>;
  return <><CapturePart label="Request" part={state.request} /><CapturePart label="Response" part={state.response} /></>;
}

function CaptureSwitch({ client }: { client: Client }) {
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    const controller = new AbortController();
    client.request("juiced/requests/capture", undefined, controller.signal)
      .then((value) => setEnabled((value as { enabled?: unknown }).enabled === true))
      .catch(() => { if (!controller.signal.aborted) setEnabled(null); });
    return () => controller.abort();
  }, [client]);
  if (enabled == null) return null;
  const change = (next: boolean) => {
    setError("");
    client.request("juiced/requests/capture", { enabled: next })
      .then((value) => setEnabled((value as { enabled?: unknown }).enabled === true))
      .catch((failure) => setError(failure instanceof Error ? failure.message : "Capture could not be changed."));
  };
  return <>
    <Switch checked={enabled} label="Capture bodies" onChange={change}>Capture bodies</Switch>
    <HelpTip label="Capture bodies">Keeps the request and reply of the last 20 requests, up to 64 KiB each, in memory for operators. Turning it off or restarting Juiced clears them. Never saved to disk or logs.</HelpTip>
    {enabled && <span className="tone-warning capture-note">Prompts and replies are kept in memory.</span>}
    {error && <span className="inline-error" role="alert">{error}</span>}
  </>;
}

function Requests({ client, snapshot }: { client: Client; snapshot: Snapshot }) {
  const [open, setOpen] = useState<number | null>(null);
  const now = Date.now();
  const longest = Math.max(1, ...snapshot.requests.map((request) => request.elapsed_ms));
  return <div className="requests">
    <div className="timing-legend" aria-label="Time breakdown">
      {segments.map(([key, label]) => <span key={key}><span className={`swatch ${key}`} />{label}</span>)}
      <HelpTip label="Time breakdown">Prompt and Generate come from the engine's own token rates. Other covers restoring a saved conversation, audio work and network time.</HelpTip>
      <span className="capture-controls"><CaptureSwitch client={client} /></span>
    </div>
    {snapshot.requests.length === 0 ? <Empty title="No requests yet">Requests from apps and tests show here. Prompts and replies are not kept unless capture is on.</Empty> : <div className="data-table stacked requests-table" role="table" aria-label="Recent requests">
      <div role="row" className="data-head"><span role="columnheader">Time</span><span role="columnheader">Model</span><span role="columnheader">Outcome</span><span role="columnheader" className="numeric">Prompt</span><span role="columnheader" className="numeric">Output</span><span role="columnheader" className="numeric">Speed</span><span role="columnheader">Duration</span></div>
      {snapshot.requests.map((request) => {
        const note = promptNote(request);
        const context = recordContext(request);
        const from = sender(request);
        const added = filledNote(request);
        const expanded = open === request.id;
        return <Fragment key={request.id}><div role="row" className="data-row">
          <span role="cell" className="muted request-time">{request.completed_at_ms ? clock(request.completed_at_ms, now) : "—"}</span>
          <span role="cell" className="request-model"><span className="break-word">{request.model}</span><span className="cell-note"><code>{request.operation}</code>{from && ` · ${from}`}</span>{added && <span className="cell-note">{added}</span>}{request.captured && <button type="button" className="link-button" aria-expanded={expanded} onClick={() => setOpen(expanded ? null : request.id)}>{expanded ? "Hide bodies" : "Bodies"}</button>}</span>
          <span role="cell"><Badge tone={failed(request) ? "bad" : request.outcome === "cancelled" ? "quiet" : "good"}>{outcomeText(request)}</Badge></span>
          <span role="cell" className={`numeric ${request.input_tokens == null ? "no-data" : ""}`} data-label="Prompt">{count(request.input_tokens)}{note && <span className="cell-note">{note}</span>}{context && <span className="cell-note">{context}</span>}</span>
          <span role="cell" className={`numeric ${request.output_tokens == null ? "no-data" : ""}`} data-label="Output">{count(request.output_tokens)}</span>
          <span role="cell" className={`numeric ${request.decode_tokens_per_second == null && request.prompt_tokens_per_second == null ? "no-data" : ""}`} data-label="Speed">{rate(request.decode_tokens_per_second)}{request.prompt_tokens_per_second != null && <span className="cell-note">prompt {rate(request.prompt_tokens_per_second)}</span>}</span>
          <span role="cell" className="timing-cell"><TimingBar request={request} longest={longest} /></span>
        </div>
        {expanded && <div role="row" className="capture-row" aria-label={`Captured bodies for request ${request.id}`}><span role="cell"><CaptureView client={client} id={request.id} /></span></div>}
        </Fragment>;
      })}
    </div>}
  </div>;
}

const MAX_LINES = 2000;
/** Keeps the end of a long model name, where quant and variant names differ. */
export function tailName(name: string, limit = 22): string {
  return name.length <= limit ? name : `…${name.slice(name.length - limit + 1)}`;
}

/** llama.cpp prefixes its own uptime clock; the row already shows the time. */
export function logText(text: string): string {
  return text.replace(/^\d+\.\d{2}\.\d{3}\.\d{3} /, "");
}

function Logs({ client, models }: { client: Client; models: Model[] }) {
  const [lines, setLines] = useState<LogLine[]>([]);
  const [source, setSource] = useState("");
  const [level, setLevel] = useState<"all" | "warning" | "error">("all");
  const [query, setQuery] = useState("");
  const [follow, setFollow] = useState(true);
  const [dropped, setDropped] = useState(0);
  const [error, setError] = useState("");
  const cursor = useRef(0);
  const view = useRef<HTMLDivElement>(null);
  useEffect(() => {
    setLines([]); setDropped(0); setError(""); cursor.current = 0;
    const controller = new AbortController();
    let busy = false;
    const poll = async () => {
      if (busy) return;
      busy = true;
      try {
        const params = new URLSearchParams({ after: String(cursor.current), limit: "500" });
        if (source) params.set("source", source);
        const page = parseLogPage(await client.request(`juiced/logs?${params}`, undefined, controller.signal));
        if (controller.signal.aborted) return;
        cursor.current = page.next;
        if (page.dropped) setDropped((count) => count + page.dropped);
        if (page.data.length) setLines((current) => [...current, ...page.data].slice(-MAX_LINES));
        setError("");
      } catch (failure) {
        if (!controller.signal.aborted) setError(failure instanceof Error ? failure.message : "Logs are unavailable.");
      } finally { busy = false; }
    };
    void poll();
    const timer = setInterval(() => void poll(), 1000);
    return () => { controller.abort(); clearInterval(timer); };
  }, [client, source]);
  const visible = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return lines.filter((line) => (level === "all" || line.level === "error" || (level === "warning" && line.level === "warning")) && (!needle || line.text.toLowerCase().includes(needle)));
  }, [lines, level, query]);
  useEffect(() => { if (follow && view.current) view.current.scrollTop = view.current.scrollHeight; }, [visible, follow]);
  const now = Date.now();
  const dated = visible.some((line) => clock(line.timestamp_ms, now).includes(" "));
  return <div className="logs">
    <div className="toolbar">
      <input type="search" aria-label="Search logs" placeholder="Search logs" value={query} onChange={(event) => setQuery(event.target.value)} />
      <ModelSelect aria-label="Log source" models={models} value={source} leading={[["", "All sources"], ["service", "Service"]]} onChange={setSource} />
      <div className="segmented" role="group" aria-label="Log level">{(["all", "warning", "error"] as const).map((value) => <button key={value} aria-pressed={level === value} onClick={() => setLevel(value)}>{value === "all" ? "All" : value === "warning" ? "Warnings" : "Errors"}</button>)}</div>
      <Button variant={follow ? "outline" : "primary"} onClick={() => setFollow(!follow)}>{follow ? "Pause" : "Follow"}</Button>
    </div>
    {error && <p className="inline-error" role="alert">{error}</p>}
    {dropped > 0 && <p className="field-help">Showing the latest lines. Older ones were not kept.</p>}
    <div ref={view} className={`log-view${dated ? " dated" : ""}`} role="log" aria-live="off" aria-label="Log lines" onWheel={() => { if (view.current && view.current.scrollTop + view.current.clientHeight < view.current.scrollHeight - 8) setFollow(false); }}>
      {visible.length === 0 ? <p className="muted log-empty">{lines.length ? "No lines match." : "Waiting for log output…"}</p> : visible.map((line) => <div className={`log-line ${line.level ?? ""}`} key={line.seq}>
        <time>{clock(line.timestamp_ms, now)}</time><span className="log-source" title={line.source}>{tailName(line.source)}</span><span className="log-text">{logText(line.text)}{line.truncated ? " …" : ""}</span>
      </div>)}
    </div>
  </div>;
}
