import { bytes } from "./domain";
import { ApiError, type Client } from "./api";
import { backendNames, type BackendRow } from "./hardware";

export type EngineJob = { id: string; engine: string; backend: string; state: string; cancellable?: boolean; downloaded_bytes: number; total_bytes: number | null; error: string | null; package: string | null; tag?: string | null; moved?: string[]; stayed?: { model: string; message: string }[]; returned?: { model: string; message: string; restored: boolean }[] };
export type Installable = { engine: string; backend: string; archive_bytes: number | null; availability: string; reasons: string[]; recommended: boolean; installed_package: string | null; tag?: string | null };
/** `rollbackFor` are the models that can go back to this build but don't run on it. */
export type InstalledEngine = { package: string; engine: string | null; backend: string | null; tag: string | null; models: string[]; rollbackFor: string[] };
export type EngineDescriptor = { engine: string; display: string; purpose: string; tasks: string[]; formats: string[]; upstream: string | null; note: string | null; kind: "binary" | "environment"; recipe: string; backends: string[]; alternativeTo: string | null; architectures: string[] };
export type Engines = { generation: number; descriptors: EngineDescriptor[]; installable: Installable[]; installed: InstalledEngine[]; jobs: EngineJob[] };

const text = (value: unknown) => typeof value === "string" ? value : null;
const number = (value: unknown) => typeof value === "number" && Number.isFinite(value) ? value : null;
const strings = (value: unknown) => Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : [];
const records = (value: unknown, limit = 128) => Array.isArray(value) ? value.slice(0, limit).filter((item): item is Record<string, any> => !!item && typeof item === "object") : [];

export function parseJob(item: Record<string, any>): EngineJob {
  return { id: text(item.id) ?? text(item.job) ?? "", engine: text(item.engine) ?? "", backend: text(item.backend) ?? "", state: text(item.state) ?? "queued", cancellable: item.cancellable === true, downloaded_bytes: number(item.downloaded_bytes) ?? 0, total_bytes: number(item.total_bytes) ?? number(item.expected_bytes), error: text(item.error) ?? text(item.error_code), package: text(item.package), tag: text(item.tag), moved: strings(item.moved_models),
    stayed: records(item.skipped_models).filter((entry) => entry.code !== "worker_busy").map((entry) => ({ model: text(entry.model) ?? "", message: text(entry.message) ?? "" })),
    returned: records(item.restart_failed_models).map((entry) => ({ model: text(entry.model) ?? "", message: text(entry.message) ?? "", restored: entry.restored === true })) };
}

/** What the last finished install of a build did to its models, or null when it touched none. */
export function updateOutcome(job: EngineJob | undefined): { text: string; problem: boolean } | null {
  return job?.state === "complete" ? moveOutcome(job) : null;
}

export function moveOutcome(job: Pick<EngineJob, "moved" | "stayed" | "returned" | "tag">): { text: string; problem: boolean } | null {
  const moved = job.moved?.length ? [`Moved ${job.moved.length} model${job.moved.length === 1 ? "" : "s"} to ${job.tag ?? "this build"}.`] : [];
  const problems = [
    ...(job.returned ?? []).map((entry) => `${entry.model} didn't start on it${entry.restored ? " and went back to its earlier build" : ""}: ${entry.message}`),
    ...(job.stayed ?? []).map((entry) => `${entry.model} stayed on its earlier build: ${entry.message}`),
  ];
  return moved.length + problems.length ? { text: [...moved, ...problems].join(" "), problem: problems.length > 0 } : null;
}

function downloadBytes(build: unknown): number | null {
  if (!build || typeof build !== "object") return null;
  const archive = number((build as Record<string, any>).archive_bytes);
  // A Python engine environment takes its installed size, far beyond the installer archive.
  const environment = number((build as Record<string, any>).environment?.installed_bytes);
  if (environment !== null) return environment;
  return archive === null ? null : archive + (number((build as Record<string, any>).runtime?.archive_bytes) ?? 0);
}

const usedBy = (value: unknown, selection: string) => records(value).filter((entry) => (text(entry.selection) ?? "current") === selection).map((entry) => text(entry.model) ?? "");

