import { useState } from "react";
import { ApiError, type Client } from "./api";
import { backendNames } from "./hardware";
import { cancelInstall, downloadSize, installBusy, latestJobs, moveOutcome, parseJob, updateOutcome, type BackendChip, type Engines } from "./engines";
import { Button, Icon } from "./ui";

type Tone = "success" | "warning" | "error";
type Build = { package: string; backend: string; tag: string | null; models: string[]; rollbackFor: string[]; current: boolean };

/** One engine's builds on this machine, with the actions that manage them. */
export function engineBuilds(engines: Engines, engine: string): Build[] {
  const current = new Set(engines.installable.filter((row) => row.engine === engine && row.installed_package).map((row) => row.installed_package!));
  return engines.installed.filter((entry) => entry.engine === engine).map((entry) => ({ package: entry.package, backend: entry.backend ?? "", tag: entry.tag, models: entry.models.filter(Boolean), rollbackFor: entry.rollbackFor, current: current.has(entry.package) }));
}

/** The installed build a stale build's models should move to: the current pin of the same backend. */
export function moveTarget(builds: Build[], build: Build): Build | null {
  if (build.current || build.models.length === 0) return null;
  return builds.find((other) => other.current && other.backend === build.backend && other.package !== build.package) ?? null;
}

export function EngineDetail({ client, online, engines, engine, chips, onChanged, onInstall, onClose, onOpenModel }: { client: Client; online: boolean; engines: Engines; engine: string; chips: BackendChip[]; onChanged: () => Promise<unknown>; onInstall: (chip: BackendChip) => void; onClose: () => void; onOpenModel?: (id: string) => void }) {
  const meta = engines.descriptors.find((entry) => entry.engine === engine);
  const builds = engineBuilds(engines, engine);
  const [busy, setBusy] = useState("");
  const [confirming, setConfirming] = useState("");
  const [message, setMessage] = useState<{ text: string; tone: Tone } | null>(null);
  const removeButton = (build: string) => `remove-${build}`;
  function keep(build: string) {
    setConfirming("");
    requestAnimationFrame(() => document.getElementById(removeButton(build))?.focus());
  }
  const label = (backend: string) => backendNames[backend] ?? backend;
  async function run(key: string, action: () => Promise<string>) {
    setBusy(key); setMessage(null);
    try { const text = await action(); setMessage(text ? { text, tone: "success" } : null); await onChanged(); }
    catch (failure) { setMessage({ text: failure instanceof ApiError || failure instanceof Error ? failure.message : "The action failed.", tone: "error" }); }
    finally { setBusy(""); }
  }
  const remove = (build: Build) => run(`remove:${build.package}`, async () => {
    setConfirming("");
    const result = await client.request<{ freed_bytes?: number }>("juiced/engines/remove", { engine, backend: build.backend, package: build.package, drop_rollback: build.rollbackFor.length > 0 });
    return `Removed ${meta?.display ?? engine} ${label(build.backend)}${build.tag ? ` ${build.tag}` : ""}${result.freed_bytes ? `, freeing ${downloadSize(result.freed_bytes)}` : ""}.`;
  });
  async function move(from: Build, to: Build) {
    setBusy(`move:${from.package}`); setMessage(null);
    try {
      const reply = await client.request<{ moved?: unknown; skipped?: object[]; restart_failed?: unknown }>("juiced/engines/switch", { from_package: from.package, to_package: to.package });
      const job = parseJob({ moved_models: reply.moved, skipped_models: reply.skipped?.map((entry) => ({ ...entry, code: null })), restart_failed_models: reply.restart_failed });
      const outcome = moveOutcome({ ...job, tag: to.tag ?? "the current build" });
      setMessage({ text: outcome?.text ?? "No models moved.", tone: !outcome?.problem ? "success" : job.moved?.length ? "warning" : "error" });
      await onChanged();
    } catch (failure) { setMessage({ text: failure instanceof Error ? failure.message : "The models didn't move.", tone: "error" }); }
    finally { setBusy(""); }
  }
  const cancel = (chip: BackendChip) => run(`cancel:${chip.key}`, async () => {
    await cancelInstall(client, chip.job!);
    return "";
  });
  const available = chips.filter((chip) => chip.state === "installable" || chip.state === "installing");
  const installing = installBusy(engines) || chips.some((chip) => chip.state === "installing");
  const unavailable = chips.filter((chip) => chip.state === "unavailable" || chip.state === "no-installer");
  return <aside className="inspector engine-detail" aria-label={`${meta?.display ?? engine} engine`} onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); if (confirming) keep(confirming); else onClose(); } }}>
    <div className="inspector-top"><Button variant="ghost" className="close-inspector" aria-label="Close engine details" onClick={onClose}><Icon name="close" /></Button></div>
    <div className="inspector-body">
      <h3>{meta?.display ?? engine}</h3>
      {meta?.purpose && <p>{meta.purpose}</p>}
      <dl className="engine-facts">
        {meta?.formats.length ? <><dt>Loads</dt><dd>{meta.formats.join(", ")}</dd></> : null}
        <dt>Installs as</dt><dd>{meta?.kind === "environment" ? "A Python environment" : "A native program"}</dd>
        {meta?.upstream && <><dt>Project</dt><dd><a href={meta.upstream} target="_blank" rel="noreferrer">{meta.upstream.replace(/^https:\/\/(github\.com\/)?/, "")}</a></dd></>}
      </dl>
      {meta?.note && <p className="field-help">{meta.note}</p>}
      {message && <p className={`inline-${message.tone}`} role={message.tone === "error" ? "alert" : "status"}>{message.text}</p>}
      <section aria-label="Installed builds">
        <h4>Installed</h4>
        {builds.length === 0 ? <p className="muted">None yet.</p> : <ul className="engine-builds">{builds.map((build) => {
          const target = moveTarget(builds, build);
          const outcome = updateOutcome(latestJobs(engines.jobs).find((job) => job.package === build.package));
          return <li key={build.package}>
            <div className="engine-build-head"><strong>{label(build.backend) || "Imported"}</strong>{build.tag && <span className="engine-version">{build.tag}</span>}{build.current ? <span className="muted">current</span> : <span className="inline-warning">older build</span>}</div>
            <p className="muted">{build.models.length ? <>Used by {build.models.map((id, index) => <span key={id}>{index ? ", " : ""}{onOpenModel ? <button type="button" className="link-button" onClick={() => onOpenModel(id)}>{id}</button> : id}</span>)}</> : build.rollbackFor.length ? `Kept so ${build.rollbackFor.join(", ")} can go back to it.` : "No models use it."}</p>
            {outcome && <p className={outcome.problem ? "inline-warning" : "muted"}>{outcome.text}</p>}
            {confirming === build.package ? <div className="action-row wrap" role="group" aria-label="Confirm removal">
              <span className="inline-warning" id="remove-warning">You won't be able to go back to this build.</span>
              <Button variant="danger" aria-describedby="remove-warning" disabled={!online || !!busy} onClick={() => void remove(build)}>Remove build</Button>
              <Button autoFocus onClick={() => keep(build.package)}>Keep it</Button>
            </div> : <div className="action-row">
              {target && <Button variant="primary" disabled={!online || !!busy} onClick={() => void move(build, target)}>{busy === `move:${build.package}` ? "Moving…" : `Move ${build.models.length} model${build.models.length === 1 ? "" : "s"} to ${target.tag ?? "current"}`}</Button>}
              <Button id={removeButton(build.package)} variant="danger" disabled={!online || !!busy || build.models.length > 0} title={build.models.length ? "Move or remove the models that use it first." : undefined} onClick={() => build.rollbackFor.length ? setConfirming(build.package) : void remove(build)}>{busy === `remove:${build.package}` ? "Removing…" : "Remove"}</Button>
            </div>}
          </li>;
        })}</ul>}
      </section>
      {available.length > 0 && <section aria-label="Available builds">
        <h4>Available</h4>
        <ul className="engine-builds">{available.map((chip) => <li key={chip.key}>
          <div className="engine-build-head"><strong>{chip.label}</strong>{chip.version && <span className="engine-version">{chip.version}</span>}{chip.recommended && <span className="engine-star" aria-label="Recommended">★</span>}{chip.download_bytes ? <span className="muted">{downloadSize(chip.download_bytes)}</span> : null}</div>
          {chip.failure && chip.state === "installable" && <p className="inline-error">The last install failed: {chip.failure}</p>}
          {chip.state === "installing" ? <div className="action-row wrap"><progress aria-label={`Installing ${chip.label}`} max={chip.job?.total_bytes ?? 1} value={chip.job?.total_bytes ? chip.job.downloaded_bytes : undefined} />
            {chip.job?.state === "cancelling" ? <span className="muted">Cancelling…</span> : chip.job?.cancellable && <Button disabled={!online || !!busy} onClick={() => void cancel(chip)}>Cancel</Button>}</div>
            : <div className="action-row"><Button variant={chip.recommended ? "primary" : undefined} disabled={!online || !!busy || installing} title={installing ? "Another engine is installing. Juiced installs one at a time." : undefined} onClick={() => onInstall(chip)}>{chip.failure ? "Retry" : chip.replaces ? `Update from ${chip.replaces}` : "Install"}</Button></div>}
        </li>)}</ul>
      </section>}
      {unavailable.length > 0 && <section aria-label="Builds that don't fit this machine">
        <h4>Not for this machine</h4>
        <ul className="engine-builds">{unavailable.map((chip) => <li key={chip.key}><strong>{chip.label}</strong><p className="muted">{chip.reason || "Juiced can't install it here."}</p></li>)}</ul>
      </section>}
    </div>
  </aside>;
}
