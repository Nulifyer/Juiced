import { useEffect, useRef, useState } from "react";
import type { Client } from "./api";
import { bytes } from "./domain";
import { plainError } from "./modelErrors";
import { notify } from "./toast";
import { Button, Dialog } from "./ui";
import { useResource } from "./useResource";

export type RemovalKeep = { name: string; reason: string; usedBy: string[]; folder: string; role: string };
export type RemovalPlan = { revision: number; removable: boolean; refusal: string | null; freedBytes: number; deletes: number; keeps: RemovalKeep[]; unload: boolean; activeRequests: number; downloads: string[] };

const object = (value: unknown): Record<string, unknown> => value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {};
const count = (value: unknown) => typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : 0;
const text = (value: unknown) => typeof value === "string" ? value : "";

export function parseRemoval(value: unknown): RemovalPlan {
  const row = object(value);
  if (typeof row.removable !== "boolean") throw new Error("The removal preview is invalid. Retry.");
  const keeps = Array.isArray(row.keeps) ? row.keeps.map(object) : [];
  return {
    revision: count(row.revision), removable: row.removable, refusal: text(object(row.refusal).message) || null, freedBytes: count(row.freed_bytes),
    deletes: Array.isArray(row.deletes) ? row.deletes.length : 0,
    keeps: keeps.map((keep) => ({ name: text(keep.name), reason: text(keep.reason), usedBy: Array.isArray(keep.used_by) ? keep.used_by.filter((id): id is string => typeof id === "string") : [], folder: text(keep.location).replace(/[\\/][^\\/]*$/, ""), role: text(keep.role) })),
    ...removalWork(row),
  };
}

/** What a removal does before it deletes anything: unload, wait for requests, cancel downloads. */
export function removalWork(value: unknown): Pick<RemovalPlan, "unload" | "activeRequests" | "downloads"> {
  const row = object(value);
  return { unload: row.unload === true, activeRequests: count(row.active_requests), downloads: Array.isArray(row.downloads) ? row.downloads.map((item) => text(object(item).name)).filter(Boolean) : [] };
}

/** The steps before the delete, in one sentence, or null when there are none. */
export function removalSteps(plan: Pick<RemovalPlan, "unload" | "activeRequests" | "downloads">, subject = "It"): string | null {
  const steps = [
    plan.activeRequests > 0 ? `${subject} ${plan.activeRequests === 1 ? "has 1 request" : `has ${plan.activeRequests} requests`} running. New requests stop and Juiced waits up to 30 s for ${plan.activeRequests === 1 ? "it" : "them"} to finish.` : null,
    plan.unload ? `${subject} is loaded, so Juiced unloads it first.` : null,
    plan.downloads.length ? `Cancels the download of ${plan.downloads.join(", ")}.` : null,
  ].filter(Boolean);
  return steps.length ? steps.join(" ") : null;
}

/** What a removal deletes, in one sentence. */
export function removalSummary(plan: Pick<RemovalPlan, "deletes" | "freedBytes">): string {
  return plan.deletes ? `Deletes ${plan.deletes} ${plan.deletes === 1 ? "file" : "files"} and frees ${bytes(plan.freedBytes)}.` : "Deletes no files.";
}

/** Why a file stays on disk after its model is removed. */
const SHARED_KINDS: Record<string, string> = { table: "n-gram table", projector: "vision projector", drafter: "drafter", adapter: "adapter" };

export function keepNote(keep: RemovalKeep): string {
  const kind = SHARED_KINDS[keep.role];
  if (keep.reason === "shared") return `${kind ? `The ${kind} ` : ""}${keep.name} stays. ${keep.usedBy.join(", ")} ${keep.usedBy.length === 1 ? "uses" : "use"} it.`;
  if (keep.reason === "linked") return `${keep.name} stays in ${keep.folder}. Juiced links it and didn't put it there.`;
  return `${keep.name} couldn't be deleted. It stays as a Disabled model.`;
}

/** Remove for one model: the reason when it can't be removed, and one confirmation that says what is deleted and what stays. */
/** With `auto` there is no button: the confirmation opens at once, and `onCancel` runs when it closes or the model can't be removed. */
export function RemoveModel({ client, model, revision, online, disabled, blocked, label = "Remove model", onRemoved, auto = false, onCancel }: { client: Client; model: string; revision?: number; online: boolean; disabled?: boolean; blocked?: string; label?: string; onRemoved: () => void | Promise<void>; auto?: boolean; onCancel?: () => void }) {
  const plan = useResource(client, `juiced/models/removal?model=${encodeURIComponent(model)}`, parseRemoval, 0, true, online);
  const [confirming, setConfirming] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [error, setError] = useState("");
  const reload = plan.reload;
  useEffect(() => { if (online && revision !== undefined) void reload(); }, [revision, online, reload]);
  const reason = blocked ?? plan.data?.refusal ?? (plan.error && !plan.data ? plan.error : null);
  async function open() {
    setError("");
    const fresh = await plan.reload();
    if (fresh?.removable) setConfirming(true);
    else if (auto) { notify(fresh?.refusal ?? `${model} can't be removed now. Retry.`, "error"); onCancel?.(); }
  }
  const opened = useRef(false);
  useEffect(() => { if (auto && online && !opened.current) { opened.current = true; void open(); } });
  const close = () => { setConfirming(false); if (auto) onCancel?.(); };
  async function remove() {
    if (!plan.data) return;
    setRemoving(true); setError("");
    try {
      const reply = await client.request<{ freed_bytes?: number; kept?: { name?: string; reason?: string }[] }>("juiced/models/remove", { model, expected_revision: plan.data.revision });
      const undeleted = (reply.kept ?? []).filter((keep) => keep.reason === "undeleted").length;
      setConfirming(false);
      notify(undeleted ? `Removed ${model}, but ${undeleted} ${undeleted === 1 ? "file" : "files"} couldn't be deleted. Review them under Storage.` : `Removed ${model}. Freed ${bytes(reply.freed_bytes ?? 0)}.`, undeleted ? "error" : undefined);
      await onRemoved();
    } catch (failure) { setError(plainError(failure, "The model wasn't removed. Retry.")); void plan.reload(); }
    finally { setRemoving(false); }
  }
  const steps = plan.data && removalSteps(plan.data);
  return <>
    {!auto && <Button variant="danger" disabled={!online || disabled || !!reason || !plan.data || removing} onClick={() => void open()}>{label}</Button>}
    {!auto && reason && <p className="field-help remove-reason">{reason}</p>}
    {confirming && plan.data && <Dialog title={`Remove ${model}?`} onClose={close}>
      <p>{removalSummary(plan.data)} Its settings go too.</p>
      {steps && <p className="field-help">{steps}</p>}
      {plan.data.keeps.map((keep) => <p key={keep.name} className="field-help">{keepNote(keep)}</p>)}
      {error && <p className="inline-error" role="alert">{error}</p>}
      <div className="dialog-actions"><Button onClick={close}>Cancel</Button><Button variant="danger" disabled={removing} onClick={() => void remove()}>{removing ? "Removing…" : plan.data.unload ? "Unload and remove" : "Remove model"}</Button></div>
    </Dialog>}
  </>;
}
