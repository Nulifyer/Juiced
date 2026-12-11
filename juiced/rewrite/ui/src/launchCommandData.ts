/** A model's launch command with each argument's source, as `GET /models/{id}/launch` reports it. */
export type LaunchSource = "header" | "repo" | "recipe" | "hardware" | "engine" | "tune" | "operator" | "family";
export type LaunchLayer = { value: string | null; source: LaunchSource; reason: string };
export type LaunchArgument = LaunchLayer & { flag: string; overridden: LaunchLayer[] };
export type CardState = "same" | "differs" | "not_passed";
export type CardFlag = { flag: string; value: string | null; state?: CardState; juiced?: { value: string | null; source: LaunchSource } | null };
export type CardCommand = { tool: string; flags: CardFlag[] };
export type ModelCard = { status: "ok" | "none" | "unavailable"; code?: string; commands: CardCommand[] };
export type Placement = { status: "not_applicable" | "fits" | "applied" | "kept" | "unavailable"; reason?: string; gpu_layers?: number; overrides?: string[] };
export type LaunchView = { source: "running" | "planned"; executable: string; arguments: LaunchArgument[]; placement: Placement; card: ModelCard | null };

const sources: LaunchSource[] = ["header", "repo", "recipe", "hardware", "engine", "tune", "operator", "family"];
const record = (value: unknown): Record<string, unknown> => value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {};
const text = (value: unknown) => typeof value === "string" ? value : null;

export const launchSourceLabels: Record<LaunchSource, string> = {
  header: "Model file", repo: "Model repository", recipe: "Tested recipe", hardware: "This machine",
  engine: "Juiced", tune: "Measured here", operator: "Your setting", family: "Model family",
};

function layer(value: unknown): LaunchLayer | null {
  const item = record(value);
  if (!sources.includes(item.source as LaunchSource) || typeof item.reason !== "string") return null;
  return { value: text(item.value), source: item.source as LaunchSource, reason: item.reason };
}

export function parseCard(value: unknown): ModelCard | null {
  const body = record(value);
  if (!["ok", "none", "unavailable"].includes(body.status as string)) return null;
  const commands = (Array.isArray(body.commands) ? body.commands : []).flatMap((item): CardCommand[] => {
    const command = record(item);
    if (typeof command.tool !== "string" || !Array.isArray(command.flags)) return [];
    const flags = command.flags.flatMap((entry): CardFlag[] => {
      const flag = record(entry);
      if (typeof flag.flag !== "string") return [];
      const state = ["same", "differs", "not_passed"].includes(flag.state as string) ? flag.state as CardState : undefined;
      const juiced = record(flag.juiced);
      return [{ flag: flag.flag, value: text(flag.value), state, juiced: sources.includes(juiced.source as LaunchSource) ? { value: text(juiced.value), source: juiced.source as LaunchSource } : null }];
    });
    return flags.length ? [{ tool: command.tool, flags }] : [];
  });
  return { status: body.status as ModelCard["status"], code: text(body.code) ?? undefined, commands };
}

export function parseLaunch(value: unknown): LaunchView {
  const body = record(value);
  if (!Array.isArray(body.arguments)) throw new Error("The service returned an unexpected launch command.");
  const rows = body.arguments.flatMap((item): LaunchArgument[] => {
    const row = record(item), base = layer(item);
    if (!base || typeof row.flag !== "string") return [];
    const overridden = (Array.isArray(row.overridden) ? row.overridden : []).map(layer).filter((entry): entry is LaunchLayer => entry !== null);
    return [{ ...base, flag: row.flag, overridden }];
  });
  const placement = record(body.placement);
  const status = ["fits", "applied", "kept", "unavailable"].includes(placement.status as string) ? placement.status as Placement["status"] : "not_applicable";
  return {
    source: body.source === "running" ? "running" : "planned",
    executable: text(body.executable) ?? "",
    arguments: rows,
    placement: { status, reason: text(placement.reason) ?? undefined, gpu_layers: typeof placement.gpu_layers === "number" ? placement.gpu_layers : undefined, overrides: Array.isArray(placement.overrides) ? placement.overrides.filter((entry): entry is string => typeof entry === "string") : undefined },
    card: body.card == null ? null : parseCard(body.card),
  };
}

export function shown(entry: { flag: string; value: string | null }): string {
  return entry.value === null ? entry.flag : `${entry.flag} ${entry.value}`;
}

/** "header said 32768": what a lower layer would have passed. */
export function overriddenText(layer: LaunchLayer): string {
  const value = layer.value ?? "on";
  return `${launchSourceLabels[layer.source]} said ${value}`;
}

export function cardStateText(flag: CardFlag): string | null {
  if (flag.state === "same") return "Juiced passes the same";
  if (flag.state === "not_passed") return "Juiced doesn't pass this";
  if (flag.state === "differs") return flag.juiced?.value != null ? `Juiced passes ${flag.juiced.value} (${launchSourceLabels[flag.juiced.source]})` : `Juiced passes ${flag.flag} differently`;
  return null;
}
