export type DraftKind = "mtp" | "dflash" | "eagle3";
export type ProjectorState = { name: string; bytes: number; inUse: boolean };
export type DrafterState = { name: string; bytes: number; kind: DraftKind | null; inUse: boolean; idleReason: string | null; support: string };
export type AdapterState = { name: string; bytes: number; scale: number; inUse: boolean };
export type Companions = { projector: ProjectorState | null; drafter: DrafterState | null; adapter: AdapterState | null };

const object = (value: unknown): value is Record<string, unknown> => !!value && typeof value === "object" && !Array.isArray(value);
const size = (value: unknown) => typeof value === "number" && Number.isSafeInteger(value) && value >= 0 ? value : 0;
const name = (value: unknown) => typeof value === "string" ? value : "";
const kinds: readonly DraftKind[] = ["mtp", "dflash", "eagle3"];

export function parseCompanions(value: unknown): Companions | null {
  if (!object(value)) return null;
  const projector = object(value.projector) ? { name: name(value.projector.name), bytes: size(value.projector.bytes), inUse: value.projector.in_use === true } : null;
  const drafter = object(value.drafter) ? {
    name: name(value.drafter.name), bytes: size(value.drafter.bytes), kind: kinds.find((kind) => kind === (value.drafter as Record<string, unknown>).kind) ?? null,
    inUse: value.drafter.in_use === true, idleReason: typeof value.drafter.idle_reason === "string" ? value.drafter.idle_reason : null, support: name(value.drafter.support) || "supported",
  } : null;
  const scale = object(value.adapter) && typeof value.adapter.scale === "number" && Number.isFinite(value.adapter.scale) ? value.adapter.scale : 1;
  const adapter = object(value.adapter) ? { name: name(value.adapter.name), bytes: size(value.adapter.bytes), scale, inUse: value.adapter.in_use === true } : null;
  return projector || drafter || adapter ? { projector, drafter, adapter } : null;
}

export const draftKindNames: Record<DraftKind, string> = { mtp: "MTP", dflash: "DFlash", eagle3: "EAGLE-3" };

export const drafterNeeds = "Only llama.cpp uses it, and only with Slots set to 1.";
export const companionHelp = {
  projector: "Lets the model read images.",
  drafter: "Guesses the next few tokens for the model to check, which speeds up replies.",
  adapter: "Changes how the model answers with small trained weights, while its own file stays as it is.",
};

/** Why an attached drafter sits out the next launch, or null when it drafts. */
export function drafterStatus(drafter: DrafterState): string | null {
  if (drafter.support === "needs_engine_update") return "Needs an engine update: this llama.cpp build is older than drafter files.";
  if (drafter.support === "unsupported" || drafter.idleReason === "engine") return "Not used: only llama.cpp drafts with a separate file.";
  if (drafter.idleReason === "parallel_slots") return "Not used while more than one slot runs. Set Slots to 1 to draft.";
  if (drafter.idleReason === "operator_spec_type") return "Not used: the extra arguments choose another --spec-type.";
  return drafter.inUse ? null : "Not used at the next launch.";
}

/** A scale the service accepts: a number from -4 to 4 other than 0. */
export function adapterScale(text: string): number | null {
  const value = Number(text.trim());
  return text.trim() !== "" && Number.isFinite(value) && value !== 0 && Math.abs(value) <= 4 ? value : null;
}