export function parseEngines(value: unknown): Engines {
  if (!value || typeof value !== "object") throw new Error("The service returned an invalid engine list.");
  const item = value as Record<string, any>;
  return {
    generation: number(item.generation) ?? 0,
    descriptors: records(item.engines, 64).filter((row) => text(row.engine)).map((row) => ({ engine: text(row.engine)!, display: text(row.display) ?? text(row.engine)!, purpose: text(row.purpose) ?? "", tasks: strings(row.tasks), formats: strings(row.formats), upstream: text(row.upstream), note: text(row.note), kind: row.kind === "environment" ? "environment" : "binary", recipe: text(row.recipe) ?? "", backends: strings(row.backends), alternativeTo: text(row.alternative_to), architectures: strings(row.architectures) })),
    installable: records(item.installable).map((row) => ({ engine: text(row.engine) ?? "", backend: text(row.backend) ?? "", archive_bytes: downloadBytes(row.build), availability: text(row.availability) ?? "unknown", reasons: records(row.reasons).map((reason) => text(reason.message) ?? ""), recommended: row.recommended === true, installed_package: text(row.installed_package), tag: text(row.release) ?? text(row.build?.tag) })),
    installed: records(item.installed).map((row) => ({ package: text(row.package) ?? "", engine: text(row.engine), backend: text(row.backend) ?? text(row.release?.backend), tag: text(row.release?.tag) ?? text(row.tag), models: usedBy(row.models, "current"), rollbackFor: usedBy(row.models, "previous") })),
    jobs: records(item.jobs, 32).map(parseJob),
  };
}

export function downloadSize(value: number | null): string {
  return value == null ? "" : bytes(value);
}

export const activeJob = (job: EngineJob) => !["complete", "failed", "cancelled"].includes(job.state);
/** Whether an engine is installing; the service installs one at a time. */
export const installBusy = (engines: Pick<Engines, "jobs">) => engines.jobs.some(activeJob);

/** The newest job for each engine build: the service lists retained jobs oldest first. */
export function latestJobs(jobs: EngineJob[]): EngineJob[] {
  const latest = new Map<string, EngineJob>();
  for (const job of jobs) latest.set(`${job.engine}:${job.backend}`, job);
  return [...latest.values()];
}

/** Why the last install of a build failed, while the build is still not installed. */
export function lastFailure(engines: Pick<Engines, "jobs" | "installable">, engine: string, backend: string): string | null {
  const job = latestJobs(engines.jobs).find((entry) => entry.engine === engine && entry.backend === backend);
  const installed = engines.installable.some((row) => row.engine === engine && row.backend === backend && row.installed_package);
  return job?.state === "failed" && !installed ? installError(job.error ?? "engine_install_failed") : null;
}

export async function installEngine(client: Client, engine: string, backend: string, onProgress: (job: EngineJob) => void, signal?: AbortSignal): Promise<string> {
  const current = parseEngines(await client.request("juiced/engines", undefined, signal));
  const started = await client.request<Record<string, any>>("juiced/engines/install", { engine, backend, expected_generation: current.generation }, signal);
  if (started.already_installed) return text(started.package) ?? "";
  const id = text(started.job?.id) ?? text(started.job) ?? text(started.id);
  while (true) {
    await new Promise((resolve) => setTimeout(resolve, 1000));
    const engines = parseEngines(await client.request("juiced/engines", undefined, signal));
    const job = engines.jobs.find((entry) => entry.id === id) ?? engines.jobs.find((entry) => entry.engine === engine && entry.backend === backend);
    if (job) onProgress(job);
    if (!job || job.state === "complete") return job?.package ?? "";
    if (job.state === "cancelled") throw new ApiError(`The ${engineName(engines, engine)} ${backendNames[backend] ?? backend} engine install was cancelled.`, 409, "cancelled");
    if (job.state === "failed") throw new ApiError(`The ${engineName(engines, engine)} ${backendNames[backend] ?? backend} engine failed to install${job.error ? `: ${installError(job.error)}` : "."}`, 500, job.error ?? "engine_install_failed");
  }
}

