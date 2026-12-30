import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ApiError, type Client } from "./api";
import { bytes, policyNames, type Model, type Policy } from "./domain";
import { gpuMemory, parseSystemInfo } from "./hardware";
import { AddModel, type AddTarget } from "./AddModel";
import { UrlDownload } from "./UrlDownload";
import { engineName, parseEngines } from "./engines";
import { parseArtifactInventory } from "./management";
import { effectiveSort, engineNames, fitBudget, fitLabel, flmJob, flmResults, mergePages, metadataNoteText, npuEngine as npu, parseFlm, parseSearch, bitsText, parseTensorRead, progress, quantFit, quantKey, quantNames, repoPath, rowQuant, searchEngineOptions, searchPath, sizeBuckets, sorts, tasks, tensorsReadable, unsupportedText, weightsText, withTensors, type Companion, type TensorRead, type FitFilter, type FitTone, type LibraryModel, type Machine, type Quant, type SearchResult, type SizeBucket, type Sort } from "./libraryData";
import { Badge, Button, Empty, HelpTip, Icon, Menu } from "./ui";
import { LocalProgress, ProjectorChoice, ServerFolder, localTarget, useLocalFile } from "./LocalFiles";
import { splitPart } from "./localFilesData";
import { parsePulls, type LocalInventory, type LocalQuant, type PullView } from "./localLibraryData";
import { plainError, thenFailure } from "./modelErrors";
import { RemoveModel } from "./RemoveModel";
import { AdapterAttach, DrafterAttach } from "./ModelCompanions";
import { companionHelp, draftKindNames, drafterNeeds } from "./companionsData";
import { QuantList, policyWord, quantWords, type QuantItem } from "./QuantList";
import { notify } from "./toast";
import { useResource } from "./useResource";
import { DiscoverCard } from "./LaunchCommand";
import { TensorTypes } from "./Weights";

const fit = (size: number | null, machine: Machine, engine?: string | null) => fitLabel(quantFit(size, engine, machine), engine, machine);
/** Where a hub quant would run; one no engine takes can't run anywhere. */
function quantFitLabel(quant: Quant, machine: Machine): [string, FitTone] {
  if (quant.unsupported) return ["No engine runs this", "bad"];
  const [label, tone] = fit(quant.fitBytes, machine, quant.engine);
  return [quant.tableInside && quant.sizeBasis !== "exact" && tone !== "quiet" ? `${label} (estimate)` : label, tone];
}
const companionName = (file: Companion) => file.label ?? file.file.split("/").pop() ?? file.file;
const compact = (value: number | null) => value === null ? null : value >= 1e6 ? `${(value / 1e6).toFixed(1)}M` : value >= 1e3 ? `${Math.round(value / 1e3)}k` : String(value);

type TensorReadState = { state: "reading" } | { state: "done"; read: TensorRead } | { state: "failed"; message: string };
const tensorKey = (repo: string, quant: Pick<Quant, "revision" | "file">) => `${repoKey(repo)}\n${quant.revision ?? ""}\n${quant.file}`;

const taskNames: Record<string, string> = Object.fromEntries(tasks);
const searchTimeout = 45000;
function modelId(file: string): string {
  const name = file.split(/[\\/]/).pop() ?? file;
  return (splitPart(name)?.prefix ?? name.replace(/\.(gguf|bin|safetensors|onnx)$/, "")).trim();
}
/** A GGUF chat quant, which other chat engines can run in place of llama.cpp. */
const ggufChat = (model: LibraryModel, quant: Quant) => quant.kind === "quant" && model.task === "chat" && (quant.engine ?? "llama.cpp") === "llama.cpp" && /\.gguf$/i.test(quant.file);
const folderOf = (path: string) => path.split("/").slice(0, -1).join("/");
/** A set Juiced has no native name for takes the repository's name, with its folder or file where the repository holds several. */
function bundleId(model: LibraryModel, quant: Quant): string {
  const unnamed = model.quants.filter((item) => item.kind === "bundle" && !item.nativeId);
  if (unnamed.length < 2) return model.name;
  const folder = folderOf(quant.file), beside = unnamed.filter((item) => folderOf(item.file) === folder).length;
  return beside === 1 && folder ? `${model.name}-${folder.split("/").pop()}` : `${model.name}-${modelId(quant.file)}`;
}
/** The name a downloaded quant is added under. */
export const pullId = (model: LibraryModel, quant: Quant) => quant.kind === "checkpoint" ? model.name : quant.kind === "bundle" ? quant.nativeId ?? bundleId(model, quant) : modelId(quant.file);
type Row = { model: LibraryModel; quant: Quant | undefined };
const repoKey = (repo: string) => repo.toLowerCase();
/**
 * The quant a row offers. A listed repository has no sizes yet, so it offers what is on disk or
 * downloading, then the quant its size estimate names.
 */
function offered(model: LibraryModel, machine: Machine, local: LocalInventory | null | undefined): Quant | undefined {
  if (!model.listing) return rowQuant(model.quants, machine);
  return model.quants.find((quant) => quant.present) ?? model.quants.find((quant) => progress(quant) !== null) ?? model.quants.find((quant) => diskQuant(local, model.repo, quant))
    ?? model.quants.find((quant) => quant.label === model.estimate?.label) ?? model.quants[0];
}
/** A repository to open on arrival, with one of its quants when `file` or `label` is set. */
export type DiscoverTarget = { repo: string; file?: string; label?: string };

const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;
/** The quant on disk that holds a hub quant's files. */
export function diskQuant(local: LocalInventory | null | undefined, repo: string, quant: Pick<Quant, "file">): LocalQuant | undefined {
  const group = local?.groups.find((item) => item.repo?.toLowerCase() === repo.toLowerCase());
  const name = baseName(quant.file);
  return group?.quants.find((item) => item.files.some((id) => group.files.find((file) => file.id === id)?.name === name));
}

/** The models that run a hub quant's files, so Discover can say what already uses it. */
export function quantUsers(local: LocalInventory | null | undefined, repo: string, quant: Pick<Quant, "file" | "kind" | "present"> & { users?: string[] | null }): string[] {
  if (quant.users) return quant.users;
  const group = local?.groups.find((item) => item.repo?.toLowerCase() === repo.toLowerCase());
  if (!group) return [];
  if (quant.kind === "checkpoint") return quant.present ? group.usedBy : [];
  return diskQuant(local, repo, quant)?.usedBy ?? [];
}

