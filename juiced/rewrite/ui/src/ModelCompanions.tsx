import { useEffect, useState } from "react";
import type { Client } from "./api";
import { bytes } from "./domain";
import { adapterScale, companionHelp, draftKindNames, drafterStatus, type Companions } from "./companionsData";
import type { Adapter } from "./libraryData";
import { plainError } from "./modelErrors";
import { notify } from "./toast";
import { Button, HelpTip } from "./ui";

const baseName = (name: string) => name.split("/").pop() ?? name;

/** The projector, drafter and adapter attached to an installed model, with the adapter's scale and Detach. */
export function CompanionList({ client, model, companions, disabled, onChanged }: { client: Client; model: string; companions: Companions; disabled: boolean; onChanged: () => Promise<unknown> }) {
  const current = companions.adapter?.scale ?? 1;
  const [scale, setScale] = useState(String(current));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => { setScale(String(current)); }, [current]);
  const path = `models/${encodeURIComponent(model)}/adapter`;
  async function run(action: () => Promise<unknown>, done: string) {
    setBusy(true); setError("");
    try { await action(); notify(done); await onChanged(); }
    catch (failure) { setError(plainError(failure, "The change didn't apply. Retry.")); }
    finally { setBusy(false); }
  }
  const { projector, drafter, adapter } = companions;
  const parsed = adapterScale(scale);
  const drafterNote = drafter ? drafterStatus(drafter) : null;
  return <div className="setting-group companions" role="group" aria-label="Companions">
    <div className="group-title"><span>Companions</span><HelpTip label="Companions"><p>Files that run beside the model. A change applies when the engine next starts.</p>{projector && <p><strong>Vision projector.</strong> {companionHelp.projector}</p>}{drafter && <p><strong>Drafter.</strong> {companionHelp.drafter}</p>}{adapter && <p><strong>Adapter.</strong> {companionHelp.adapter} Scale 1 applies it as trained; lower values weaken it.</p>}</HelpTip></div>
    <ul className="companion-list">
      {projector && <li>
        <div className="companion-head"><strong>Vision projector</strong><span className="muted numeric">{bytes(projector.bytes)}</span></div>
        {!projector.inUse && <p className="field-help">Not used: Image input is off.</p>}
      </li>}
      {drafter && <li>
        <div className="companion-head"><strong>Drafter{drafter.kind ? ` · ${draftKindNames[drafter.kind]}` : ""}</strong><span className="muted numeric">{bytes(drafter.bytes)}</span></div>
        <p className="field-help break-word">{baseName(drafter.name)}</p>
        {drafterNote && <p className={drafter.support === "needs_engine_update" ? "inline-warning" : "field-help"}>{drafterNote}</p>}
      </li>}
      {adapter && <li>
        <div className="companion-head"><strong>Adapter</strong><span className="muted numeric">{bytes(adapter.bytes)}</span></div>
        <p className="field-help break-word">{baseName(adapter.name)}</p>
        {!adapter.inUse && <p className="field-help">Not used: only llama.cpp loads adapters.</p>}
        <form className="companion-actions" aria-label="Adapter" onSubmit={(event) => { event.preventDefault(); if (parsed !== null) void run(() => client.request(path, { scale: parsed }), `The adapter on ${model} now runs at scale ${parsed}.`); }}>
          <label className="field-label" htmlFor="adapter-scale">Scale</label>
          <input id="adapter-scale" className="scale-input" inputMode="decimal" value={scale} disabled={disabled || busy} onChange={(event) => setScale(event.target.value)} aria-invalid={parsed === null} />
          <Button type="submit" disabled={disabled || busy || parsed === null || parsed === current}>Save scale</Button>
          <Button variant="danger" disabled={disabled || busy} onClick={() => void run(() => client.remove(path), `Detached the adapter from ${model}.`)}>Detach</Button>
        </form>
        {parsed === null && <p className="field-help">Use a number from -4 to 4 other than 0.</p>}
      </li>}
    </ul>
    {error && <p className="inline-error" role="alert">{error}</p>}
  </div>;
}

