import { useEffect, useId, useRef, useState } from "react";
import type { Client } from "./api";
import type { Model } from "./domain";
import { cardStateText, launchSourceLabels, overriddenText, parseCard, parseLaunch, shown, type ModelCard } from "./launchCommandData";
import { Badge, HelpTip, Icon } from "./ui";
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
  const [open, setOpen] = useState(false);
  const listId = useId();
  const view = launch.current ? launch.data : null;
  const placement = view?.placement;
  const count = view?.arguments.length ?? 0;
  const status = view ? [view.source === "running" ? "Running" : "Next load", view.executable, `${count} ${count === 1 ? "argument" : "arguments"}`].filter(Boolean).join(" · ") : null;
  return <section className="inspector-section launch-command" aria-label="Launch command">
    <div className="launch-head">
      <h3><button type="button" className="launch-toggle" aria-expanded={open} aria-controls={listId} onClick={() => setOpen(!open)}><Icon name="chevron" size={14} />Launch command</button></h3>
      {status && <span className="muted">{status}</span>}
    </div>
    {launch.error && <p role="alert" className="inline-error">{launch.error}</p>}
    {!view && !launch.error && <p className="muted">Reading the launch command…</p>}
    {placement && placement.status !== "not_applicable" && <div className="placement-note"><Badge tone={placement.status === "unavailable" ? "warning" : "quiet"}>{placementTitles[placement.status]}</Badge>{placement.reason && (placement.status === "unavailable" ? <span>{placement.reason}</span> : <HelpTip label={placementTitles[placement.status]}>{placement.reason}</HelpTip>)}</div>}
    <div id={listId} hidden={!open}>
      {view && <ul className="launch-arguments">{view.arguments.map((row, index) => <li key={`${row.flag}${index}`}>
        <div className="launch-line"><code>{shown(row)}</code><span className={`launch-source source-${row.source}`}>{launchSourceLabels[row.source]}</span>{row.reason && <HelpTip label={shown(row)}>{row.reason}</HelpTip>}</div>
        {row.overridden.map((layer, position) => <span key={position} className="launch-overridden" title={layer.reason}>{overriddenText(layer)}</span>)}
      </li>)}</ul>}
      {view?.card && <CardSuggestions card={view.card} />}
    </div>
  </section>;
}