/** The state word a hub quant shows, matching the lists under Installed. */
export function hubQuantState(quant: Quant, users: string[], models: Pick<Model, "id" | "policy">[], onDisk?: LocalQuant): string {
  const percent = progress(quant);
  if (percent !== null) return quantWords.downloading(percent);
  if (users.length) return policyWord(models.find((model) => model.id === users[0])?.policy, users.length);
  if (quant.present) return onDisk?.install && onDisk.install.state !== "pending" ? quantWords.failed : quantWords.installing;
  if (quant.parts > 1 && quant.presentFiles > 0) return quantWords.parts(quant.presentFiles, quant.parts);
  return "";
}

export function FindModels({ client, online, onRegistered, onOpenModel, onDownloads, initial, local: inventory, models: registered = [] }: { client: Client; online: boolean; onRegistered: () => Promise<void>; onOpenModel: (id: string) => void; onDownloads: () => void; initial?: DiscoverTarget; local?: LocalInventory | null; models?: Pick<Model, "id" | "policy">[] }) {
  const quantList = useRef<HTMLDivElement>(null);
  const engineList = useResource(client, "juiced/engines", parseEngines, 60000, true);
  const [urlOpen, setUrlOpen] = useState(false);
  const [query, setQuery] = useState(initial?.repo ?? "");
  const [task, setTask] = useState<string | null>(null);
  const [engine, setEngine] = useState<string | null>(null);
  const [fitFilter, setFitFilter] = useState<FitFilter | null>(null);
  const [size, setSize] = useState<SizeBucket | null>(null);
  const [sort, setSort] = useState<Sort | null>(null);
  const [searched, setSearched] = useState<SearchResult | null>(null);
  const [details, setDetails] = useState<Record<string, { model: LibraryModel; generation: number }>>({});
  const [moreBusy, setMoreBusy] = useState(false);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  const [hubPending, setHubPending] = useState(false);
  const [selected, setSelected] = useState<{ id: string; repo: string; quant: string } | null>(null);
  /** The companions picked for one quant: `projector` "" leaves the projector out, `drafter` "" takes none. */
  const [companions, setCompanions] = useState<{ key: string; projector?: string; table?: string; drafter?: string }>({ key: "" });
  const wanted = useRef(initial);
  const [notice, setNotice] = useState("");
  const local = useLocalFile(client);
  const [folderOpen, setFolderOpen] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  const listed = useRef("");
  useLayoutEffect(() => {
    const list = quantList.current, option = list?.querySelector<HTMLElement>('[aria-selected="true"]');
    if (!list || !option) { listed.current = ""; return; }
    const top = option.offsetTop - list.offsetTop - list.clientTop, bottom = top + option.offsetHeight;
    // A row the operator clicked stays under the pointer; only a newly opened list centers its selection.
    // Offsets are whole pixels over a fractional layout, so a row within a pixel of the edge counts as in view.
    if (listed.current !== selected?.id) list.scrollTop = top - list.clientHeight / 2 + option.offsetHeight / 2;
    else if (top < list.scrollTop - 1) list.scrollTop = top;
    else if (bottom > list.scrollTop + list.clientHeight + 1) list.scrollTop = bottom - list.clientHeight;
    listed.current = selected?.id ?? "";
  }, [selected?.id, selected?.quant]);
  const [tick, setTick] = useState(0);
  const info = useResource(client, "system-info", parseSystemInfo, 0);
  const [npuBusy, setNpuBusy] = useState(false);
  const flm = useResource(client, "juiced/flm", parseFlm, npuBusy ? 2000 : 10000, true);
  const npuWorking = flm.data?.jobs.some((job) => job.state === "pulling" || (job.state === "complete" && job.then?.state === "pending")) ?? false;
  useEffect(() => setNpuBusy(npuWorking), [npuWorking]);
  const npuAdded = flm.data?.jobs.filter((job) => job.then?.state === "done" && job.then.model).map((job) => job.then!.model).join("\u0000") ?? "";
  const npuSeen = useRef<string | null>(null);
  useEffect(() => {
    if (!flm.data) return;
    if (npuSeen.current !== null && npuSeen.current !== npuAdded) void onRegistered();
    npuSeen.current = npuAdded;
  }, [flm.data, npuAdded, onRegistered]);
  const addedHere = useRef(new Set<string>());
  const installedHere = useRef(new Set<string>());
  const npuOnly = engine === npu || fitFilter === "npu";
  const gpu = info.data?.gpus.reduce((best, item) => Math.max(best, gpuMemory(item) ?? 0), 0) || null;
  const ram = info.data?.memory?.total_bytes ?? null;
  const machine = useMemo<Machine>(() => ({ gpu, ram }), [gpu, ram]);
  const machineKnown = info.data !== null || info.error !== "";
  const fitBytes = fitBudget(fitFilter, machine);
  const result = searched;
  const request = useRef<AbortController | null>(null);
  const lastKey = useRef("");
  const cursors = useRef<string[]>([]);
  const pagePath = (cursor?: string) => searchPath({ query, task, engine, sort, size, fitBytes }, cursor);
  useEffect(() => {
    const key = `${query.trim()}\u0000${task ?? ""}\u0000${engine ?? ""}\u0000${effectiveSort(sort, query)}\u0000${size ?? ""}\u0000${fitBytes ?? ""}\u0000${npuOnly}`;
    const refreshOnly = key === lastKey.current;
    lastKey.current = key;
    if (npuOnly) { request.current?.abort(); request.current = null; setLoading(false); setHubPending(false); return; }
    if (refreshOnly && request.current) return;
    if (!refreshOnly) cursors.current = [];
    const timer = setTimeout(async () => {
      request.current?.abort();
      const controller = new AbortController(); request.current = controller;
      const limit = setTimeout(() => controller.abort(), searchTimeout);
      if (!refreshOnly) { setLoading(true); setHubPending(true); }
      const pages = cursors.current;
      let full = false;
      // Cached hub pages and files on disk answer at once while the hub is asked.
      const fast = refreshOnly ? Promise.resolve() : client.request(`${pagePath()}&hub=false`, undefined, controller.signal).then((value) => {
        const page = parseSearch(value);
        if (!full && !controller.signal.aborted && page.models.length) { setSearched(page); setLoading(false); }
      }).catch(() => undefined);
      try {
        const next = mergePages(await Promise.all([undefined, ...pages].map((cursor) => client.request(pagePath(cursor), undefined, controller.signal).then(parseSearch))))!;
        full = true;
        // A page added while this refresh ran would be dropped, so the refresh runs again with it.
        if (cursors.current !== pages) setTick((value) => value + 1);
        else if (!controller.signal.aborted) { setSearched(next); setError(""); }
      } catch (failure) {
        if (request.current === controller) setError(controller.signal.aborted ? "Hugging Face didn't answer in 45 seconds. Downloaded models are still listed." : plainError(failure, "Search failed."));
      } finally {
        clearTimeout(limit);
        await fast;
        if (request.current === controller) { setLoading(false); setHubPending(false); request.current = null; }
      }
    }, refreshOnly ? 0 : 300);
    return () => clearTimeout(timer);
  }, [client, query, task, engine, sort, size, fitBytes, npuOnly, tick]);
  async function showMore() {
    const cursor = searched?.next, key = lastKey.current;
    if (!cursor || moreBusy) return;
    setMoreBusy(true);
    try {
      const page = parseSearch(await client.request(pagePath(cursor)));
      if (key !== lastKey.current) return;
      cursors.current = [...cursors.current, cursor];
      setSearched((current) => current && mergePages([current, page]));
    } catch (failure) { setError(plainError(failure, "More models couldn't be loaded.")); } finally { setMoreBusy(false); }
  }
  useEffect(() => () => request.current?.abort(), []);
  useEffect(() => { if (!notice) return; const timer = setTimeout(() => setNotice(""), 4000); return () => clearTimeout(timer); }, [notice]);
  const downloading = [...(result?.models ?? []), ...Object.values(details).map((detail) => detail.model)].some((model) => model.quants.some((quant) => progress(quant) !== null));
  useEffect(() => {
    if (!downloading) return;
    const timer = setInterval(() => setTick((value) => value + 1), 2000);
    return () => clearInterval(timer);
  }, [downloading]);
  const choose = (next: { id: string; repo: string; quant: string } | null) => { if (next) local.clear(); setSelected(next); };
  const pick = (item: LibraryModel, entry: Quant | undefined) => { if (entry) choose({ id: item.id, repo: item.repo, quant: quantKey(entry) }); };
  // A repository asked for on arrival opens from its own details, wherever search ranks it.
  useEffect(() => {
    const target = wanted.current;
    if (!target) return;
    const controller = new AbortController();
    void client.request(repoPath(target.repo), undefined, controller.signal).then(parseSearch).then((found) => {
      const item = found.models.find((entry) => repoKey(entry.repo) === repoKey(target.repo));
      if (!item || controller.signal.aborted) return;
      wanted.current = undefined;
      setDetails((current) => ({ ...current, [repoKey(item.repo)]: { model: item, generation: found.generation } }));
      pick(item, item.quants.find((entry) => entry.file === target.file) ?? (target.label ? item.quants.find((entry) => entry.label === target.label) : undefined) ?? rowQuant(item.quants, machine));
    }).catch(() => undefined);
    return () => controller.abort();
  }, [client]);
  // A repository whose bitrates are on branches lists no files until it is read in full, then opens on the best fit.
  const [opening, setOpening] = useState<string | null>(null);
  useEffect(() => {
    if (!opening) return;
    const controller = new AbortController();
    void client.request(repoPath(opening), undefined, controller.signal).then(parseSearch).then((found) => {
      if (controller.signal.aborted) return;
      setOpening(null);
      const item = found.models.find((entry) => repoKey(entry.repo) === repoKey(opening));
      if (!item) return;
      setDetails((current) => ({ ...current, [repoKey(item.repo)]: { model: item, generation: found.generation } }));
      const entry = rowQuant(item.quants, machine);
      if (entry) pick(item, entry);
      else setError(`${item.name} has no bitrate Juiced can download.`);
    }).catch((failure) => { if (!controller.signal.aborted) { setOpening(null); setError(plainError(failure, "The model couldn't be opened.")); } });
    return () => controller.abort();
  }, [client, opening]);
  const selectedRepo = selected && !selected.id.startsWith("flm:") ? selected.repo : null;
  // An opened repository is read in full: exact sizes, digests and what is on disk.
  useEffect(() => {
    if (!selectedRepo) return;
    const controller = new AbortController();
    void client.request(repoPath(selectedRepo), undefined, controller.signal).then(parseSearch).then((found) => {
      const item = found.models.find((entry) => repoKey(entry.repo) === repoKey(selectedRepo));
      if (item && !controller.signal.aborted) setDetails((current) => ({ ...current, [repoKey(item.repo)]: { model: item, generation: found.generation } }));
    }).catch(() => undefined);
    return () => controller.abort();
  }, [client, selectedRepo, tick]);
  const filtering = task !== null || engine !== null || fitFilter !== null || size !== null;
  // NPU models are a local list; they join a text search and are the whole list under the NPU filters.
  const showNpu = npuOnly || (query.trim() !== "" && engine === null && fitFilter === null);
  const npuModels = useMemo(() => showNpu ? flmResults(flm.data, query, task, size) : [], [showNpu, flm.data, query, task, size]);
  const found = useMemo(() => [...(npuOnly ? [] : result?.models ?? []), ...npuModels].map((item) => details[repoKey(item.repo)]?.model ?? item), [npuOnly, result, npuModels, details]);
  const rows = useMemo<Row[]>(() => found.map((item) => ({ model: item, quant: offered(item, machine, inventory) })), [found, machine, inventory]);
  const clear = () => { setTask(null); setEngine(null); setFitFilter(null); setSize(null); setSelected(null); };
  const model = local.file || !selected ? undefined : details[repoKey(selected.repo)]?.model ?? found.find((item) => item.id === selected.id);
  const [tensorReads, setTensorReads] = useState<Record<string, TensorReadState>>({});
  const tensorsOf = (repo: string, entry: Quant) => { const read = tensorReads[tensorKey(repo, entry)]; return read?.state === "done" ? withTensors(entry, read.read) : entry; };
  const listedQuant = model?.quants.find((item) => quantKey(item) === selected?.quant);
  const quant = model && listedQuant ? tensorsOf(model.repo, listedQuant) : listedQuant;
  const readKey = model?.source === "huggingface" && listedQuant && tensorsReadable(listedQuant) ? tensorKey(model.repo, listedQuant) : null;
  const tensorRead = readKey ? tensorReads[readKey] : undefined;
  const [tensorRetry, setTensorRetry] = useState(0);
  const tensorReadsNow = useRef(tensorReads);
  tensorReadsNow.current = tensorReads;
  // Reading a tensor table costs Hugging Face requests, so only the variant the operator opens is read.
  useEffect(() => {
    if (!readKey || !online) return;
    if (tensorReadsNow.current[readKey]) return;
    const repo = model?.repo ?? "", revision = listedQuant?.revision ?? "", file = listedQuant?.file ?? "";
    const controller = new AbortController();
    const settle = (next: TensorReadState | null) => setTensorReads((current) => { const copy = { ...current }; if (next) copy[readKey] = next; else delete copy[readKey]; return copy; });
    settle({ state: "reading" });
    void client.request(`juiced/library/tensors?${new URLSearchParams({ repo, file, ...(revision ? { revision } : {}) })}`, undefined, controller.signal).then(parseTensorRead)
      .then((read) => settle({ state: "done", read }))
      .catch((failure) => settle(controller.signal.aborted ? null : { state: "failed", message: failure instanceof Error ? failure.message : "The tensor table couldn't be read." }));
    return () => controller.abort();
  }, [client, readKey, online, tensorRetry]);
  const retryTensors = () => { if (readKey) { setTensorReads((current) => { const copy = { ...current }; delete copy[readKey]; return copy; }); setTensorRetry((value) => value + 1); } };
  const generation = result?.generation ?? (model ? details[repoKey(model.repo)]?.generation : undefined) ?? 0;
  const onNpu = model?.source === "flm";
  const job = onNpu && quant && flm.data ? flmJob(flm.data, quant.file) : undefined;
  const pulls = useResource(client, "juiced/library/pulls", parsePulls, 2000, true, !!quant && !onNpu);
  const pullOf = (item: PullView) => !!quant && !!model && repoKey(item.repo) === repoKey(model.repo) && (item.label ?? "Unknown") === quant.label && (!item.files.length || item.files.some((part) => part.file === quant.file));
  const pull: PullView | undefined = pulls.data?.find((item) => item.then?.kind === "add" && pullOf(item));
  const running = pulls.data?.find((item) => pullOf(item) && item.state !== "complete" && item.state !== "failed");
  const pendingAdd = pull?.then?.state === "pending" ? pull.then : null;
  const failedAdd = pull?.state === "complete" && pull.then?.state === "failed" ? pull : null;
  // A finished download leaves the list once its model exists, so the model list is read again then.
  const following = useRef(false);
  const waiting = !!pendingAdd;
  useEffect(() => {
    if (waiting) following.current = true;
    else if (following.current) { following.current = false; void onRegistered(); }
  }, [waiting, onRegistered]);
  async function retryInstall(id: string) {
    setError("");
    try { await client.request(`juiced/library/pulls/${encodeURIComponent(id)}`, { action: "retry" }); await pulls.reload(); }
    catch (failure) { setError(plainError(failure, "The retry didn't start.")); }
  }
  async function pullNpu(item: Quant, policy: Policy) {
    setError("");
    try {
      await client.request("juiced/flm/pull", { checkpoint: item.file, then: { policy } });
      notify(`Downloading ${item.file}. It's installed as ${policyNames[policy]} when done.`);
      await flm.reload();
    } catch (failure) { setError(plainError(failure, "The download didn't start.")); }
  }
  async function removePull(id: string, done: string) {
    setError("");
    try {
      await client.request(`juiced/library/pulls/${encodeURIComponent(id)}`, { action: "remove" });
      notify(done);
      setTick((value) => value + 1);
      await pulls.reload();
      await onRegistered();
    } catch (failure) { setError(plainError(failure, "The change didn't apply. Retry.")); }
  }
  async function download(target: LibraryModel, item: Quant, policy: Policy, then: { id: string; engine?: string }, extra: { files?: string[]; skipProjector?: boolean } = {}) {
    setError(""); setNotice("");
    try {
      const files = extra.files?.length ? { files: [item.file, ...extra.files] } : { file: item.file };
      const pull = (generation: number) => client.request("juiced/library/pull", { repo: target.repo, ...files, ...(item.revision ? { revision: item.revision } : {}), ...(extra.skipProjector ? { skip_projector: true } : {}), expected_generation: generation, then: { policy, ...(then.id ? { id: then.id } : {}), ...(then.engine ? { engine: then.engine } : {}) } });
      // Another download finishing a part moves the generation; starting this one doesn't depend on that, and a repeated pull joins the first.
      await pull(generation).catch(async (failure) => {
        if (!(failure instanceof ApiError) || failure.code !== "artifact_revision_conflict") throw failure;
        return pull(parseArtifactInventory(await client.request("juiced/artifacts?section=jobs&limit=1")).generation);
      });
      notify(`Downloading ${target.name} ${item.label}. It's installed as ${policyNames[policy]} when done.`);
      setTick((value) => value + 1);
      await pulls.reload();
    } catch (failure) { setError(plainError(failure, "The download didn't start.")); }
  }
  const names = useMemo(() => quantNames(model?.quants ?? []), [model]);
  const file = local.file;
  const checkpoint = quant?.kind === "checkpoint";
  const weights = quant ? weightsText(quant) : null;
  const split = !checkpoint && (quant?.parts ?? 1) > 1;
  const target: AddTarget | null = file ? localTarget(file) : null;
  const targetId = file ? file.id.trim() : model && quant ? pullId(model, quant) : "";
  const gatedNote = model?.gated && !quant?.present ? result?.authenticated ? "Gated. Accept its license on Hugging Face first." : "Gated. Set HF_TOKEN on the server and accept its license on Hugging Face." : "";
  const users = model && quant ? quantUsers(inventory, model.repo, quant) : [];
  const partial = !!quant && !quant.present && quant.parts > 1 && quant.presentFiles > 0;
  const ready = file ? !!target && !file.error : !!quant?.present;
  const resetKey = file ? `file:${file.name}` : `${selected?.repo}:${selected?.quant}`;
  const chosen = companions.key === resetKey ? companions : { key: resetKey };
  const pickCompanion = (change: { projector?: string; table?: string; drafter?: string }) => setCompanions({ ...chosen, ...change });
  const projector = quant?.projectors.find((item) => item.file === (chosen.projector ?? quant.projectors[0]?.file));
  const tableSlot = quant?.table ?? null;
  const tableFile = tableSlot ? tableSlot.candidates.find((item) => item.file === (chosen.table ?? tableSlot.file)) ?? tableSlot.candidates[0]! : null;
  const drafter = quant?.drafters.find((item) => item.file === (chosen.drafter ?? quant.defaultDrafter ?? ""));
  const companionFiles = [...(tableSlot && tableSlot.candidates.length > 1 && chosen.table ? [chosen.table] : []), ...(projector && chosen.projector ? [projector.file] : []), ...(drafter ? [drafter.file] : [])];
  const downloadBytes = quant && (projector || tableFile || drafter) && quant.modelBytes !== null ? quant.modelBytes + (tableFile?.bytes ?? 0) + (projector?.bytes ?? 0) + (drafter?.bytes ?? 0) : null;
  const metadataNote = model ? metadataNoteText(model.metadataNote, model.retryAfter) : null;
  const thenPolicy = pendingAdd?.policy ?? (job?.state === "pulling" ? job.then?.policy : undefined);
  const settling = (!!pendingAdd && !!quant && progress(quant) === null) || (job?.state === "complete" && job.then?.state === "pending");
  const npuDone = job?.then?.state === "done" && job.then.model && users.includes(job.then.model) ? job.then.model : null;
  const onDisk = model && quant && !onNpu ? diskQuant(inventory, model.repo, quant) : undefined;
  const fileUsers = file?.artifact ? inventory?.groups.flatMap((group) => group.files).find((item) => item.artifact === file.artifact)?.usedBy ?? [] : [];
  const [starting, setStarting] = useState("");
  async function start(item: LibraryModel, entry: Quant) {
    setStarting(`${item.id}:${quantKey(entry)}`);
    try { await (item.source === "flm" ? pullNpu(entry, "on-demand") : download(item, entry, "on-demand", { id: pullId(item, entry), engine: entry.engine === "thenoise" ? "thenoise" : undefined })); } finally { setStarting(""); }
  }
  const more = !npuOnly && !!result?.next;
  const count = `${rows.length} model${rows.length === 1 ? "" : "s"}`;
  const hubNote = npuOnly || !result ? null : hubPending ? "Searching Hugging Face…" : result.hub !== "ok" && result.hub !== "skipped" ? result.offline ? "Offline mode. Only downloaded models are listed." : "Hugging Face is unreachable. Only downloaded models are listed." : null;
  const status = [!result && !npuOnly ? "Searching…" : more ? result?.partial ? `${rows.length} ${rows.length === 1 ? "match" : "matches"} so far` : `First ${count}` : count, hubNote].filter(Boolean).join(" · ");
  const hardwareTitle = machineKnown ? undefined : "Reading this machine's memory…";
  return <div className={`find-models ${model || file ? "has-detail" : ""}`}>
    <div className="find-head">
      <div className="find-filters" role="search">
        <input type="search" aria-label="Search models" placeholder="Search Hugging Face models" value={query} onChange={(event) => { setQuery(event.target.value); setSelected(null); }} />
        <select aria-label="Type" data-active={task !== null} value={task ?? ""} onChange={(event) => { setTask(event.target.value || null); setSelected(null); }}><option value="">Any type</option>{tasks.map(([id, label]) => <option key={id} value={id}>{label}</option>)}</select>
        <select aria-label="Engine" data-active={engine !== null} value={engine ?? ""} onChange={(event) => { setEngine(event.target.value || null); setSelected(null); }}><option value="">Any engine</option>{searchEngineOptions(engineList.data).map(([id, label]) => <option key={id} value={id}>{label}</option>)}{flm.data?.available && <option value={npu}>FastFlowLM (NPU)</option>}</select>
        <select aria-label="Hardware" data-active={fitFilter !== null} title={hardwareTitle} value={fitFilter ?? ""} onChange={(event) => { setFitFilter((event.target.value || null) as FitFilter | null); setSelected(null); }}><option value="">Any hardware</option>{gpu !== null && <option value="gpu">Fits GPU</option>}<option value="memory" disabled={ram === null && gpu === null}>Fits memory</option>{flm.data?.available && <option value="npu">NPU</option>}</select>
        <select aria-label="Size" data-active={size !== null} value={size ?? ""} onChange={(event) => { setSize((event.target.value || null) as SizeBucket | null); setSelected(null); }}><option value="">Any size</option>{sizeBuckets.map(([id, label]) => <option key={id} value={id}>{label}</option>)}</select>
        <select aria-label="Sort" data-active={sort !== null && sort !== effectiveSort(null, query)} value={effectiveSort(sort, query)} onChange={(event) => { setSort(event.target.value as Sort); setSelected(null); }}>{sorts.filter(([id]) => id !== "match" || query.trim()).map(([id, label]) => <option key={id} value={id}>{label}</option>)}</select>
        <Menu label="Add a model file" trigger={<><Icon name="upload" size={14} /> Add file</>}>
          <button role="menuitem" disabled={!online} onClick={() => picker.current?.click()}>Upload from this computer…</button>
          <button role="menuitem" disabled={!online} onClick={() => setFolderOpen(true)}>Pick from the server…</button>
          <button role="menuitem" disabled={!online} onClick={() => setUrlOpen(true)}>Download from a URL…</button>
        </Menu>
        <input ref={picker} type="file" multiple hidden accept=".gguf,.bin,.safetensors,.onnx" aria-label="Model file" onChange={(event) => { const picked = Array.from(event.target.files ?? []); event.target.value = ""; if (picked.length) { setSelected(null); void local.upload(picked); } }} />
      </div>
      <div className="result-line">
        <p className="searching muted" role="status">{status}</p>
        {result?.engineNote && rows.length > 0 && <HelpTip label={engine ? "this engine's search" : "this list"}>{result.engineNote}</HelpTip>}
        {filtering && <button className="link-button" onClick={clear}>Clear filters</button>}
      </div>
      {urlOpen && <UrlDownload client={client} onClose={() => setUrlOpen(false)} onStarted={() => { setUrlOpen(false); notify("Download started. Follow it under Downloads."); onDownloads(); }} />}
      {folderOpen && <ServerFolder client={client} onClose={() => setFolderOpen(false)} onPick={(entry, mode) => { setFolderOpen(false); setSelected(null); void local.pick(entry, mode); }} />}
      {error && <div className="action-row"><p className="inline-error" role="alert">{error}</p><Button onClick={() => setTick((value) => value + 1)}>Retry</Button></div>}
      {showNpu && flm.data?.available && flm.data.listError && (engine === null || engine === npu) && <p className="inline-error" role="alert">FastFlowLM couldn't list its models.</p>}
      {npuOnly && flm.data?.problems.map((problem) => <p className="inline-warning" key={problem}>{problem}</p>)}
    </div>
    <div className="find-main">
      {!npuOnly && !result ? null : rows.length === 0
        ? more ? <Empty title="No match yet">Hugging Face has more models to check. <button className="link-button" disabled={moreBusy} onClick={() => void showMore()}>{moreBusy ? "Searching…" : "Search more"}</button></Empty>
          : <Empty title="No models found">{result?.engineNote ? result.engineNote : filtering ? "No model matches every filter." : query.trim() ? "Try a shorter search." : "Hugging Face listed no models."}</Empty>
      : <ul className={`model-results ${loading ? "stale" : ""}`} aria-label="Search results" aria-busy={loading}>
        {rows.map(({ model: item, quant: entry }) => {
          const users = entry ? quantUsers(inventory, item.repo, entry) : [];
          const percent = entry ? progress(entry) : null;
          const estimate = entry && entry.modelBytes === null && item.estimate ? item.estimate : null;
          const where = entry ? entry.unsupported ? "none" : quantFit(entry.fitBytes ?? estimate?.bytes ?? null, entry.engine, machine) : "unknown";
          const [fitText, fitTone] = entry?.unsupported ? quantFitLabel(entry, machine) : fitLabel(where, entry?.engine, machine);
          const stored = (known: Quant) => known.present || !!diskQuant(inventory, item.repo, known);
          const have = entry && stored(entry) ? entry : item.quants.find(stored);
          const label = (known: Quant) => known.label === "Unknown" && known.file ? baseName(known.file) : known.label;
          const state = entry ? hubQuantState(entry, users, registered) : "";
          const direct = !!entry && !entry.present && entry.presentFiles === 0 && entry.pullable && !(item.gated && !result?.authenticated) && where !== "none";
          const name = `${item.name}${entry ? ` ${label(entry)}` : ""}`;
          const branched = !entry && !!item.branches?.length;
          const open = () => branched ? setOpening(item.repo) : entry ? pick(item, entry) : choose({ id: item.id, repo: item.repo, quant: "" });
          return <li key={`${item.source}:${item.id}`} className={`model-result ${item.id === selected?.id ? "selected" : ""}`}>
            <div className="result-name">
              <button className="result-open" disabled={!entry && !branched && item.source !== "huggingface"} onClick={open}><strong className="break-word">{item.name}</strong></button>
              {have && <Badge tone="good">{have === entry ? "✓ On disk" : `✓ ${label(have)} on disk`}</Badge>}
            </div>
            <div className="result-facts">
              <span className="muted result-meta">{[item.publisher, item.task && (taskNames[item.task] ?? item.task), item.source === "flm" ? "NPU" : null].filter(Boolean).join(" · ")}{!!item.downloads && <span className="result-downloads"> · {compact(item.downloads)} downloads</span>}</span>
              {entry ? <span className="result-quant" title={entry.kind === "checkpoint" ? `${entry.files.length} files for ${engineNames[entry.engine ?? ""] ?? entry.engine}` : entry.file}>
                <span className={`status-dot ${fitTone}`} role="img" aria-label={fitText} title={fitText} />
                <span className="result-label">{label(entry)}{entry.kind === "checkpoint" && entry.engine && <span className="muted"> · {engineNames[entry.engine] ?? entry.engine}</span>}</span>
                <span className="muted numeric" title={estimate ? estimate.basis === "files" ? "The smallest complete variant's files. Open the model for each quant's exact size." : "Estimated from the parameter count. Open the model for exact sizes." : undefined}>{entry.modelBytes !== null ? bytes(entry.modelBytes) : estimate ? `≈ ${bytes(estimate.bytes)} est.` : ""}</span>
                {state && percent === null && <span className="muted">{state}</span>}
              </span> : <span className="muted result-quant">{branched ? `${item.branches!.length} ${item.branches!.length === 1 ? "bitrate" : "bitrates"} on branches` : item.adapters.length ? `${item.adapters.length === 1 ? "Adapter" : `${item.adapters.length} adapters`} for an installed model` : "No downloadable files"}</span>}
              {item.quants.length > 1 ? <button className="link-button result-count" onClick={() => pick(item, entry)}>{item.quants.length} {item.source === "flm" ? "sizes" : "quants"}</button> : <span className="result-count" />}
            </div>
            <div className="result-action">{!entry ? (branched || item.adapters.length > 0) && <Button className="row-action" aria-label={`View ${item.name}`} disabled={opening === item.repo} onClick={open}>{opening === item.repo ? "Opening…" : "View"}</Button>
              : percent !== null ? <span className="muted result-progress" role="status">{quantWords.downloading(percent)}</span>
              : users.length ? <Button className="row-action" aria-label={`Open model ${users[0]}`} onClick={() => onOpenModel(users[0]!)}>Open model</Button>
              : direct ? <Button className="row-action" aria-label={`Download ${name}`} disabled={!online || starting !== ""} onClick={() => void start(item, entry)}>Download</Button>
              : <Button className="row-action" aria-label={`View ${name}`} onClick={() => pick(item, entry)}>View</Button>}</div>
            {percent !== null && <span className="quant-progress" style={{ width: `${percent}%` }} />}
          </li>;
        })}
      </ul>}
      {more && rows.length > 0 && <div className="results-more"><Button disabled={moreBusy} onClick={() => void showMore()}>{moreBusy ? "Loading…" : "Show more"}</Button></div>}
    </div>
    {file && <aside className="inspector find-detail" aria-label="Model detail">
      <div className="inspector-top"><Button variant="ghost" className="back-button" onClick={local.clear}><Icon name="back" /> Back to results</Button><Button variant="ghost" className="close-inspector" aria-label="Close detail" onClick={local.clear}><Icon name="close" /></Button></div>
      <div className="inspector-body">
        <div className="inspector-title"><h2 className="break-word">{file.name}</h2></div>
        <dl className="facts">
          <div><dt>Size</dt><dd>{bytes(file.bytes)}{file.partCount > 1 ? ` · ${file.partCount} parts` : ""}</dd></div>
          <div><dt>Stored</dt><dd>{file.path ? "Used where it is" : file.job ? "Copied to library" : "Uploaded to library"}</dd></div>
          {!file.projectors?.length && file.projector && <div><dt>Vision projector</dt><dd className="break-word">{file.projector.name}</dd></div>}
          <div><dt>This machine</dt><dd><Badge tone={fit(file.bytes, machine)[1]}>{fit(file.bytes, machine)[0]}</Badge></dd></div>
        </dl>
        <LocalProgress file={file} onCancel={local.clear} />
        {ready && <div className="add-name"><label htmlFor="local-model-id">Model name</label><input id="local-model-id" value={file.id} maxLength={128} onChange={(event) => local.rename(event.target.value)} /></div>}
        {ready && <ProjectorChoice file={file} onChoose={local.chooseProjector} />}
        {fileUsers.length > 0 && !installedHere.current.has(resetKey) ? <div className="added"><p className="inline-success" role="status">Installed as {fileUsers[0]}.</p><div className="action-row"><Button variant="primary" onClick={() => onOpenModel(fileUsers[0]!)}>Open model</Button></div></div>
          : <AddModel client={client} online={online} target={target} id={targetId} ready={ready} resetKey={resetKey} baseEngine={/\.gguf$/i.test(file.name) ? "llama.cpp" : undefined} onRegistered={async () => { installedHere.current.add(resetKey); await onRegistered(); }} onOpenModel={onOpenModel} />}
      </div>
    </aside>}
    {model && quant && <aside className="inspector find-detail" aria-label="Model detail">
      <div className="inspector-top"><Button variant="ghost" className="back-button" onClick={() => choose(null)}><Icon name="back" /> Back to results</Button><Button variant="ghost" className="close-inspector" aria-label="Close detail" onClick={() => choose(null)}><Icon name="close" /></Button></div>
      <div className="inspector-body">
        <div className="inspector-title"><h2 className="break-word">{model.name}</h2></div>
        <p className="field-help">{[model.publisher, model.license, model.gated ? "Gated" : null].filter(Boolean).join(" · ")}</p>
        {metadataNote && <p className="inline-warning" role="note">{metadataNote}</p>}
        <QuantList listRef={quantList} label={onNpu ? "Sizes" : "Quants"} selected={quantKey(quant)} onSelect={(key) => pick(model, model.quants.find((entry) => quantKey(entry) === key))} items={[...model.quants].sort((left, right) => (left.bytes ?? 0) - (right.bytes ?? 0)).map((entry): QuantItem => {
          const read = tensorsOf(model.repo, entry);
          const [label, tone] = quantFitLabel(read, machine);
          return { key: quantKey(entry), label: names.get(entry) ?? entry.label, note: [entry.isDefault ? "Default" : entry.mtp ? "MTP" : null, read.bitsPerWeight !== null ? bitsText(read.bitsPerWeight) : null].filter(Boolean).join(" · ") || null, bytes: entry.modelBytes, title: entry.file, fit: { tone, label }, progress: progress(entry), state: hubQuantState(entry, quantUsers(inventory, model.repo, entry), registered, diskQuant(inventory, model.repo, entry)) };
        })} />
        <dl className="facts">
          <div><dt>This machine</dt><dd><Badge tone={quantFitLabel(quant, machine)[1]}>{quantFitLabel(quant, machine)[0]}</Badge></dd></div>
          {(weights || readKey) && <div><dt>Weights <HelpTip label="Weights">Bits per weight count the model's own tensors, read from the file's tensor table. Until the table is read they are unknown. A per-layer embedding table is left out.</HelpTip></dt>
            <dd>{weights ? <span title={quant.bitsSource === "exl3_branch" ? "The bitrate this checkpoint's branch states" : undefined}>{weights}</span>
              : tensorRead?.state === "failed" ? <>bpw unknown <button className="link-button" title={tensorRead.message} disabled={!online} onClick={retryTensors}>Retry</button></>
              : tensorRead?.state === "reading" ? <span className="muted" role="status">Reading tensor table…</span>
              : "bpw unknown"}</dd></div>}
          {(quant.engines.length > 0 || quant.engine) && <div><dt>Runs on</dt><dd>{(quant.engines.length ? quant.engines : [quant.engine!]).map((name) => engineList.data ? engineName(engineList.data, name) : engineNames[name] ?? name).join(", ")}</dd></div>}
          {(quant.traits.length > 0 || quant.mtp) && <div><dt>Features</dt><dd>{[...quant.traits, ...(quant.mtp ? ["Multi-token prediction (MTP)"] : [])].join(", ")}</dd></div>}
          {tableSlot && tableFile && <div className="fact-control"><dt>N-gram table <HelpTip label="N-gram table">Part {tableSlot.part} of {tableSlot.parts}. The engine reads it from disk while the model runs, so it takes disk space but no GPU or system memory.</HelpTip></dt>
            <dd>{tableSlot.candidates.length > 1 && !quant.present
              ? <><select aria-label="N-gram table" value={tableFile.file} onChange={(event) => pickCompanion({ table: event.target.value })}>{tableSlot.candidates.map((item) => <option key={item.file} value={item.file}>{companionName(item)} · {bytes(item.bytes)}</option>)}</select><span className="fact-note muted">Read from disk</span></>
              : `${bytes(tableFile.bytes)} · read from disk`}</dd></div>}
          {quant.projectors.length > 0 && !quant.present && <div className="fact-control"><dt>Vision projector</dt>
            <dd><select aria-label="Vision projector" value={projector?.file ?? ""} onChange={(event) => pickCompanion({ projector: event.target.value })}>{quant.projectors.map((item) => <option key={item.file} value={item.file}>{companionName(item)} · {bytes(item.bytes)}</option>)}<option value="">None (text only)</option></select></dd></div>}
          {quant.drafters.length > 0 && !quant.present && <div className="fact-control"><dt>Drafter <HelpTip label="Drafter">{companionHelp.drafter} {drafterNeeds}{quant.mtp ? " This build already drafts with its own MTP head; a drafter replaces it." : ""}</HelpTip></dt>
            <dd><select aria-label="Drafter" value={drafter?.file ?? ""} onChange={(event) => pickCompanion({ drafter: event.target.value })}>{quant.drafters.map((item) => <option key={item.file} value={item.file}>{companionName(item)} · {draftKindNames[item.kind]} · {bytes(item.bytes)}</option>)}<option value="">None</option></select></dd></div>}
          {downloadBytes !== null && !quant.present && <div><dt>Download</dt><dd>{bytes(downloadBytes)}</dd></div>}
          {(checkpoint || quant.parts > 1) && <div><dt>Files</dt><dd>{checkpoint ? quant.files.length : partial ? `${quantWords.parts(quant.presentFiles, quant.parts)} on disk` : `${quant.parts} parts`}</dd></div>}
          {quant.present && <div><dt>Stored</dt><dd>{quant.localPath ? `Hugging Face cache${quant.readOnly ? " · read-only" : ""}` : "Juiced storage"}</dd></div>}
          {users.length > 0 && <div><dt>Used by</dt><dd><span className="used-by">{users.map((id) => <button key={id} className="link-button" onClick={() => onOpenModel(id)}>{id}</button>)}</span></dd></div>}
        </dl>
        {quant.unsupported && <p className="inline-warning">{unsupportedText(quant.unsupported)}</p>}
        {quant.tensors && quant.tensors.types.length > 0 && <TensorTypes tensors={quant.tensors} />}
        {quant.tableInside && !quant.unsupported && <p className="field-help">{quant.sizeBasis === "exact" && quant.tensors ? `This build holds its ${bytes(quant.tensors.tableBytes)} n-gram table inside its files. The engine reads the table from disk, so the fit leaves it out.` : "This build likely holds its n-gram table inside its files. The engine reads the table from disk, so the size counts more memory than it needs and the fit leaves out an estimate of the table."}</p>}
        {checkpoint && <div className="checkpoint-files"><span className="field-label">Files <HelpTip label="Checkpoint files">The weights, config and tokenizer files the engine reads as one folder. READMEs, images and other formats are skipped.</HelpTip></span><ul aria-label="Checkpoint files">{quant.files.map((part) => <li key={part.file}><span className="break-word">{part.member ?? part.file}</span><span className="numeric muted">{bytes(part.bytes)}</span></li>)}</ul></div>}
        {onNpu && flm.data?.problems.map((problem) => <p className="inline-warning" key={problem}>{problem}</p>)}
        {progress(quant) !== null && <><progress aria-label="Download progress" max={100} value={progress(quant)!} /><p className="field-help">{quantWords.downloading(progress(quant)!)}{thenPolicy ? ` · then installed as ${policyNames[thenPolicy as Policy] ?? thenPolicy}` : ""}</p></>}
        {!onNpu && running && progress(quant) !== null && <div className="action-row"><Button disabled={!online} onClick={() => void removePull(running.id, `Cancelled the download of ${model.name} ${quant.label}.`)}>Cancel download</Button></div>}
        {settling && <p className="muted" role="status">Installing…</p>}
        {onNpu ? npuDone ? <div className="added"><p className="inline-success" role="status">Installed {npuDone}.</p><div className="action-row"><Button variant="primary" onClick={() => onOpenModel(npuDone)}>Open model</Button></div></div>
          : !settling && progress(quant) === null && <>
            {job?.state === "failed" && !ready && <p className="inline-error" role="alert">The download failed.{job.error ? ` ${job.error}` : ""}</p>}
            {job?.then?.state === "failed" && users.length === 0 && <p className="inline-warning">{job.then.message ?? "The model wasn't installed."}</p>}
            {users.length > 0 && !addedHere.current.has(quant.file) ? <div className="action-row"><Button onClick={() => onOpenModel(users[0]!)}>Open model</Button></div>
              : <AddModel client={client} online={online} target={null} id="" ready={ready} resetKey={resetKey} onOpenModel={onOpenModel}
                register={(policy) => client.request("juiced/flm/models/add", { checkpoint: quant.file, policy })}
                onRegistered={async () => { addedHere.current.add(quant.file); await flm.reload(); await onRegistered(); }}
                download={ready ? undefined : { disabled: false, start: (policy) => pullNpu(quant, policy) }} />}
          </>
          : !pendingAdd && (users.length > 0 ? <div className="action-row wrap on-disk-actions"><Button variant="primary" onClick={() => onOpenModel(users[0]!)}>Open model</Button>{users.map((id) => <RemoveModel key={id} client={client} model={id} online={online} label={users.length === 1 ? "Remove" : `Remove ${id}`} onRemoved={async () => { setTick((value) => value + 1); await onRegistered(); }} />)}</div>
            : quant.present ? failedAdd ? <div className="action-row wrap"><p className="inline-warning">{thenFailure(failedAdd.then!) ?? "The model wasn't installed."}</p><Button variant="primary" disabled={!online} onClick={() => void retryInstall(failedAdd.id)}>Retry</Button><Button variant="danger" disabled={!online} onClick={() => void removePull(failedAdd.id, `Removed ${model.name} ${quant.label}.`)}>Remove</Button></div>
              : onDisk?.install && onDisk.install.state !== "pending" ? <p className="inline-warning">On disk, but not a model yet. {onDisk.install.message}</p>
              : <p className="muted" role="status">Installing…</p>
            : <AddModel client={client} online={online} target={null} id={targetId} ready={false} resetKey={resetKey} downloadLabel={partial ? "Finish download" : undefined} onRegistered={onRegistered} onOpenModel={onOpenModel} download={progress(quant) === null ? { disabled: !quant.pullable || (model.gated && !result?.authenticated), start: (policy, engine) => download(model, quant, policy, { id: targetId, engine: engine ?? (quant.engine === "thenoise" ? "thenoise" : undefined) }, { files: companionFiles, skipProjector: chosen.projector === "" }) } : undefined} baseEngine={quant.engines.length > 1 ? quant.engines[0] : ggufChat(model, quant) ? "llama.cpp" : undefined} preferred={engine} architecture={model.architecture} />)}
        {gatedNote && <p className="field-help">{gatedNote}</p>}
        {!onNpu && /\.gguf$/i.test(quant.file) && <DiscoverCard client={client} repo={model.repo} />}
        {!onNpu && quant.present && !quant.localPath && users.length > 0 && quant.drafters.length > 0 && <DrafterAttach key={`${model.repo}:${quant.file}`} client={client} online={online} repo={model.repo} revision={quant.revision} drafters={quant.drafters} models={users} onOpenModel={onOpenModel} />}
        {model.adapters.length > 0 && <AdapterAttach key={model.repo} client={client} online={online} repo={model.repo} adapters={model.adapters} onOpenModel={onOpenModel} />}
      </div>
    </aside>}
    {model && !quant && selected && !file && <aside className="inspector find-detail" aria-label="Model detail">
      <div className="inspector-top"><Button variant="ghost" className="back-button" onClick={() => choose(null)}><Icon name="back" /> Back to results</Button><Button variant="ghost" className="close-inspector" aria-label="Close detail" onClick={() => choose(null)}><Icon name="close" /></Button></div>
      <div className="inspector-body">
        <div className="inspector-title"><h2 className="break-word">{model.name}</h2></div>
        <p className="field-help">{[model.publisher, model.license, model.gated ? "Gated" : null].filter(Boolean).join(" · ")}</p>
        {model.adapters.length > 0 ? <><p className="field-help">{model.adapters.length > 1 ? "These files are adapters" : "This file is an adapter"}, not a model. {model.adapters.length > 1 ? "Each attaches" : "It attaches"} to an installed model{model.adapters[0]?.baseModel ? ` such as its base model, ${model.adapters[0].baseModel}` : ""}.</p>
          <AdapterAttach key={model.repo} client={client} online={online} repo={model.repo} adapters={model.adapters} onOpenModel={onOpenModel} /></>
          : details[repoKey(model.repo)] ? <p className="field-help">Juiced runs none of this repository's files.</p>
          : <p className="muted" role="status">Reading the repository…</p>}
      </div>
    </aside>}
  </div>;
}