/** Attaches an adapter from a repository to an installed model of its architecture; the service downloads it first. */
export function AdapterAttach({ client, online, repo, adapters, onOpenModel }: { client: Client; online: boolean; repo: string; adapters: Adapter[]; onOpenModel: (id: string) => void }) {
  const [file, setFile] = useState(adapters[0]?.file ?? "");
  const adapter = adapters.find((item) => item.file === file) ?? adapters[0];
  const [target, setTarget] = useState("");
  const [scale, setScale] = useState("1");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [started, setStarted] = useState<string | null>(null);
  if (!adapter) return null;
  const chosen = adapter.targets.includes(target) ? target : adapter.targets[0] ?? "";
  const parsed = adapterScale(scale);
  async function attach() {
    if (!adapter || !chosen || parsed === null) return;
    setBusy(true); setError("");
    try {
      await client.request(`models/${encodeURIComponent(chosen)}/adapter`, { repo, file: adapter.file, ...(parsed !== 1 ? { scale: parsed } : {}) });
      setStarted(chosen);
      notify(`Downloading ${baseName(adapter.file)}. It attaches to ${chosen} when done.`);
    } catch (failure) { setError(plainError(failure, "The adapter wasn't attached. Retry.")); }
    finally { setBusy(false); }
  }
  return <section className="adapter-attach" aria-label="Adapter">
    <div className="group-title"><span>{adapters.length > 1 ? "Adapters" : "Adapter"}</span><HelpTip label="Adapter">{companionHelp.adapter} It attaches to an installed model with the same architecture.</HelpTip></div>
    <dl className="facts">
      {adapters.length > 1 ? <div className="fact-control"><dt>File</dt><dd><select aria-label="Adapter file" value={adapter.file} onChange={(event) => setFile(event.target.value)}>{adapters.map((item) => <option key={item.file} value={item.file}>{item.file} · {bytes(item.bytes)}</option>)}</select></dd></div>
        : <div><dt>File</dt><dd className="break-word">{baseName(adapter.file)} · {bytes(adapter.bytes)}</dd></div>}
      {adapter.adapterType && <div><dt>Type</dt><dd>{adapter.adapterType === "lora" ? "LoRA" : adapter.adapterType}</dd></div>}
      {adapter.architecture && <div><dt>Architecture</dt><dd>{adapter.architecture}</dd></div>}
      {adapter.baseModel && <div><dt>Base model</dt><dd className="break-word">{adapter.baseModel}</dd></div>}
    </dl>
    {started ? <div className="added"><p className="inline-success" role="status">Downloading. It attaches to {started} when done.</p><div className="action-row"><Button onClick={() => onOpenModel(started)}>Open {started}</Button></div></div>
      : adapter.targets.length === 0 ? <p className="field-help">No installed model has the {adapter.architecture ?? "same"} architecture this adapter needs. Install its base model first.</p>
      : <form className="adapter-form" aria-label="Attach adapter" onSubmit={(event) => { event.preventDefault(); void attach(); }}>
        <div className="fact-control"><label className="field-label" htmlFor="adapter-target">Attach to</label>
          <select id="adapter-target" value={chosen} onChange={(event) => setTarget(event.target.value)}>{adapter.targets.map((id) => <option key={id} value={id}>{id}</option>)}</select></div>
        <div className="fact-control"><label className="field-label" htmlFor="adapter-attach-scale">Scale</label>
          <input id="adapter-attach-scale" className="scale-input" inputMode="decimal" value={scale} onChange={(event) => setScale(event.target.value)} aria-invalid={parsed === null} /></div>
        <div className="action-row"><Button type="submit" variant="primary" disabled={!online || busy || parsed === null}>Attach</Button></div>
      </form>}
    {error && <p className="inline-error" role="alert">{error}</p>}
  </section>;
}