export const cancelInstall = (client: Client, job: Pick<EngineJob, "id">) => client.request("juiced/engines/cancel", { job: job.id });

const installErrors: Record<string, string> = {
  engine_hash_mismatch: "the download did not match its published checksum.",
  engine_size_limit: "the download was larger than allowed.",
  engine_storage_space: "there is not enough free disk space.",
  engine_digest_unavailable: "the release publishes no checksum for this build.",
  engine_environment_layout: "the downloaded environment did not have the expected layout.",
  engine_install_busy: "another engine is installing. Try again when it finishes.",
  engine_install_interrupted: "the service restarted during the install.",
  engine_source_offline: "the download source is turned off in this service's settings.",
  engine_source_policy: "the download source is not allowed by this service's settings.",
  engine_source_status: "the download server returned an error.",
  engine_network: "the download failed on the network.",
  engine_download_deadline: "the download took too long.",
  engine_size_mismatch: "the download's size did not match its published size.",
  engine_storage: "writing the engine to disk failed.",
  engine_environment_install: "installing the Python environment failed. Its log has the details.",
  engine_environment_limit: "the installed environment grew past its size limit.",
  engine_format_mismatch: "the download was not the expected archive format.",
  engine_build_unavailable: "no build of this engine fits this machine.",
  engine_not_published: "this build has not been published.",
};
/** A readable reason for an engine install error code, keeping the code for support. */
export function installError(code: string): string {
  return installErrors[code] ? `${installErrors[code]} (${code})` : `${code}.`;
}
/** `base` first, then the engines the service offers in its place for the same files. An engine that runs only some GGUF architectures is left out when the file's `architecture` is known and not one of them. */
export function engineChoices(engines: Pick<Engines, "descriptors"> | null | undefined, base: string, architecture?: string | null): string[] {
  return [base, ...(engines?.descriptors ?? []).filter((entry) => entry.alternativeTo === base && (!architecture || entry.architectures.length === 0 || entry.architectures.includes(architecture))).map((entry) => entry.engine)];
}
/** The engine's display name, or its id when the service did not describe it. */
export function engineName(engines: Pick<Engines, "descriptors"> | null | undefined, engine: string): string {
  return engines?.descriptors.find((entry) => entry.engine === engine)?.display ?? engine;
}
// Native recipes whose backends install under another engine.
const recipeEngines: Record<string, string> = { "llamacpp-hrx": "llama.cpp" };

export type ChipState = "installed" | "installing" | "installable" | "unavailable" | "no-installer";
export type BackendChip = { key: string; engine: string; backend: string; label: string; state: ChipState; recommended: boolean; download_bytes: number | null; models: number; reason: string; job: EngineJob | null; version?: string | null; replaces?: string | null; failure?: string | null };
export type EngineGroup = { key: string; name: string; purpose: string; installable: boolean; chips: BackendChip[] };

const order: Record<ChipState, number> = { installed: 0, installing: 1, installable: 1, unavailable: 2, "no-installer": 2 };
export const shownByDefault = (chip: BackendChip) => order[chip.state] < 2;

