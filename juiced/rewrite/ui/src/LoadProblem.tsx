import { useState } from "react";
import type { Client } from "./api";
import { bytes, type EngineSupport, type Model } from "./domain";
import { checkEngineUpdates, installEngine, type EngineJob } from "./engines";
import type { Mutate } from "./Models";
import { notify } from "./toast";
import { Button } from "./ui";

/** A release tag without its engine prefix: `llama.cpp-b13146` reads as `b13146`. */
export function versionLabel(engine: string, tag: string): string {
  return tag.startsWith(`${engine}-`) ? tag.slice(engine.length + 1) : tag;
}

/** Shown where a model's load error is: why its engine build refused it, and what to do. */
export function EngineSupportNotice({ model, support, client, online, busy, mutate, onChanged, onOpenEngine }: { model: Model; support: EngineSupport; client: Client; online: boolean; busy: boolean; mutate: Mutate; onChanged?: () => void | Promise<void>; onOpenEngine?: (engine: string) => void }) {
  const [job, setJob] = useState<EngineJob | null>(null);
  const [working, setWorking] = useState(false);
  const label = (tag: string) => versionLabel(support.engine, tag);
  const update = support.update;
  const progress = job?.total_bytes ? ` ${Math.round(job.downloaded_bytes / job.total_bytes * 100)}%` : "…";
  async function install() {
    if (!update || !support.backend) return;
    setWorking(true);
    try {
      await installEngine(client, support.engine, support.backend, setJob, undefined, update.tag);
      notify(`Updated ${support.display} to ${label(update.tag)}. Load ${model.id} again.`);
      await onChanged?.();
    } catch (error) { notify(error instanceof Error ? error.message : "The engine update didn't finish.", "error"); }
    finally { setWorking(false); setJob(null); }
  }
  async function check() {
    setWorking(true);
    try { await checkEngineUpdates(client); await onChanged?.(); }
    catch (error) { notify(error instanceof Error ? error.message : "The update check failed.", "error"); }
    finally { setWorking(false); }
  }
  const tested = support.tested_tag && update && !update.tested ? <> Juiced was tested with {label(support.tested_tag)}.</> : null;
  return <div className="load-problem" role="alert">
    <p className="inline-error">{support.message}</p>
    {update && <p className="field-help">{update.tested ? `${label(update.tag)} is the build Juiced was tested with.` : `${label(update.tag)} is the newest published build.`}{tested}</p>}
    {!update && support.updates_checked && support.alternatives.length > 0 && <p className="field-help">To use {support.alternatives.length === 1 ? "it" : "one of them"}, {support.alternatives.some((other) => !other.installed) ? "install it under Engines, then " : ""}add this model again with that engine.</p>}
    <div className="action-row wrap">
      {update && support.backend && <Button variant="primary" disabled={!online || busy || working} onClick={() => void install()}>{working ? `Updating${progress}` : `Update ${support.display} to ${label(update.tag)}`}</Button>}
      {!update && !support.updates_checked && <Button disabled={!online || working} onClick={() => void check()}>Check for updates</Button>}
      {!update && support.updates_checked && onOpenEngine && support.alternatives.map((other) => <Button key={other.engine} disabled={working} onClick={() => onOpenEngine(other.engine)}>Open {other.display}</Button>)}
      <Button variant="ghost" disabled={!online || busy || working || model.loaded} onClick={() => void mutate("load", { model: model.id, load_anyway: true }, `Loaded ${model.id}.`)}>Try anyway</Button>
    </div>
    {support.log_line && <details className="load-problem-log"><summary>Engine log</summary><code>{support.log_line}</code></details>}
  </div>;
}

/** A refusal over Juiced's memory estimate, which the operator may overrule for this load. */
export function MemoryRefusal({ model, online, busy, mutate, message }: { model: Model; online: boolean; busy: boolean; mutate: Mutate; message: string }) {
  return <div className="load-problem" role="alert">
    <p className="inline-error">{message}</p>
    <div className="action-row wrap">
      <Button disabled={!online || busy || model.loaded} onClick={() => void mutate("load", { model: model.id, load_anyway: true }, `Loaded ${model.id} past the memory estimate.`)}>Load anyway</Button>
      <span className="field-help">The estimate can be wrong, but past it the system may swap or the engine may fail.</span>
    </div>
  </div>;
}

/** What a load forced past a prediction carries while it runs. */
export function forcedNote(model: Model): string | null {
  const forced = model.forced_load;
  if (!forced) return null;
  const parts = forced.reasons.map((reason) => reason === "memory_estimate"
    ? `past the memory estimate (${bytes(forced.reservation_bytes)} needed, ${bytes(forced.free_bytes)} free)`
    : "although this engine build refused the model before");
  return `Loaded anyway, ${parts.join(" and ")}.`;
}
