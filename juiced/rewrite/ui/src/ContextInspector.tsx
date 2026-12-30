import { useEffect, useRef, useState, type ReactNode } from "react";
import type { Client } from "./api";
import { bytes, bytesPair, type Model } from "./domain";
import type { Mutate } from "./Models";
import { launchDraft, editedLaunchOptions, parseModelContext, parseModelOptions, sameDraft, servingContext, type LaunchDraft, type ModelOptions } from "./profiles";
import { chosenDevices, draftToggle, parseDevices, engineDraft, enginePatch, fallback, parseLaunchFields, resolve, kvChoices, sameTuned, speedState, splitArgs, tunedDraft, tunedFields, tunedOptions, unsaved, type EngineField, type Field as SettingField, type BackendDevice, type Speed, type TunedDraft, type TunedKey } from "./modelSettings";
import { parseEngineSettings, settingsDraft, type EngineSettings as EngineSettingsView } from "./engineSettingsData";
import { appliedKey, argument, changedSince, elsewhereNote, entryLabel, evidenceLabels, evidenceNote, noThinkingTemperature, parseModelDefaults, parseTune, samplerText, type ModelDefaults, type TuneView } from "./modelDefaults";
import { notify } from "./toast";
import { Button, HelpTip, Switch } from "./ui";
import { useResource } from "./useResource";
import { EngineSettings } from "./EngineSettings";
import { parseCompanions, type Companions } from "./companionsData";
import { CompanionList } from "./ModelCompanions";
import { CommonRow, LanguageRow, ThinkingRow, takesLanguage } from "./RequestDefaults";
import { SpeechVoices, speaks } from "./SavedVoices";
import { pageType } from "./modelPage";

const emptyDraft: LaunchDraft = { context: "", threads: "", gpu: "", slots: "" };
const emptyTuned = tunedDraft({}, []);
const tokens = (value: number | null | undefined) => value == null ? "—" : value.toLocaleString();

type DeviceFit = { device: string; bytes: number };
type Breakdown = { weights_bytes: number; context_bytes: number; compute_bytes: number; projector_bytes: number; draft_bytes: number; other_bytes: number };
export type Fit = { source: string; total_bytes: number; budget_bytes: number; available_bytes: number; fits: boolean; loaded: boolean; largest_context_that_fits: number | null; largest_slots_that_fit: number | null; streams: number; trained_context: number | null; breakdown: Breakdown; devices: DeviceFit[]; warnings: string[] };
type Field = { saved: unknown; launched: unknown; effective: unknown; source: string; restart_needed: boolean; set_by_operator: boolean };
type Extras = { fields: Record<string, Field> | null; mtp: { acceptance_rate: number | null; accepted_per_draft: number | null } | null; defaults: ModelDefaults | null; companions: Companions | null };

const number = (value: unknown) => typeof value === "number" && Number.isFinite(value) ? value : null;
const record = (value: unknown): Record<string, unknown> => value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {};
export function parseFit(value: unknown): Fit {
  const body = record(value), parts = record(body.breakdown);
  if (number(body.total_bytes) === null || number(body.budget_bytes) === null) throw new Error("The service returned an unexpected memory estimate.");
  const part = (key: string) => number(parts[key]) ?? 0;
  return {
    source: typeof body.source === "string" ? body.source : "estimate", total_bytes: number(body.total_bytes)!, budget_bytes: number(body.budget_bytes)!, available_bytes: number(body.available_bytes) ?? 0,
    fits: body.fits === true, loaded: body.loaded === true, largest_context_that_fits: number(body.largest_context_that_fits), largest_slots_that_fit: number(body.largest_slots_that_fit), streams: record(body.plan).kv_unified === true ? 1 : Math.max(1, number(record(body.plan).slots) ?? 1), trained_context: number(body.trained_context),
    breakdown: { weights_bytes: part("weights_bytes"), context_bytes: part("context_bytes"), compute_bytes: part("compute_bytes"), projector_bytes: part("projector_bytes"), draft_bytes: part("draft_bytes"), other_bytes: part("other_bytes") },
    devices: (Array.isArray(body.devices) ? body.devices : []).flatMap((item) => { const device = record(item); const size = (key: string) => number(device[key]) ?? 0; return typeof device.device === "string" ? [{ device: device.device, bytes: size("model_bytes") + size("context_bytes") + size("compute_bytes") }] : []; }),
    warnings: (Array.isArray(body.warnings) ? body.warnings : []).map((item) => typeof item === "string" ? item : typeof record(item).message === "string" ? record(item).message as string : "").filter(Boolean).slice(0, 8),
  };
}
function parseOptionsView(value: unknown) { return { view: parseModelOptions(value), extras: parseExtras(value) }; }
function parseExtras(value: unknown): Extras {
  const body = record(value), fields = record(body.fields), metrics = record(body.mtp_metrics);
  return {
    fields: body.fields ? Object.fromEntries(Object.entries(fields).map(([key, item]) => { const field = record(item); return [key, { saved: field.saved, launched: field.launched, effective: field.effective, source: typeof field.source === "string" ? field.source : "", restart_needed: field.restart_needed === true, set_by_operator: field.set_by_operator === true }]; })) : null,
    mtp: body.mtp_metrics ? { acceptance_rate: number(metrics.acceptance_rate), accepted_per_draft: number(metrics.accepted_per_draft) } : null,
    defaults: parseModelDefaults(body.model_defaults),
    companions: parseCompanions(body.companions),
  };
}

const sourceNames: Record<string, string> = { auto: "Auto", model: "Model", saved: "Saved", engine: "Engine", reported: "Engine" };
const fieldNames: [string, string][] = [["context", "Context"], ["gpu_layers", "GPU layers"], ["slots", "Slots"], ["threads", "Threads"], ["kv_cache_type", "KV cache"], ["flash_attention", "Flash attention"], ["mtp", "Multi-token prediction"], ["thinking", "Thinking"]];
const show = (value: unknown) => value === null || value === undefined || value === "" ? "—" : typeof value === "boolean" ? (value ? "On" : "Off") : typeof value === "number" ? value.toLocaleString() : String(value);

