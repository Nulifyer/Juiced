import { useEffect, useState } from "react";
import type { Client } from "./api";
import { bytes } from "./domain";
import { plainError } from "./modelErrors";
import { keepNote, parseRemoval, removalSummary, removalWork, type RemovalKeep } from "./RemoveModel";
import { notify } from "./toast";
import { Button, Dialog } from "./ui";

export const MAXIMUM_REMOVAL = 64;

export type RemovalRow = { model: string; revision: number | null; removable: boolean; refusal: string | null; unload: boolean; activeRequests: number };
export type RemovalsPlan = { models: RemovalRow[]; freedBytes: number; deletes: number; keeps: RemovalKeep[]; downloads: string[] };
export type RemovalResult = { model: string; removed: boolean; refusal: string | null; disabled: boolean };
export type RemovalsResult = { models: RemovalResult[]; freedBytes: number; undeleted: number };

const object = (value: unknown): Record<string, unknown> => value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {};
const rows = (value: unknown) => Array.isArray(value) ? value.slice(0, MAXIMUM_REMOVAL).map(object) : [];
const reason = (value: unknown) => { const message = object(value).message; return typeof message === "string" && message ? message : null; };

/** The service's combined preview for removing several models at once. */
export function parseRemovals(value: unknown): RemovalsPlan {
  const row = object(value);
  if (!Array.isArray(row.models)) throw new Error("The removal preview is invalid. Retry.");
  const shared = parseRemoval({ ...row, removable: true });
  return {
    models: rows(row.models).map((model) => ({ model: typeof model.model === "string" ? model.model : "", revision: typeof model.revision === "number" ? model.revision : null, removable: model.removable === true, refusal: reason(model.refusal), ...removalWork(model) })),
    freedBytes: shared.freedBytes, deletes: shared.deletes, keeps: shared.keeps, downloads: shared.downloads,
  };
}

export function parseRemovalsResult(value: unknown): RemovalsResult {
  const row = object(value);
  return {
    models: rows(row.models).map((model) => ({ model: typeof model.model === "string" ? model.model : "", removed: model.removed === true, refusal: reason(model.refusal), disabled: model.disabled === true })),
    freedBytes: typeof row.freed_bytes === "number" ? row.freed_bytes : 0,
    undeleted: rows(row.kept).filter((keep) => keep.reason === "undeleted").length,
  };
}

const plural = (count: number, word: string) => `${count} ${word}${count === 1 ? "" : "s"}`;

/** One line for the toast after a removal of several models. */
export function removalsSummary(result: RemovalsResult): string {
  const removed = result.models.filter((model) => model.removed).length;
  const kept = result.models.length - removed;
  const parts = [removed ? `Removed ${plural(removed, "model")} and freed ${bytes(result.freedBytes)}.` : "No model was removed.", kept ? `${plural(kept, "model")} stayed.` : null, result.undeleted ? `${plural(result.undeleted, "file")} couldn't be deleted; review them under Storage.` : null];
  return parts.filter(Boolean).join(" ");
}

/** What happens to a model before it goes, when anything does. */
export function rowNote(row: Pick<RemovalRow, "unload" | "activeRequests">): string | null {
  if (row.activeRequests > 0) return `${plural(row.activeRequests, "request")} running; unloads when ${row.activeRequests === 1 ? "it finishes" : "they finish"}`;
  return row.unload ? "Unloads first" : null;
}

/** One confirmation for several models: what goes, what it frees, what stays and why, then the outcome per model. */
export function RemoveModels({ client, models, onClose, onRemoved }: { client: Client; models: string[]; onClose: () => void; onRemoved: (removed: string[]) => void | Promise<void> }) {
  const [plan, setPlan] = useState<RemovalsPlan | null>(null);
  const [error, setError] = useState("");
  const [removing, setRemoving] = useState(false);
  const [result, setResult] = useState<RemovalsResult | null>(null);
  const over = models.length > MAXIMUM_REMOVAL;
  const named = models.slice(0, MAXIMUM_REMOVAL);
  const key = named.join("\n");
  useEffect(() => {
    let current = true;
    setPlan(null); setError("");
    client.request("juiced/models/removal", { models: key.split("\n") }).then((value) => { if (current) setPlan(parseRemovals(value)); }, (failure) => { if (current) setError(plainError(failure, "The removal preview failed. Retry.")); });
    return () => { current = false; };
  }, [client, key]);
  const removable = plan?.models.filter((row) => row.removable) ?? [];
  const refused = plan?.models.filter((row) => !row.removable) ?? [];
  async function remove() {
    setRemoving(true); setError("");
    try {
      const reply = parseRemovalsResult(await client.request("juiced/models/remove", { models: removable.map((row) => ({ model: row.model, expected_revision: row.revision })) }));
      const removed = reply.models.filter((row) => row.removed).map((row) => row.model);
      if (reply.models.every((row) => row.removed) && !reply.undeleted) { notify(removalsSummary(reply)); onClose(); }
      else setResult(reply);
      await onRemoved(removed);
    } catch (failure) { setError(plainError(failure, "No model was removed. Retry.")); }
    finally { setRemoving(false); }
  }
  if (result) return <Dialog title="Removal finished" onClose={onClose}>
    <p>{removalsSummary(result)}</p>
    <ul className="row-list removal-list" aria-label="Removal results">{result.models.map((row) => <li key={row.model}><span className="row-main"><strong className="break-word">{row.model}</strong><span className={row.removed ? "muted" : "tone-warning"}>{row.removed ? "Removed" : `${row.refusal ?? "Not removed."}${row.disabled ? " It is now Disabled." : ""}`}</span></span></li>)}</ul>
    <div className="dialog-actions"><Button onClick={onClose}>Close</Button></div>
  </Dialog>;
  const title = `Remove ${plural(removable.length || named.length, "model")}?`;
  return <Dialog title={title} onClose={onClose}>
    {!plan && !error && <p className="muted" role="status">Checking what removing them deletes…</p>}
    {plan && removable.length > 0 && <>
      <ul className="row-list removal-list" aria-label="Models to remove">{removable.map((row) => { const note = rowNote(row); return <li key={row.model}><span className="row-main"><strong className="break-word">{row.model}</strong>{note && <span className="muted">{note}</span>}</span></li>; })}</ul>
      <p>{removalSummary(plan)} Their settings go too.</p>
      {plan.downloads.length > 0 && <p className="field-help">Cancels the download of {plan.downloads.join(", ")}.</p>}
      {plan.keeps.map((keep) => <p key={keep.name} className="field-help">{keepNote(keep)}</p>)}
    </>}
    {refused.length > 0 && <div className="inline-warning removal-refused" role="status"><p>{refused.length === 1 ? "This one stays:" : `These ${refused.length} stay:`}</p><ul>{refused.map((row) => <li key={row.model}><strong className="break-word">{row.model}</strong>: {row.refusal ?? "It can't be removed now."}</li>)}</ul></div>}
    {over && <p className="field-help">Only the first {MAXIMUM_REMOVAL} selected models are removed at once.</p>}
    {error && <p className="inline-error" role="alert">{error}</p>}
    <div className="dialog-actions"><Button onClick={onClose}>Cancel</Button><Button variant="danger" disabled={removing || removable.length === 0} onClick={() => void remove()}>{removing ? "Removing…" : `Remove ${plural(removable.length, "model")}`}</Button></div>
  </Dialog>;
}
