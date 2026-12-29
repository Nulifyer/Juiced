import { useEffect, useMemo, useRef, useState } from "react";
import type { Model } from "./domain";
import type { Mutate } from "./Models";
import type { ModelOptions } from "./profiles";
import { parseEngineSettings, settingsDraft, settingsPatch, type SettingField, type SettingsDraft } from "./engineSettingsData";
import { Button, HelpTip } from "./ui";

function Input({ field, value, disabled, onChange }: { field: SettingField; value: string; disabled: boolean; onChange: (value: string) => void }) {
  const id = `engine-setting-${field.key}`;
  if (field.kind === "switch") return <div className="segmented" role="radiogroup" aria-labelledby={`${id}-label`}>{([["", "Default"], ["on", "On"], ["off", "Off"]] as const).map(([option, label]) =>
    <button key={option} type="button" role="radio" aria-checked={value === option} disabled={disabled} onClick={() => onChange(option)}>{label}</button>)}</div>;
  if (field.kind === "choice") return <select id={id} value={value} disabled={disabled} onChange={(event) => onChange(event.target.value)}><option value="">Engine default</option>{field.choices?.map((choice) => <option key={choice} value={choice}>{choice}</option>)}</select>;
  return <div className="context-row"><input id={id} inputMode={field.kind === "count" ? "numeric" : "decimal"} value={value} disabled={disabled} placeholder="Engine default" onChange={(event) => onChange(event.target.value)} />{field.kind === "bytes" && <span className="muted">GiB</span>}</div>;
}

/** Launch settings for any engine that declares them: context, KV cache, prompt caching, batching and sampling. */
export function EngineSettings({ view, model, online, busy, blockedByOther, advanced, without, onDirty, mutate }: { view: ModelOptions; model: Model; online: boolean; busy: boolean; blockedByOther: boolean; advanced: boolean; without?: string; onDirty: (dirty: boolean) => void; mutate: Mutate }) {
  const settings = useMemo(() => parseEngineSettings(view.engine_settings), [view.engine_settings]);
  const saved = useMemo(() => settings ? settingsDraft(settings) : {}, [settings]);
  const [draft, setDraft] = useState<SettingsDraft>(saved);
  const [error, setError] = useState("");
  const base = useRef({ revision: view.revision, saved });
  if (base.current.revision !== view.revision) base.current = { revision: view.revision, saved };
  const dirty = !!settings && settings.fields.some((field) => (draft[field.key] ?? "") !== (base.current.saved[field.key] ?? ""));
  useEffect(() => { onDirty(dirty); }, [dirty, onDirty]);
  useEffect(() => { if (!dirty) setDraft(base.current.saved); }, [view.revision]);
  if (!settings || settings.fields.length === 0) return null;
  const reload = model.loaded;
  const blocked = !online || busy || blockedByOther || model.state === "loading" || model.active_requests > 0;
  async function save() {
    setError("");
    try {
      const patch = settingsPatch(settings!, base.current.saved, draft);
      if (await mutate(`models/${encodeURIComponent(model.id)}/options`, { expected_revision: view.revision, engine_settings: patch, ...(reload ? { apply: "reload" } : {}) }, reload ? `Saved launch settings and restarted ${model.id}.` : `Saved launch settings for ${model.id}.`)) base.current = { revision: -1, saved: draft };
    } catch (failure) { setError((failure as Error).message); }
  }
  const shown = settings.fields.filter((field) => field.key !== without && (advanced || !field.advanced || (draft[field.key] ?? "") !== (base.current.saved[field.key] ?? "")));
  if (shown.length === 0) return null;
  return <form className="engine-defaults engine-settings" aria-label="Engine launch settings" onSubmit={(event) => { event.preventDefault(); void save(); }}>
    {model.active_requests > 0 && view.provider !== "llama-cpp" && <p className="inline-warning">Requests are running. Settings unlock when they finish.</p>}
    {settings.groups.map((group) => {
      const fields = shown.filter((field) => field.group === group.id);
      if (fields.length === 0) return null;
      return <fieldset key={group.id} className="engine-settings-group"><legend className="group-title">{group.label}</legend>
        <div className="profile-option-grid">{fields.map((field) => <div key={field.key}>
          <div className="field-head"><label id={`engine-setting-${field.key}-label`} htmlFor={`engine-setting-${field.key}`}>{field.label}</label><HelpTip label={field.label}>{field.help}</HelpTip></div>
          <Input field={field} value={draft[field.key] ?? ""} disabled={blocked} onChange={(value) => setDraft({ ...draft, [field.key]: value })} />
        </div>)}</div>
      </fieldset>;
    })}
    {error && <p role="alert" className="inline-error">{error}</p>}
    {dirty && <div className="action-row wrap"><Button disabled={busy} onClick={() => { setDraft(base.current.saved); setError(""); }}>Cancel</Button><Button type="submit" variant="primary" disabled={blocked}>{reload ? "Save and reload" : "Save"}</Button></div>}
  </form>;
}