export function MemoryBar({ fit }: { fit: Fit }) {
  const parts: [string, number, string][] = [["Weights", fit.breakdown.weights_bytes + fit.breakdown.projector_bytes, "weights"], ["Context", fit.breakdown.context_bytes, "context"], ["Runtime", fit.breakdown.compute_bytes + fit.breakdown.draft_bytes + fit.breakdown.other_bytes, "runtime"]];
  const room = Math.max(fit.available_bytes, fit.total_bytes, 1);
  return <div className="memory-fit" role="group" aria-label="Memory estimate">
    <div className="memory-bar" role="img" aria-label={`${bytes(fit.total_bytes)} of ${bytes(fit.available_bytes)} available`}>{parts.filter(([, value]) => value > 0).map(([label, value, tone]) => <span key={label} className={`memory-part ${tone}`} style={{ width: `${Math.min(100, value / room * 100)}%` }} title={`${label} ${bytes(value)}`} />)}</div>
    <div className="memory-legend">
      {parts.filter(([, value]) => value > 0).map(([label, value, tone]) => <span key={label}><i className={`memory-dot ${tone}`} />{label} {bytes(value)}</span>)}
      {fit.devices.length > 1 && <span className="memory-devices">Per device: {fit.devices.map((device) => `${device.device} ${bytes(device.bytes)}`).join(" · ")}</span>}
      <span className={`memory-total ${fit.fits ? "" : "over"}`} title={fit.source === "reservation" ? "Reserved now" : "Estimated"}>{bytesPair(fit.total_bytes, fit.available_bytes, " of ")}{fit.fits ? "" : " · doesn't fit"}</span>
    </div>
  </div>;
}