export function engineGroups(engines: Engines, backends: BackendRow[], jobs: Record<string, EngineJob> = {}): EngineGroup[] {
  const groups = new Map<string, EngineGroup>();
  const label = (backend: string) => backendNames[backend] ?? backend;
  const claimed = new Set<string>();
  for (const row of engines.installable) {
    const meta = engines.descriptors.find((entry) => entry.engine === row.engine);
    const group = groups.get(row.engine) ?? { key: row.engine, name: meta?.display ?? row.engine, purpose: meta?.purpose ?? "", installable: true, chips: [] };
    groups.set(row.engine, group);
    const key = `${row.engine}:${row.backend}`;
    const job = jobs[key] ?? engines.jobs.find((entry) => entry.engine === row.engine && entry.backend === row.backend && activeJob(entry)) ?? null;
    const installed = row.installed_package ? engines.installed.find((entry) => entry.package === row.installed_package) : undefined;
    if (row.installed_package) claimed.add(row.installed_package);
    const state: ChipState = row.installed_package ? "installed" : job ? "installing" : row.availability === "available" ? "installable" : "unavailable";
    const older = state !== "installed" ? engines.installed.find((entry) => entry.engine === row.engine && entry.backend === row.backend && entry.package !== row.installed_package) : undefined;
    group.chips.push({ key, engine: row.engine, backend: row.backend, label: label(row.backend), state, recommended: row.recommended, download_bytes: row.archive_bytes, models: installed?.models.length ?? 0, reason: row.reasons.filter(Boolean).join(" "), job, version: installed?.tag ?? row.tag ?? null, replaces: older ? older.tag ?? "an older build" : null, failure: state === "installable" ? lastFailure(engines, row.engine, row.backend) : null });
  }
  const unclaimed = new Map<string, InstalledEngine[]>();
  for (const entry of engines.installed) {
    if (!entry.engine || !groups.has(entry.engine) || claimed.has(entry.package)) continue;
    const key = `${entry.engine}:installed:${entry.backend ?? ""}`;
    unclaimed.set(key, [...(unclaimed.get(key) ?? []), entry]);
  }
  for (const [key, same] of unclaimed) {
    const { engine, backend } = { engine: same[0]!.engine!, backend: same[0]!.backend ?? "" };
    groups.get(engine)!.chips.push({ key, engine, backend, label: backend ? label(backend) : same.length > 1 ? `Imported ×${same.length}` : "Imported", state: "installed", recommended: false, download_bytes: null, models: same.reduce((total, entry) => total + entry.models.length, 0), reason: "", job: null, version: same.length === 1 ? same[0]!.tag : null });
  }
  const byRecipe = new Map([...engines.descriptors.map((meta) => [meta.recipe, meta.engine] as const), ...Object.entries(recipeEngines)]);
  for (const row of backends) {
    if (row.backend === "system") continue;
    const engine = byRecipe.get(row.recipe);
    if (engine && groups.has(engine)) {
      const group = groups.get(engine)!;
      if (group.chips.some((chip) => chip.backend === row.backend)) continue;
      group.chips.push({ key: `${engine}:${row.backend}`, engine, backend: row.backend, label: label(row.backend), state: row.state === "available" ? "no-installer" : "unavailable", recommended: false, download_bytes: null, models: 0, reason: row.state === "available" ? "No installer for this build yet." : row.reasons.map((reason) => reason.message).join(" "), job: null });
      continue;
    }
    const key = `recipe:${row.recipe}`;
    const group = groups.get(key) ?? { key, name: row.display_name || row.recipe, purpose: "Not for this machine", installable: false, chips: [] };
    if (row.state === "available") group.purpose = "No installer yet";
    groups.set(key, group);
    group.chips.push({ key: `${key}:${row.backend}`, engine: row.recipe, backend: row.backend, label: label(row.backend), state: row.state === "available" ? "no-installer" : "unavailable", recommended: false, download_bytes: null, models: 0, reason: row.state === "available" ? "Fits this machine, but Juiced can't install it yet." : row.reasons.map((reason) => reason.message).join(" "), job: null });
  }
  const rank = (chip: BackendChip) => order[chip.state] * 2 - Number(chip.recommended);
  const result = [...groups.values()].map((group) => ({ ...group, chips: group.chips.map((chip, index) => [chip, index] as const).sort(([left, a], [right, b]) => rank(left) - rank(right) || a - b).map(([chip]) => chip) }));
  return [...result.filter((group) => group.installable), ...result.filter((group) => !group.installable).sort((left, right) => left.name.localeCompare(right.name))];
}

/** The engine build a model runs on, by its runtime package or the installed builds that list it. */
export function modelEngine(engines: Engines, model: { id: string; runtime_package?: string }): { engine: string; display: string; backend: string; tag: string | null } | null {
  const build = engines.installed.find((entry) => entry.engine && (entry.package === model.runtime_package || entry.models.includes(model.id)));
  if (!build?.engine) return null;
  const display = engines.descriptors.find((entry) => entry.engine === build.engine)?.display ?? build.engine;
  return { engine: build.engine, display, backend: build.backend ? backendNames[build.backend] ?? build.backend : "", tag: build.tag };
}
