import { useState } from "react";
import { ApiError, type Client } from "./api";
import { backendNames } from "./hardware";
import { downloadSize, installBusy, type BackendChip, type Engines } from "./engines";
import { Button, Icon } from "./ui";

type Build = { package: string; backend: string; tag: string | null; models: string[]; current: boolean };

/** One engine's builds on this machine, with the actions that manage them. */
export function engineBuilds(engines: Engines, engine: string): Build[] {
  const current = new Set(engines.installable.filter((row) => row.engine === engine && row.installed_package).map((row) => row.installed_package!));
  return engines.installed.filter((entry) => entry.engine === engine).map((entry) => ({ package: entry.package, backend: entry.backend ?? "", tag: entry.tag, models: entry.models.filter(Boolean), current: current.has(entry.package) }));
}

/** The installed build a stale build's models should move to: the current pin of the same backend. */
export function moveTarget(builds: Build[], build: Build): Build | null {
  if (build.current || build.models.length === 0) return null;
  return builds.find((other) => other.current && other.backend === build.backend && other.package !== build.package) ?? null;
}

export function EngineDetail({ client, online, engines, engine, chips, onChanged, onInstall, onClose, onOpenModel }: { client: Client; online: boolean; engines: Engines; engine: string; chips: BackendChip[]; onChanged: () => Promise<unknown>; onInstall: (chip: BackendChip, tag?: string | null) => void; onClose: () => void; onOpenModel?: (id: string) => void }) {
  const meta = engines.descriptors.find((entry) => entry.engine === engine);
  const builds = engineBuilds(engines, engine);
  const [busy, setBusy] = useState("");
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null);
  const label = (backend: string) => backendNames[backend] ?? backend;
  async function run(key: string, action: () => Promise<string>) {
    setBusy(key); setMessage(null);
    try { setMessage({ text: await action(), error: false }); await onChanged(); }
    catch (failure) { setMessage({ text: failure instanceof ApiError || failure instanceof Error ? failure.message : "The action failed.", error: true }); }
    finally { setBusy(""); }
  }
  const remove = (build: Build) => run(`remove:${build.package}`, async () => {
    const result = await client.request<{ freed_bytes?: number }>("juiced/engines/remove", { engine, backend: build.backend, package: build.package });
    return `Removed ${meta?.display ?? engine} ${label(build.backend)}${build.tag ? ` ${build.tag}` : ""}${result.freed_bytes ? `, freeing ${downloadSize(result.freed_bytes)}` : ""}.`;
  });
  const move = (from: Build, to: Build) => run(`move:${from.package}`, async () => {
    const result = await client.request<{ moved: string[]; skipped: { model: string; message: string }[] }>("juiced/engines/switch", { from_package: from.package, to_package: to.package });
    const moved = result.moved.length ? `Moved ${result.moved.length} model${result.moved.length === 1 ? "" : "s"} to ${to.tag ?? "the current build"}.` : "No models moved.";
    return result.skipped.length ? `${moved} Kept ${result.skipped.map((entry) => `${entry.model} (${entry.message})`).join("; ")}.` : moved;
  });
  const available = chips.filter((chip) => chip.state === "installable" || chip.state === "installing");
  const installing = installBusy(engines) || chips.some((chip) => chip.state === "installing");
  const unavailable = chips.filter((chip) => chip.state === "unavailable" || chip.state === "no-installer");
  return <aside className="inspector engine-detail" aria-label={`${meta?.display ?? engine} engine`} onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); onClose(); } }}>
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
      {message && <p className={message.error ? "inline-error" : "inline-success"} role={message.error ? "alert" : "status"}>{message.text}</p>}
      <section aria-label="Installed builds">
        <h4>Installed</h4>
        {builds.length === 0 ? <p className="muted">None yet.</p> : <ul className="engine-builds">{builds.map((build) => {
          const target = moveTarget(builds, build);
          return <li key={build.package}>
            <div className="engine-build-head"><strong>{label(build.backend) || "Imported"}</strong>{build.tag && <span className="engine-version">{build.tag}</span>}{build.current ? <span className="muted">current</span> : <span className="inline-warning">older build</span>}</div>
            <p className="muted">{build.models.length ? <>Used by {build.models.map((id, index) => <span key={id}>{index ? ", " : ""}{onOpenModel ? <button type="button" className="link-button" onClick={() => onOpenModel(id)}>{id}</button> : id}</span>)}</> : "No models use it."}</p>
            <div className="action-row">
              {target && <Button variant="primary" disabled={!online || !!busy} onClick={() => void move(build, target)}>{busy === `move:${build.package}` ? "Moving…" : `Move ${build.models.length} model${build.models.length === 1 ? "" : "s"} to ${target.tag ?? "current"}`}</Button>}
              <Button variant="danger" disabled={!online || !!busy || build.models.length > 0} title={build.models.length ? "Move or remove the models that use it first." : undefined} onClick={() => void remove(build)}>{busy === `remove:${build.package}` ? "Removing…" : "Remove"}</Button>
            </div>
          </li>;
        })}</ul>}
      </section>
      {available.length > 0 && <section aria-label="Available builds">
        <h4>Available</h4>
        <ul className="engine-builds">{available.map((chip) => <li key={chip.key}>
          <div className="engine-build-head"><strong>{chip.label}</strong>{chip.version && <span className="engine-version">{chip.version}</span>}{chip.recommended && <span className="engine-star" aria-label="Recommended">★</span>}{chip.download_bytes ? <span className="muted">{downloadSize(chip.download_bytes)}</span> : null}</div>
          {chip.tested && <p className="muted">Newest upstream release{chip.upstream?.published_at ? `, published ${chip.upstream.published_at.slice(0, 10)}` : ""}. Juiced was tested with {chip.tested}.{chip.upstream?.release_url && <> <a href={chip.upstream.release_url} target="_blank" rel="noreferrer">Release notes</a></>}</p>}
          {chip.failure && chip.state === "installable" && <p className="inline-error">The last install failed: {chip.failure}</p>}
          {chip.state === "installing" ? <progress aria-label={`Installing ${chip.label}`} max={chip.job?.total_bytes ?? 1} value={chip.job?.total_bytes ? chip.job.downloaded_bytes : undefined} />
            : <div className="action-row"><Button variant={chip.recommended ? "primary" : undefined} disabled={!online || !!busy || installing} title={installing ? "Another engine is installing. Juiced installs one at a time." : undefined} onClick={() => onInstall(chip)}>{chip.failure ? "Retry" : chip.replaces ? `Update from ${chip.replaces}` : "Install"}</Button>{chip.tested && !builds.some((build) => build.backend === chip.backend && build.tag === chip.tested) && <Button disabled={!online || !!busy || installing} onClick={() => onInstall(chip, chip.tested)}>Install tested {chip.tested}</Button>}</div>}
        </li>)}</ul>
      </section>}
      {unavailable.length > 0 && <section aria-label="Builds that don't fit this machine">
        <h4>Not for this machine</h4>
        <ul className="engine-builds">{unavailable.map((chip) => <li key={chip.key}><strong>{chip.label}</strong><p className="muted">{chip.reason || "Juiced can't install it here."}</p></li>)}</ul>
      </section>}
    </div>
  </aside>;
}
