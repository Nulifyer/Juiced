import { useEffect, useRef } from "react";
import type { Client } from "./api";
import type { Model } from "./domain";
import { cardStateText, launchSourceLabels, overriddenText, parseCard, parseLaunch, shown, type ModelCard } from "./launchCommandData";
import { Badge, HelpTip } from "./ui";
import { useResource } from "./useResource";

const placementTitles = { fits: "Fits on the GPU", applied: "Experts split with system memory", kept: "Your placement kept", unavailable: "Placement not measured" } as const;

/** What a model card's own llama.cpp commands pass, beside Juiced's when it is known. */
export function CardSuggestions({ card }: { card: ModelCard }) {
  if (card.status !== "ok" || card.commands.length === 0) return null;
  return <div className="card-suggestions" role="group" aria-label="The model card suggests">
    <div className="group-title"><span>The model card suggests</span><HelpTip label="The model card suggests">Flags from the llama.cpp commands in the model's README on Hugging Face, without its paths, hosts or ports. Juiced never applies them; copy one into the extra arguments to try it.</HelpTip></div>
    {card.commands.map((command, index) => <div className="card-command" key={`${command.tool}${index}`}>
      <span className="muted">{command.tool}</span>
      {command.flags.some((flag) => flag.state)
        ? <ul>{command.flags.map((flag) => { const state = cardStateText(flag); return <li key={flag.flag} className={flag.state ? `card-${flag.state}` : undefined}><code>{shown(flag)}</code>{state && <span className="muted">{state}</span>}</li>; })}</ul>
        : <code>{command.flags.map(shown).join(" ")}</code>}
    </div>)}
  </div>;
}

export function DiscoverCard({ client, repo }: { client: Client; repo: string }) {
  const card = useResource(client, `juiced/library/card?repo=${encodeURIComponent(repo)}`, parseCard, 0);
  return card.data && card.current ? <CardSuggestions card={card.data} /> : null;
}

export function LaunchCommand({ model, client }: { model: Model; client: Client }) {
  const launch = useResource(client, `models/${encodeURIComponent(model.id)}/launch`, parseLaunch, 0);
  const last = useRef({ revision: model.revision, state: model.state });
  useEffect(() => {
    if (last.current.revision !== model.revision || last.current.state !== model.state) void launch.reload();
    last.current = { revision: model.revision, state: model.state };
  }, [model.revision, model.state, launch.reload]);
  const view = launch.current ? launch.data : null;
  const placement = view?.placement;
  return <section className="inspector-section launch-command" aria-label="Launch command">
    <div className="section-heading"><div className="page-title"><h3>Launch command</h3><HelpTip label="Launch command">Every argument the engine {view?.source === "running" ? "started with" : "would start with now"}, where it came from and why. When one layer overrides another, the replaced value shows underneath.</HelpTip></div>{view && <span className="muted">{view.source === "running" ? "Running" : "Next load"}{view.executable ? ` · ${view.executable}` : ""}</span>}</div>
    {launch.error && <p role="alert" className="inline-error">{launch.error}</p>}
    {!view && !launch.error && <p className="muted">Reading the launch command…</p>}
    {placement && placement.status !== "not_applicable" && <p className="placement-note"><Badge tone={placement.status === "unavailable" ? "warning" : "quiet"}>{placementTitles[placement.status]}</Badge> {placement.reason}</p>}
    {view && <ul className="launch-arguments">{view.arguments.map((row, index) => <li key={`${row.flag}${index}`}>
      <div className="launch-line"><code>{shown(row)}</code><span className={`launch-source source-${row.source}`}>{launchSourceLabels[row.source]}</span></div>
      <span className="launch-reason">{row.reason}</span>
      {row.overridden.map((layer, position) => <span key={position} className="launch-overridden" title={layer.reason}>{overriddenText(layer)}</span>)}
    </li>)}</ul>}
    {view?.card && <CardSuggestions card={view.card} />}
  </section>;
}