export function ContextInspector({ model, client, online, busy, policyDirty, onDirty, mutate, advanced, onAdvanced }: { model: Model; client: Client; online: boolean; busy: boolean; policyDirty: boolean; onDirty: (dirty: boolean) => void; mutate: Mutate; advanced: boolean; onAdvanced: () => void }) {
  const loaded = useResource(client, `models/${encodeURIComponent(model.id)}/options`, parseOptionsView, model.loaded ? 10000 : 0);
  const options = { ...loaded, data: loaded.data?.view ?? null, reload: async () => (await loaded.reload())?.view ?? null };
  const extras = { data: loaded.data?.extras ?? null, reload: loaded.reload };
  const context = useResource(client, `juiced/context?model=${encodeURIComponent(model.id)}`, parseModelContext, model.loaded ? 5000 : 0);
  const [draft, setDraft] = useState(emptyDraft); const [saved, setSaved] = useState(emptyDraft);
  const [tuned, setTuned] = useState(emptyTuned); const [tunedSaved, setTunedSaved] = useState(emptyTuned);
  const [fit, setFit] = useState<Fit | null>(null);
  const [smallerCache, setSmallerCache] = useState(false);
  const [settingsDirty, setSettingsDirty] = useState(false);
  const [validationError, setValidationError] = useState("");
  const [pendingSave, setPendingSave] = useState<number | null>(null);
  const revision = useRef<number | null>(null);
  const last = useRef({ revision: model.revision, state: model.state });
  const dirty = !sameDraft(draft, saved) || !sameTuned(tuned, tunedSaved);
  const view = options.data?.model === model.id ? options.data : null;
  const observation = context.data?.model === model.id ? context.data : null;
  const imported = view?.options_authority === "native-settings";
  const reload = model.loaded && !imported;
  const llama = view?.provider === "llama-cpp";
  const listed = useResource(client, `models/${encodeURIComponent(model.id)}/devices`, parseDevices, 0, false, llama && !imported);
  const editable = llama && (!model.loaded || reload) && model.state !== "loading" && model.active_requests === 0;
  const blocked = !editable || !online || busy || policyDirty || settingsDirty || !!options.error || !view || pendingSave !== null;
  const accept = (fresh: ModelOptions) => { const value = launchDraft(fresh.saved); setDraft(value); setSaved(value); const values = tunedDraft(fresh.saved, fresh.extra_args ?? []); setTuned(values); setTunedSaved(values); revision.current = fresh.revision; };
  useEffect(() => { onDirty(dirty || settingsDirty); }, [dirty, settingsDirty, onDirty]);
  useEffect(() => {
    if (view && (!dirty || (pendingSave !== null && view.revision > pendingSave))) { accept(view); if (pendingSave !== null) setPendingSave(null); }
  }, [view, dirty, pendingSave]);
  useEffect(() => {
    if (last.current.revision !== model.revision) { void options.reload(); void extras.reload(); void context.reload(); }
    else if (last.current.state !== model.state) { void context.reload(); void extras.reload(); if (llama && !imported) void listed.reload(); }
    last.current = { revision: model.revision, state: model.state };
  }, [model.revision, model.state, options.reload, extras.reload, context.reload, listed.reload, llama, imported]);
  const juiced = extras.data?.defaults;
  const speed = view && llama && !imported ? speedState(tuned, view.effective_launch, view.saved, view.defaults, juiced?.sampler, juiced?.enabled ? juiced.entries : []) : null;
  const fullCache = !!speed && speed.flash !== "off" && [speed.k, speed.v].every((kind) => ["f16", "bf16", "f32"].includes(kind));
  useEffect(() => {
    const controller = new AbortController();
    const query = new URLSearchParams();
    if (/^\d+$/.test(draft.context.trim())) query.set("context_tokens", draft.context.trim());
    if (/^\d+$/.test(draft.gpu.trim())) query.set("gpu_layers", draft.gpu.trim());
    if (/^\d+$/.test(draft.slots?.trim() ?? "") && Number(draft.slots) > 0) query.set("parallel_slots", draft.slots!.trim());
    if (tuned.cache_type_k && tuned.cache_type_k === tuned.cache_type_v) query.set("kv_cache_type", tuned.cache_type_k);
    if (tuned.devices !== tunedSaved.devices && draft.gpu.trim() !== "0") query.set("devices", tuned.devices.trim());
    const timer = setTimeout(() => {
      const ask = async (values: URLSearchParams) => parseFit(await client.request(`models/${encodeURIComponent(model.id)}/fit${values.size ? `?${values}` : ""}`, undefined, controller.signal));
      void (async () => {
        try {
          const found = await ask(query);
          setFit(found); setSmallerCache(false);
          if (found.fits || !fullCache) return;
          query.set("kv_cache_type", "q8_0");
          const smaller = await ask(query).catch(() => null);
          if (!controller.signal.aborted) setSmallerCache(smaller?.fits === true);
        } catch { if (!controller.signal.aborted) { setFit(null); setSmallerCache(false); } }
      })();
    }, 250);
    return () => { clearTimeout(timer); controller.abort(); };
  }, [client, model.id, model.revision, model.loaded, draft.context, draft.gpu, draft.slots, tuned.cache_type_k, tuned.cache_type_v, tuned.devices, tunedSaved.devices, fullCache]);
  async function save() {
    if (!view || revision.current === null) return;
    setValidationError("");
    try {
      if (speed?.refused) throw new Error(speed.refused);
      const settings = { ...editedLaunchOptions(view, draft), ...(imported ? {} : tunedOptions(tuned, tunedFields(parseLaunchFields(view.launch_fields)))) };
      const extras = !imported && tuned.extra !== tunedSaved.extra ? { extra_args: splitArgs(tuned.extra) } : {};
      if (await mutate(`models/${encodeURIComponent(model.id)}/options`, { expected_revision: revision.current, options: settings, ...extras, ...(reload ? { apply: "reload" } : {}) }, reload ? `Saved launch settings and restarted ${model.id}.` : `Saved launch settings for ${model.id}.`)) setPendingSave(revision.current);
    } catch (error) { setValidationError((error as Error).message); }
  }
  async function cancel() {
    const fresh = await options.reload();
    if (fresh) { accept(fresh); setPendingSave(null); setValidationError(""); }
  }
  const trained = fit?.trained_context ?? observation?.declared?.training_context_tokens ?? null;
  const unified = /(^|\s)(--kv-unified|-kvu)(\s|$)/.test(tunedSaved.extra);
  const slotsOf = (value: string | undefined) => /^\d+$/.test(value?.trim() ?? "") && Number(value) > 0 ? Number(value) : view?.physical_slots ?? 1;
  const slotCount = slotsOf(draft.slots);
  const streams = (value: string | undefined) => imported || unified ? 1 : slotsOf(value);
  const whole = (value: string) => /^\d+$/.test(value.trim());
  const perRequest = (total: number) => Math.floor(total / streams(draft.slots));
  const contextInput = whole(draft.context) ? String(perRequest(Number(draft.context))) : draft.context;
  const resized = (slots: string) => whole(draft.context) ? String(perRequest(Number(draft.context)) * streams(slots)) : draft.context;
  const fitsUpTo = fit?.largest_context_that_fits ? (!imported && fit.streams > 1 ? Math.floor(fit.largest_context_that_fits / fit.streams / 1024) * 1024 || Math.floor(fit.largest_context_that_fits / fit.streams) : fit.largest_context_that_fits) : null;
  const running = imported ? observation?.applied?.launch?.context_tokens ?? null : observation ? servingContext(observation) : null;
  const slotRoom = !imported && !unified && whole(draft.context) ? fit?.largest_slots_that_fit ?? null : null;
  const fields = extras.data?.fields ?? null;
  const mtp = fields?.mtp?.effective === true;
  const gpuAll = draft.gpu.trim() === "" || Number(draft.gpu) >= 99;
  const type = pageType(model);
  const everyday = type === "chat";
  const settable = (llama && !imported) || !!view && view.engine_settings !== undefined;
  const engineFields = parseEngineSettings(view?.engine_settings);
  const visionSetting = llama && everyday ? engineFields?.fields.find((field) => field.key === "vision") : undefined;
  const launchFields = parseLaunchFields(view?.launch_fields);
  const llamaFields = tunedFields(launchFields);
  const engineSaved = view && !llama ? engineDraft(launchFields, view.image_defaults ?? view.asr_options) : {};
  const hidden = advanced || !view || imported ? [] : [
    ...(llama ? hiddenSettings(tuned, draft, everyday, llamaFields) : []),
    ...(llama && !everyday ? [["context", "context"], ["slots", "slots"]].flatMap(([key, label]) => fields?.[key!]?.set_by_operator ? [label!] : []) : []),
    ...(engineFields ? advancedSettings(engineFields) : []),
    ...launchFields.filter((field) => !field.common && engineSaved[field.key]).map((field) => field.label),
    ...(llama && extras.data?.defaults?.available && !extras.data.defaults.enabled ? ["Juiced defaults off"] : []),
  ];
  const alsoSet = hidden.length > 0 && <p className="field-help hidden-settings">Also set for this model: {hidden.join(", ")}. <button type="button" className="link-button" onClick={onAdvanced}>Show advanced</button></p>;
  const chosenBy = (key: string, edited: boolean) => edited ? "Not saved yet." : !fields?.[key] ? null : fields[key].set_by_operator ? "Set for this model." : "Chosen by Juiced.";
  const temperatureFrom = speed?.origin("temperature");
  const recipeTemperature = noThinkingTemperature(juiced);
  const restart = fields ? Object.values(fields).some((field) => field.restart_needed) : false;
  const contextFacts = view ? [trained ? `Max ${tokens(trained)}` : null, fitsUpTo && (!trained || fitsUpTo < trained) ? `fits up to ${tokens(fitsUpTo)}` : null, running ? `running ${tokens(running)}` : null, unified && slotCount > 1 ? `${slotCount} slots share it` : null].filter(Boolean).join(" · ") : "";
  return <section className="inspector-section launch-settings" aria-label="Context and launch profile">
    <div className="section-heading"><div className="page-title"><h3>Settings</h3><HelpTip label="Settings">Every setting has a working default. Settings that change how the engine starts restart a loaded model when you save. Turn on Advanced for the rest.</HelpTip></div></div>
    {options.error && <p role="alert" className="inline-error">{options.error}</p>}
    {llama && (model.active_requests > 0 || model.state === "loading" ? <p className="inline-warning">{model.state === "loading" ? "Loading. Settings unlock when it is ready." : "Requests are running. Settings unlock when they finish."}</p>
      : model.loaded && imported ? <p className="inline-warning">Unload the model to edit these.</p> : null)}
    {!view && !options.error && <p className="muted">Reading settings…</p>}
    {fit && <MemoryBar fit={fit} />}
    {llama && fit?.warnings.map((warning) => <p className="field-help" key={warning}>{warning}</p>)}
    {view && !llama && (view.provider === "stable-diffusion-cpp" || view.provider === "asr4all") && <EngineDefaults advanced={advanced} view={view} model={model} online={online} busy={busy} blockedByOther={policyDirty} onDirty={onDirty} mutate={mutate} />}
    {view && !llama && <LanguageRow model={model} disabled={busy || !online} mutate={mutate} />}
    {view && speaks(model) && <SpeechVoices key={model.id} model={model} client={client} disabled={busy || !online} mutate={mutate} />}
    {view && !llama && view.provider !== "stable-diffusion-cpp" && (view.provider !== "asr4all" || !advanced) && !takesLanguage(model) && !speaks(model) && !hasCommonSettings(view.engine_settings) && (!advanced || !settable) && <NothingToSet type={type} />}
    {view && llama && <form aria-label="Launch profile" onSubmit={(event) => { event.preventDefault(); void save(); }}>
      {(everyday || imported || advanced) && <CommonRow id="profile-context" label={imported ? "Context" : "Context per request"}
        tip="Auto picks the largest context that fits the memory budget at this slot count; Max uses the size the model was trained for. New models start at 32K or less."
        control={<div className="context-row">
          <input id="profile-context" aria-describedby="profile-context-note" inputMode="numeric" value={contextInput} disabled={blocked} placeholder={imported ? "Registered setting" : fitsUpTo ? `Auto · ${tokens(fitsUpTo)}` : "Engine default"} onChange={(event) => { const value = event.target.value; setDraft({ ...draft, context: whole(value) ? String(Number(value) * streams(draft.slots)) : value }); }} />
          <span className="muted">tokens</span>
          {fitsUpTo && <Button disabled={blocked} title="Largest context that fits the memory budget" onClick={() => setDraft({ ...draft, context: String(fitsUpTo * streams(draft.slots)) })}>Auto</Button>}
          {trained && <Button disabled={blocked} title="The context the model was trained for" onClick={() => setDraft({ ...draft, context: String(trained * streams(draft.slots)) })}>Max</Button>}
        </div>}
        origin={chosenBy("context", draft.context !== saved.context)}
        effect={<>How much conversation and files one request can hold. More reserves more memory.{contextFacts && <span className="context-facts">{contextFacts}</span>}</>} />}
      {smallerCache && !imported && <p className="inline-note" role="status"><span>This context fits with an 8-bit KV cache. It halves the cache's memory and can be a little slower.</span><Button disabled={blocked} onClick={() => setTuned({ ...tuned, cache_type_k: "q8_0", cache_type_v: "q8_0" })}>Use 8-bit</Button></p>}
      {!imported && (everyday || advanced) && <CommonRow id="profile-slots" label="Slots"
        tip="Each slot holds its own context, so memory grows with both. More requests wait up to 5 minutes for a free slot."
        control={<input id="profile-slots" aria-describedby="profile-slots-note" className="slots-input" inputMode="numeric" value={draft.slots ?? ""} disabled={blocked} placeholder={String(view.physical_slots)} onChange={(event) => setDraft({ ...draft, slots: event.target.value, context: resized(event.target.value) })} />}
        origin={chosenBy("slots", draft.slots !== saved.slots)}
        effect={<>Requests served at once. Two agents working together need two.{slotRoom !== null && ` ${slotRoom === 0 ? "None fit at this context." : `Up to ${slotRoom} fit at this context.`}`}</>} />}
      <ThinkingRow model={model} disabled={busy || !online} mutate={mutate} />
      <LanguageRow model={model} disabled={busy || !online} mutate={mutate} />
      {!imported && (everyday || advanced) && speed && <CommonRow id="profile-temperature" label="Temperature"
        tip={`Used when a request doesn't set its own. Empty keeps the model's or Juiced's default.${recipeTemperature ? " If you save a temperature, Juiced stops adding the recipe's values." : ""}`}
        control={<input id="profile-temperature" aria-describedby="profile-temperature-note" className="slots-input" inputMode="decimal" value={tuned.temperature} disabled={blocked} placeholder={inheritedTemperature(view, juiced) ?? "Default"} onChange={(event) => setTuned({ ...tuned, temperature: event.target.value })} />}
        origin={tuned.temperature !== tunedSaved.temperature ? "Not saved yet." : tuned.temperature.trim() ? "Set for this model." : [temperatureFrom ? `${temperatureFrom}.` : "Engine default.", recipeTemperature].filter(Boolean).join(" ")}
        effect="Lower repeats itself more exactly. Higher varies more." />}
      {llama && !imported && draft.gpu.trim() !== "0" && ((listed.data?.length ?? 0) > 1 || tuned.devices.trim() !== "") && <DevicePicker devices={listed.data ?? []} value={tuned.devices} disabled={blocked} onChange={(devices) => setTuned({ ...tuned, devices })} />}
      {!everyday && !imported && !advanced && !takesLanguage(model) && <NothingToSet type={type} />}
      {visionSetting && <ImageInputRow model={model} on={engineFields?.values.vision !== false} help={visionSetting.help} revision={revision.current ?? model.revision} disabled={blocked || dirty} mutate={mutate} />}
      {alsoSet}
      {speed?.refused && !advanced && <p role="alert" className="inline-error">{speed.refused}</p>}
      {imported && mtp && <p className="setting-status"><strong>Multi-token prediction</strong> on{extras.data?.mtp?.acceptance_rate != null ? ` · ${Math.round(extras.data.mtp.acceptance_rate * 100)}% of drafts accepted` : ""}</p>}
      {llama && !imported && (everyday || advanced) && extras.data?.defaults?.available && <JuicedDefaults model={model} client={client} defaults={extras.data.defaults} revision={revision.current ?? model.revision} disabled={blocked || dirty} advanced={advanced} mutate={mutate} />}
      {advanced && !imported && <div className="setting-line"><span className="field-label" id="gpu-label">Run on</span>
        <div className="segmented" role="radiogroup" aria-labelledby="gpu-label">{([["gpu", "GPU"], ["cpu", "CPU only"]] as const).map(([value, label]) => <button key={value} type="button" role="radio" aria-checked={value === "gpu" ? gpuAll || (Number(draft.gpu) > 0 && Number(draft.gpu) < 99) : draft.gpu.trim() === "0"} disabled={blocked} onClick={() => setDraft({ ...draft, gpu: value === "gpu" ? "" : "0" })}>{label}</button>)}</div></div>}
      {advanced && speed && <SpeedGroup draft={tuned} onChange={setTuned} speed={speed} acceptance={mtp ? extras.data?.mtp?.acceptance_rate ?? null : null} disabled={blocked} />}
      {advanced && !imported && <TunedGrid title="Generation defaults" help="Used when a request doesn't set its own value. Empty keeps the profile's argument, Juiced's or the model file's default, or llama.cpp's default." fields={llamaFields.filter((field) => field.section === "generation" && field.key !== "temperature")} note={juiced?.requestSampling?.state === "applied" ? "A recipe adds the sampler values listed under Juiced defaults to requests that set none. Saving any sampler value turns that off." : undefined} draft={tuned} onChange={setTuned} view={view} juiced={extras.data?.defaults} disabled={blocked} />}
      {advanced && !imported && <div className="setting-group"><div className="group-title"><span>Runtime</span><HelpTip label="Runtime">CPU threads, offload and batching. Changes apply when the engine next starts.</HelpTip></div><div className="profile-option-grid"><div><label htmlFor="profile-threads">Threads</label><input id="profile-threads" inputMode="numeric" value={draft.threads} disabled={blocked} placeholder="Engine default" onChange={(event) => setDraft({ ...draft, threads: event.target.value })} /></div><div><label htmlFor="profile-gpu">GPU layers</label><input id="profile-gpu" inputMode="numeric" value={draft.gpu} disabled={blocked} placeholder="All" onChange={(event) => setDraft({ ...draft, gpu: event.target.value })} /></div>
        {llamaFields.filter((field) => field.section === "runtime").map((field) => <TunedInput key={field.key} field={field} draft={tuned} onChange={setTuned} view={view} juiced={extras.data?.defaults} disabled={blocked} />)}</div></div>}
      {advanced && !imported && llama && <div className="setting-group"><div className="field-head"><label htmlFor="profile-extra">Extra arguments</label><HelpTip label="Extra arguments">Passed to llama-server after Juiced's own arguments, for example --no-mmap. Quote values that contain spaces. Settings above have their own fields; the host, port, model and cache paths stay with Juiced.</HelpTip></div>
        <textarea id="profile-extra" className="code-input" rows={Math.min(6, Math.max(2, Math.ceil(tuned.extra.length / 36) + 1))} spellCheck={false} value={tuned.extra} disabled={blocked} placeholder="None" onChange={(event) => setTuned({ ...tuned, extra: event.target.value })} /></div>}
      {restart && !dirty && <p className="inline-warning">Saved settings differ from the running engine. Reload the model to apply them.</p>}
      {policyDirty && <p className="inline-warning">Save or cancel the other change first.</p>}
      {dirty && revision.current !== model.revision && <p className="inline-warning">Another client changed this model. Your draft is kept; cancel it to see the latest.</p>}
      {validationError && <p role="alert" className="inline-error">{validationError}</p>}
      {pendingSave !== null && <p className="field-help">Saved. Reading the new settings…</p>}
      {llama && dirty && <div className="action-row wrap"><Button disabled={busy || !online || options.loading} onClick={() => void cancel()}>Cancel</Button><Button type="submit" variant="primary" disabled={blocked || (fit !== null && !fit.fits) || !!speed?.refused}>{reload ? "Save and reload" : "Save"}</Button></div>}
    </form>}
    {view && view.engine_settings !== undefined && !imported && <EngineSettings view={view} model={model} online={online} busy={busy} blockedByOther={policyDirty || dirty} advanced={advanced} without={visionSetting ? "vision" : undefined} onDirty={setSettingsDirty} mutate={mutate} />}
    {!llama && alsoSet}
    {view && extras.data?.companions && <CompanionList client={client} model={model.id} companions={extras.data.companions} disabled={!online || busy || dirty || settingsDirty} onChanged={loaded.reload} />}
    {advanced && fields && <div className="data-table provenance" role="table" aria-label="Setting sources">
      <div className="data-head" role="row"><span role="columnheader">Setting</span><span role="columnheader">Saved</span><span role="columnheader">Running</span><span role="columnheader">From</span></div>
      {fieldNames.filter(([key]) => fields[key]).map(([key, label]) => { const field = fields[key]!; return <div className="data-row" role="row" key={key}><span role="cell">{label}</span><span role="cell">{show(field.saved)}</span><span role="cell">{show(field.launched ?? field.effective)}{field.restart_needed && <span className="muted"> · restart</span>}</span><span role="cell" className="muted">{sourceNames[field.source] ?? field.source}</span></div>; })}
    </div>}
    {advanced && observation?.observed && <div className="slot-lines">{observation.observed.slots.map((slot) => <span key={slot.id} className="muted">Slot {slot.id}: {tokens(slot.context_tokens)} · {slot.is_processing ? "busy" : "idle"}</span>)}{servingContext(observation) && <span className="muted">Per request {tokens(servingContext(observation))}</span>}</div>}
  </section>;
}

/** Settings saved for this model that only Advanced shows, by name. */
export function hiddenSettings(tuned: TunedDraft, draft: LaunchDraft, everyday: boolean, fields: readonly SettingField[]): string[] {
  const names = new Set<string>();
  if (draft.gpu.trim() === "0") names.add("CPU only");
  else if (draft.gpu.trim() && Number(draft.gpu) < 99) names.add("GPU layers");
  if (draft.threads.trim()) names.add("threads");
  for (const field of fields) if (tuned[field.key].trim() && field.section !== "placement" && !(everyday && field.key === "temperature")) names.add(field.key.startsWith("cache_type") ? "KV cache" : field.label);
  if (tuned.extra.trim()) names.add("extra arguments");
  return [...names];
}

/** Engine settings with a value that only Advanced shows, by name. */
export function advancedSettings(settings: EngineSettingsView): string[] {
  const saved = settingsDraft(settings);
  return settings.fields.filter((field) => field.advanced && saved[field.key]).map((field) => field.label);
}

function ImageInputRow({ model, on, help, revision, disabled, mutate }: { model: Model; on: boolean; help: string; revision: number; disabled: boolean; mutate: Mutate }) {
  const save = (next: boolean) => void mutate(`models/${encodeURIComponent(model.id)}/options`, { expected_revision: revision, engine_settings: { vision: next ? null : false }, ...(model.loaded ? { apply: "reload" } : {}) }, next ? `${model.id} reads images.` : `${model.id} runs as text only.`);
  return <CommonRow label="Image input" tip={help} control={<Switch checked={on} label="Image input" disabled={disabled} onChange={save} />}
    origin={on ? "Chosen by Juiced." : "Set for this model."}
    effect={`Lets it read images. Turn it off to save memory. Saves as you choose${model.loaded ? " and restarts the model" : ""}.`} />;
}

const hasCommonSettings = (value: unknown) => parseEngineSettings(value)?.fields.some((field) => !field.advanced) === true;
const inheritedTemperature = (view: ModelOptions, juiced: ModelDefaults | null | undefined) => resolve("temperature", unsaved(view.effective_launch, view.saved), view.defaults, juiced?.sampler, juiced?.enabled ? juiced.entries : [])?.value;

function NothingToSet({ type }: { type: ReturnType<typeof pageType> }) {
  return <p className="field-help">Nothing to set up. {type === "transcription" ? "This engine takes no language setting." : type === "audio" ? "Length, seed and quality are chosen with each request." : type === "videos" ? "Size, length and steps are chosen with each request." : type === "3d" ? "Resolution and seed are chosen with each request." : ""}</p>;
}

function TunedInput({ field, draft, onChange, view, juiced, disabled, tip = true }: { field: SettingField; draft: TunedDraft; onChange: (draft: TunedDraft) => void; view: ModelOptions; juiced?: ModelDefaults | null; disabled: boolean; tip?: boolean }) {
  const id = `profile-${field.key}`;
  const empty = fallback(field.key, unsaved(view.effective_launch, view.saved), view.defaults, juiced?.sampler, juiced?.enabled ? juiced.entries : []);
  return <div>
    <div className="field-head"><label htmlFor={id}>{field.label}</label>{tip && <HelpTip label={field.label}>{field.help}</HelpTip>}</div>
    {field.kind === "choice"
      ? <select id={id} value={draft[field.key]} disabled={disabled} onChange={(event) => onChange({ ...draft, [field.key]: event.target.value })}><option value="">{empty}</option>{field.choices!.map((choice) => <option key={choice} value={choice}>{choice}</option>)}</select>
      : <input id={id} inputMode={field.kind === "decimal" ? "decimal" : "numeric"} value={draft[field.key]} disabled={disabled} placeholder={empty} onChange={(event) => onChange({ ...draft, [field.key]: event.target.value })} />}
  </div>;
}

function DevicePicker({ devices, value, disabled, onChange }: { devices: BackendDevice[]; value: string; disabled: boolean; onChange: (value: string) => void }) {
  const saved = value.trim();
  const named = saved && saved !== "none" ? saved.split(",").map((name) => name.trim()) : [];
  const known = saved ? named.filter((name) => devices.some((device) => device.name === name)) : devices.map((device) => device.name);
  const missing = named.filter((name) => !devices.some((device) => device.name === name));
  const reset = <button type="button" className="link-button" onClick={() => onChange("")}>Use every device</button>;
  return <fieldset className="setting-group device-picker" disabled={disabled} aria-label="Devices"><legend className="group-title"><span>Devices</span><HelpTip label="Devices">Where the model's weights and context go. With several devices, llama.cpp splits the model across the ones chosen, by their free memory. Uncheck a device to leave it free for other models. Changes apply when the engine next starts.</HelpTip></legend>
    {saved === "none" ? <p className="field-help">Saved to use no device, so it runs on the CPU. {reset}</p>
      : devices.length > 1 && devices.map((device) => { const on = known.includes(device.name); const last = on && known.length === 1; return <label key={device.name} className="device-option"><input type="checkbox" checked={on} disabled={last} aria-describedby={last ? "devices-last" : undefined} onChange={() => onChange(chosenDevices(devices, on ? known.filter((name) => name !== device.name) : [...known, device.name]))} /><span><strong>{device.name}</strong> {device.description}</span><span className="field-help">{bytes(device.free_bytes)} free of {bytes(device.total_bytes)}</span></label>; })}
    {saved !== "none" && devices.length > 1 && known.length === 1 && <p id="devices-last" className="field-help">At least one device stays chosen. For no GPU, set Run on to CPU only.</p>}
    {missing.length > 0 && <p role="status" className="inline-warning">{missing.length === 1 ? `${missing[0]} is` : `${missing.join(" and ")} are`} saved for this model but not on this machine now, so the engine won't start. Your next change here removes {missing.length === 1 ? "it" : "them"}, or {reset}</p>}
  </fieldset>;
}

function SpeedGroup({ draft, onChange, speed, acceptance, disabled }: { draft: TunedDraft; onChange: (draft: TunedDraft) => void; speed: Speed; acceptance: number | null; disabled: boolean }) {
  const focusLater = (selector: string) => requestAnimationFrame(() => document.querySelector<HTMLElement>(selector)?.focus());
  const origin = (keys: TunedKey[], focus: string) => {
    if (keys.some((key) => draft[key].trim())) return <span className="field-help">Set for this model · <button type="button" className="link-button" disabled={disabled} onClick={() => { onChange({ ...draft, ...Object.fromEntries(keys.map((key) => [key, ""])) }); focusLater(focus); }}>Use default</button></span>;
    const from = speed.origin(keys[0]);
    return from ? <span className="field-help">{from}</span> : null;
  };
  const kvPicked = speed.k === speed.v && kvChoices.some(([choice]) => choice === speed.k) ? speed.k : "";
  const segments = (id: string, choices: readonly (readonly [string, string])[], current: string, pick: (value: string) => void, describedBy?: string) => <div className="segmented" role="radiogroup" aria-labelledby={id} aria-describedby={describedBy}>{choices.map(([choice, text]) => <button key={choice} type="button" role="radio" aria-checked={current === choice} disabled={disabled} onClick={() => pick(choice)}>{text}</button>)}</div>;
  const row = (label: ReactNode, control: ReactNode, keys: TunedKey[], focus: string, tip: ReactNode, note?: ReactNode, after?: ReactNode) => <div className="speed-line"><span className="speed-label">{label}</span><span className="speed-control">{control}</span><span className="speed-origin">{note}{origin(keys, focus)}</span><span className="speed-tip">{tip}</span>{after}</div>;
  return <div className="setting-group speed-settings"><div className="group-title"><span>Speed and memory</span><HelpTip label="Speed and memory">Changes apply when the engine next starts. A line under a setting says when Juiced, the model or its launch arguments chose the value; Use default goes back to that choice.</HelpTip></div>
    {row(<span className="field-label" id="kv-label">KV cache</span>, segments("kv-label", kvChoices, kvPicked, (choice) => onChange({ ...draft, cache_type_k: choice, cache_type_v: choice })), ["cache_type_k", "cache_type_v"], '[aria-labelledby="kv-label"] [role="radio"]', <HelpTip label="KV cache">Memory that holds each request's context. 8-bit halves it and 4-bit quarters it, so more context or slots fit. 8-bit usually measures the same quality as 16-bit; 4-bit loses a little. Set the key and value caches separately in Advanced.</HelpTip>, kvPicked ? null : <span className="field-help">K {speed.k}, V {speed.v}{speed.origin("cache_type_k") || draft.cache_type_k || draft.cache_type_v ? " · " : ""}</span>)}
    {row(<span className="field-label" id="fa-label">Flash attention</span>, segments("fa-label", [["auto", "Auto"], ["on", "On"], ["off", "Off"]], speed.flash, (choice) => onChange({ ...draft, flash_attention: choice }), speed.refused ? "speed-conflict" : undefined), ["flash_attention"], '[aria-labelledby="fa-label"] [aria-checked="true"]', <HelpTip label="Flash attention">Computes attention exactly, in less memory and usually faster. It doesn't change replies. Auto turns it on where the GPU backend supports it.</HelpTip>, null, speed.refused ? <p id="speed-conflict" role="alert" className="inline-error speed-error">{speed.refused}</p> : null)}
    {row(<label className="field-label" htmlFor="profile-ubatch_size">Prompt batch</label>, <><input id="profile-ubatch_size" className="slots-input" inputMode="numeric" value={draft.ubatch_size} disabled={disabled} placeholder={speed.ubatch ?? "Engine default"} onChange={(event) => onChange({ ...draft, ubatch_size: event.target.value })} /><span className="muted">tokens</span></>, ["ubatch_size"], "#profile-ubatch_size", <HelpTip label="Prompt batch">Prompt tokens read at once. Larger reads long prompts faster on a GPU and uses more memory while reading. It can't exceed the batch limit in Advanced.</HelpTip>)}
    {speed.kind && row(<span className="field-label" id="draft-label">Draft ahead</span>, <Switch checked={speed.speculative !== "none"} label="Draft ahead" disabled={disabled} onChange={(on) => onChange({ ...draft, speculative: draftToggle(speed, on) })} />, ["speculative"], '[role="switch"][aria-label="Draft ahead"]', <HelpTip label="Draft ahead">Speculative decoding: the model's MTP head or an attached drafter guesses several tokens, then the model checks them in one step. Replies are the same; chat is often a third faster. Turn it off to save a little memory.</HelpTip>, acceptance !== null ? <span className="field-help">{Math.round(acceptance * 100)}% of drafts accepted{draft.speculative.trim() || speed.origin("speculative") ? " · " : ""}</span> : null)}
  </div>;
}

function TunedGrid({ title, help, note, fields, draft, onChange, view, juiced, disabled }: { title: string; help: string; note?: string; fields: SettingField[]; draft: TunedDraft; onChange: (draft: TunedDraft) => void; view: ModelOptions; juiced?: ModelDefaults | null; disabled: boolean }) {
  return <div className="setting-group"><div className="group-title"><span>{title}</span><HelpTip label={title}><p>{help}</p>{fields.map((field) => <p key={field.key}><strong>{field.label}.</strong> {field.help}</p>)}</HelpTip></div>
    {note && <p className="field-help">{note}</p>}
    <div className="profile-option-grid">{fields.map((field) => <TunedInput key={field.key} field={field} draft={draft} onChange={onChange} view={view} juiced={juiced} disabled={disabled} tip={false} />)}</div></div>;
}

function readSeen(key: string) { try { return localStorage.getItem(key); } catch { return null; } }
function writeSeen(key: string, value: string) { try { localStorage.setItem(key, value); } catch { /* Storage can be unavailable in private sessions. */ } }

/** What Juiced adds to this model's launch, with a per-client note when a release changes it. */
function JuicedDefaults({ model, client, defaults, revision, disabled, advanced, mutate }: { model: Model; client: Client; defaults: ModelDefaults; revision: number; disabled: boolean; advanced: boolean; mutate: Mutate }) {
  const key = `juiced.defaultsSeen.${model.id}`;
  const [seen, setSeen] = useState(() => readSeen(key));
  useEffect(() => {
    if (seen !== null || !defaults.enabled) return;
    const current = appliedKey(defaults); writeSeen(key, current); setSeen(current);
  }, [seen, defaults, key]);
  const [tune, setTune] = useState<TuneView>({ state: "idle", candidates: [] });
  const tunePath = `models/${encodeURIComponent(model.id)}/tune`;
  useEffect(() => {
    let cancelled = false, timer = 0;
    const poll = async () => {
      try {
        const view = parseTune(await client.request<unknown>(tunePath));
        if (cancelled) return;
        setTune((previous) => { if (previous.state === "running" && view.state === "done") { notify(view.arguments?.length ? `Tune kept ${view.arguments.join(" ")} for ${model.id}.` : `Tune found nothing faster than ${model.id}'s current settings.`); if (view.warning) notify(view.warning, "error"); } if (previous.state === "running" && view.state === "failed") notify(view.error ?? "Tune failed.", "error"); return view; });
        if (view.state === "running") timer = window.setTimeout(() => void poll(), 2000);
      } catch { /* The tune view is optional. */ }
    };
    void poll();
    return () => { cancelled = true; window.clearTimeout(timer); };
  }, [client, tunePath, model.id, tune.state === "running", defaults.tunedTrial]);
  const startTune = async () => {
    try { setTune(parseTune(await client.request<unknown>(tunePath, {}))); } catch (error) { notify(error instanceof Error ? error.message : "Tune could not start.", "error"); }
  };
  const together = tune.candidates.some((candidate) => candidate.speed.together_tps !== null);
  const tuned = defaults.tunedStale || defaults.tunedTrial || defaults.entries.some((entry) => entry.source === "tuned");
  const clearTuned = () => void mutate(`models/${encodeURIComponent(model.id)}/options`, { expected_revision: revision, clear_tuned: true, ...(model.loaded ? { apply: "reload" } : {}) }, `Cleared the tuned settings for ${model.id}.`);
  const shown = defaults.entries.filter((entry) => entry.source !== "juiced" && entry.state !== "shadowed");
  const sampling = defaults.requestSampling;
  const samplerSets = sampling ? ([["When it thinks", sampling.thinking], ["Without thinking", sampling.no_thinking]] as const).filter(([, values]) => values !== null) : [];
  const elsewhere = elsewhereNote(defaults);
  const stateNote = (state: string) => state === "overridden" ? " · your setting wins" : state === "off" ? " · off" : "";
  const changed = changedSince(defaults, seen);
  const acknowledge = () => { const current = appliedKey(defaults); writeSeen(key, current); setSeen(current); };
  const toggle = (enabled: boolean) => void mutate(`models/${encodeURIComponent(model.id)}/options`, { expected_revision: revision, juiced_defaults: enabled, ...(model.loaded ? { apply: "reload" } : {}) }, enabled ? `Juiced defaults are on for ${model.id}.` : `Juiced defaults are off for ${model.id}.`).then((saved) => { if (saved) acknowledge(); });
  if (!advanced && !defaults.enabled) return null;
  return <div className="setting-group juiced-defaults">
    {!advanced && <div className="group-title"><span>Speed</span></div>}
    {advanced && <div className="group-title"><span>Juiced defaults</span><HelpTip label="Juiced defaults">Arguments Juiced adds when the model starts: recipes for this model, what its file declares (such as an MTP head), and native Juiced's defaults for its family. Your own settings and extra arguments always win. {model.loaded ? "Turning this on or off restarts the model." : "Changes apply when the model next loads."}</HelpTip>
      <Switch checked={defaults.enabled} label="Use Juiced defaults" disabled={disabled} onChange={toggle} /></div>}
    {changed.length > 0 && <div className="inline-note" role="status"><span>Juiced now also adds <code>{changed.join(" · ")}</code> at launch.</span><span className="action-row"><Button variant="ghost" onClick={acknowledge}>OK</Button><Button variant="ghost" disabled={disabled} onClick={() => toggle(false)}>Turn off</Button></span></div>}
    {advanced && (shown.length + samplerSets.length === 0 ? <p className="field-help">None for this model.</p>
      : <ul className="defaults-list">{shown.map((entry) => <li key={`${entry.source}${entry.flag}`} className={entry.state === "applied" ? undefined : "muted"}><code>{argument(entry)}</code><span className="muted">{entryLabel(entry)}{stateNote(entry.state)}</span><HelpTip label={argument(entry)}>{entry.reason} {evidenceNote(entry.evidence, defaults.engineBuild)}</HelpTip></li>)}
        {sampling && samplerSets.map(([when, values]) => <li key={when} className={sampling.state === "applied" ? undefined : "muted"}><span>{when}: {samplerText(values!)}</span><span className="muted">{evidenceLabels[sampling.evidence.kind]}{stateNote(sampling.state)}</span><HelpTip label={`${when}: sampler values`}>{sampling.reason} Juiced adds these to a request that sets no sampler value of its own. {evidenceNote(sampling.evidence, defaults.engineBuild)}</HelpTip></li>)}</ul>)}
    {elsewhere && tune.state !== "running" && <p className="field-help">{elsewhere}</p>}
    {defaults.tunedTrial && tune.state !== "running" && <p className="field-help">A Tune trial is still applied. Clear tuned removes it; otherwise Juiced restores the earlier result at the next service start.</p>}
    {defaults.tunedStale && tune.state !== "running" && <p className="field-help">Tune results are from another engine version and aren't used. Tune again.</p>}
    {tune.state === "running" && <p className="field-help" role="status">Tuning: {tune.step ?? "starting"}…</p>}
    {tune.state === "failed" && tune.error && <p className="inline-error">{tune.error}</p>}
    {tune.candidates.length > 0 && <div className={`data-table tune-table${together ? " with-together" : ""}`} role="table" aria-label="Tune measurements"><div className="data-head" role="row"><span role="columnheader">Tried</span><span role="columnheader" className="numeric">Prompt</span><span role="columnheader" className="numeric">Chat</span><span role="columnheader" className="numeric">Rewrite</span>{together && <span role="columnheader" className="numeric" aria-label="All slots: chat tokens per second added up across every slot busy at once">All slots</span>}</div>
      {tune.candidates.map((candidate) => <div className="data-row" role="row" key={candidate.label}><span role="cell">{candidate.label}{candidate.wrong.length > 0 && <span className="tune-wrong">Wrong {candidate.wrong.join(", ")}</span>}</span><span role="cell" className="numeric">{Math.round(candidate.speed.prefill_tps)}</span><span role="cell" className="numeric">{candidate.speed.decode_tps.toFixed(1)}</span><span role="cell" className="numeric">{candidate.speed.rewrite_tps.toFixed(1)}</span>{together && <span role="cell" className="numeric">{candidate.speed.together_tps?.toFixed(1) ?? "—"}</span>}</div>)}</div>}
    <div className="action-row"><Button disabled={disabled || tune.state === "running" || model.policy === "disabled" || !defaults.enabled} onClick={() => void startTune()}>{tune.state === "running" ? "Tuning…" : "Tune for this machine"}</Button>{tuned && <Button variant="ghost" disabled={disabled || tune.state === "running"} onClick={clearTuned}>Clear tuned</Button>}<HelpTip label="Tune">Tries a larger prompt batch, flash attention and speculative decoding on this machine, measuring prompt, chat and code-rewrite speed (tokens per second) and, with more than one slot, chat speed with every slot busy. It keeps a change only when it is clearly faster, doesn't slow busy slots, and still answers its test questions correctly, and never changes your saved settings. Takes a few minutes and reloads the model several times.</HelpTip></div>
  </div>;
}

function EngineDefaults({ advanced, view, model, online, busy, blockedByOther, onDirty, mutate }: { advanced: boolean; view: ModelOptions; model: Model; online: boolean; busy: boolean; blockedByOther: boolean; onDirty: (dirty: boolean) => void; mutate: Mutate }) {
  const image = view.provider === "stable-diffusion-cpp";
  const fields = parseLaunchFields(view.launch_fields);
  const values = image ? view.image_defaults : view.asr_options;
  const saved = engineDraft(fields, values);
  const [draft, setDraft] = useState(saved);
  const [error, setError] = useState("");
  const base = useRef({ revision: view.revision, saved });
  if (base.current.revision !== view.revision) base.current = { revision: view.revision, saved };
  const dirty = fields.some((field) => (draft[field.key] ?? "") !== (base.current.saved[field.key] ?? ""));
  useEffect(() => { onDirty(dirty); }, [dirty, onDirty]);
  useEffect(() => { if (!dirty) setDraft(base.current.saved); }, [view.revision]);
  const reload = model.loaded;
  const blocked = !online || busy || blockedByOther || model.state === "loading" || model.active_requests > 0;
  const title = image ? "Image defaults" : "Speech options";
  const shown = fields.filter((field) => advanced || field.common || (draft[field.key] ?? "") !== (base.current.saved[field.key] ?? ""));
  async function save() {
    setError("");
    try {
      const patch = enginePatch(fields, base.current.saved, draft);
      if (await mutate(`models/${encodeURIComponent(model.id)}/options`, { expected_revision: view.revision, [image ? "image_defaults" : "asr_options"]: patch, ...(reload ? { apply: "reload" } : {}) }, reload ? `Saved ${title.toLowerCase()} and restarted ${model.id}.` : `Saved ${title.toLowerCase()} for ${model.id}.`)) base.current = { revision: -1, saved: draft };
    } catch (failure) { setError((failure as Error).message); }
  }
  if (shown.length === 0) return null;
  return <form className="engine-defaults" aria-label={title} onSubmit={(event) => { event.preventDefault(); void save(); }}>
    <div className="group-title"><span>{title}</span><HelpTip label={title}>{image ? "The engine starts with these and uses them for every image request that doesn't set its own. Empty uses the engine default." : "Passed to the transcription engine when it starts. Empty uses the engine default."}</HelpTip></div>
    <div className="profile-option-grid">{shown.map((field) => <div key={field.key}>
      <div className="field-head"><label htmlFor={`engine-${field.key}`}>{field.label}</label><HelpTip label={field.label}>{field.help}</HelpTip></div>
      <input id={`engine-${field.key}`} inputMode={field.kind === "name" ? "text" : field.kind === "decimal" ? "decimal" : "numeric"} value={draft[field.key] ?? ""} disabled={blocked} placeholder="Engine default" onChange={(event) => setDraft({ ...draft, [field.key]: event.target.value })} />
    </div>)}</div>
    {image && !advanced && <p className="field-help">Larger images take longer and more memory. More steps are slower; turbo models need few.</p>}
    {error && <p role="alert" className="inline-error">{error}</p>}
    {dirty && <div className="action-row wrap"><Button disabled={busy} onClick={() => { setDraft(base.current.saved); setError(""); }}>Cancel</Button><Button type="submit" variant="primary" disabled={blocked}>{reload ? "Save and reload" : "Save"}</Button></div>}
  </form>;
}
