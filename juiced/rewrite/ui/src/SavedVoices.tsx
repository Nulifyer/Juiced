import { useEffect, useRef, useState } from "react";
import type { Client } from "./api";
import type { Model } from "./domain";
import type { Mutate } from "./Models";
import { CommonRow } from "./RequestDefaults";
import { VoiceSelect } from "./VoiceSelect";
import { descriptionFits, mixVoices, parseVoiceRow, splitMix, voiceMeaning, voiceNameProblem } from "./voices";
import { Button, HelpTip } from "./ui";
import { notify } from "./toast";
import { useResource } from "./useResource";

export const speaks = (model: Model) => model.operations.includes("audio/speech");

type Draft = { editing: string | null; name: string; first: string; second: string; share: number; description: string };
const blank: Draft = { editing: null, name: "", first: "", second: "", share: 5, description: "" };
const sample = "Good evening. The kitchen light is on, and dinner is almost ready.";

/** Plays an unsaved voice, so a mix or a description can be tuned by ear. */
function Listen({ model, client, voice, disabled }: { model: Model; client: Client; voice: string; disabled: boolean }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [url, setUrl] = useState("");
  const request = useRef<AbortController | null>(null);
  useEffect(() => () => request.current?.abort(), []);
  useEffect(() => () => { if (url) URL.revokeObjectURL(url); }, [url]);
  useEffect(() => { request.current?.abort(); setUrl(""); setError(""); }, [voice]);
  const play = async () => {
    const controller = new AbortController(); request.current = controller;
    setBusy(true); setError(""); setUrl("");
    try {
      const blob = await client.binary("audio/speech", { model: model.id, input: sample, voice, response_format: "wav" }, controller.signal);
      if (!controller.signal.aborted) setUrl(URL.createObjectURL(blob));
    } catch (caught) { if (!controller.signal.aborted) setError(caught instanceof Error ? caught.message : "Speech failed."); }
    finally { if (request.current === controller) setBusy(false); }
  };
  const off = model.policy === "disabled";
  return <div className="voice-listen">
    <div className="action-row"><Button disabled={disabled || busy || !voice || off} onClick={() => void play()}>{busy ? "Preparing…" : "Listen"}</Button>{(off || !model.loaded) && <span className="field-help">{off ? "Enable the model to hear it." : "Loads the model first."}</span>}</div>
    {error && <p role="alert" className="inline-error">{error}</p>}
    {url && <audio controls autoPlay src={url} aria-label="Voice sample" />}
  </div>;
}

export function SpeechVoices({ model, client, disabled, mutate }: { model: Model; client: Client; disabled: boolean; mutate: Mutate }) {
  const voices = useResource(client, `juiced/voices?model=${encodeURIComponent(model.id)}`, parseVoiceRow, 0);
  const [busy, setBusy] = useState(false);
  const [draft, setDraft] = useState<Draft | null>(null);
  const section = useRef<HTMLElement>(null);
  const row = voices.data;
  const list = row?.list ?? [];
  const saved = Object.entries(model.saved_voices ?? {});
  const described = model.engine !== "kokoros";
  const usual = described ? null : list.includes("af_heart") ? "af_heart" : list[0];
  const blocked = disabled || busy;
  const problem = voices.error || row?.error || "";
  const [refocus, setRefocus] = useState(false);
  const focusNew = () => setRefocus(true);
  // The button stays disabled until the save and its reload settle, and a disabled button can't take focus.
  useEffect(() => {
    const active = document.activeElement;
    if (refocus && active && active !== document.body && !section.current?.contains(active)) { setRefocus(false); return; }
    const button = section.current?.querySelector<HTMLButtonElement>(".saved-voices-head > .button");
    if (refocus && button && !button.disabled) { button.focus(); setRefocus(false); }
  });
  const save = async (change: { voice?: string | null; voices?: Record<string, string | null> }, success: string) => {
    setBusy(true);
    try { return await mutate(`models/${encodeURIComponent(model.id)}/request-defaults`, change, success); } finally { setBusy(false); }
  };
  const close = () => { setDraft(null); focusNew(); };
  const name = draft?.name.trim() ?? "";
  const nameProblem = draft && !draft.editing ? voiceNameProblem(name, list) : null;
  const replaces = draft && !draft.editing ? saved.find(([other]) => other.toLowerCase() === name.toLowerCase())?.[0] : undefined;
  const long = !!draft && !descriptionFits(draft.description);
  const meaning = !draft ? "" : described ? draft.description.trim() : draft.first ? mixVoices(draft.first, draft.second, draft.share) : "";
  const ready = !!name && !nameProblem && !!meaning && !long && !blocked;
  const add = async () => { if (await save({ voices: { [name]: meaning } }, `Saved the voice ${name}.`)) close(); };
  const remove = async (gone: string, voice: string) => {
    const wasDefault = model.default_voice === gone;
    if (!await save({ voices: { [gone]: null } }, "")) return;
    focusNew();
    notify(wasDefault ? `Removed the voice ${gone}. ${model.id} speaks with its default voice.` : `Removed the voice ${gone}.`, "success", { label: "Undo", run: () => void save({ voices: { [gone]: voice }, ...(wasDefault ? { voice: gone } : {}) }, `Put the voice ${gone} back.`) });
  };
  const edit = (editing: string, voice: string) => setDraft({ ...blank, editing, name: editing, ...(described ? { description: voice } : splitMix(voice)) });
  return <>
    <CommonRow id="default-voice" label="Voice"
      tip="Applies when a request doesn't name a voice, and to Home Assistant unless it, or Connect → Wyoming, names another voice. It applies from the next request, without a reload."
      control={<VoiceSelect id="default-voice" aria-describedby="default-voice-note" voices={list} aliases={row?.aliases} value={model.default_voice ?? ""} disabled={blocked || !row} placeholder={voices.error ? "Voices unavailable" : "Loading voices…"} leading={[["", usual ? `Default (${usual})` : "Default"], ...saved.map(([name]): [string, string] => [name, name])]} onChange={(voice) => void save({ voice: voice || null }, voice ? `${model.id} speaks as ${voiceMeaning(voice)}.` : `${model.id} speaks with its default voice.`)} />}
      origin={model.default_voice ? "Set for this model." : described ? "Chosen by the engine." : "Juiced default."}
      effect="The voice used when a request doesn't name one. Hear voices in Test services. Saves as you choose." />
    {problem && <p role="alert" className="inline-error">{problem}</p>}
    <section className="saved-voices" aria-label="Saved voices" ref={section}>
      <div className="saved-voices-head"><span className="field-label">Saved voices</span><HelpTip label="Saved voices">{described ? "A name for a voice you describe in words." : "A name for a voice or a mix of two."} Any client can send the name as its voice, and Home Assistant lists it.</HelpTip>
        <Button disabled={blocked || !row || !!problem || !!draft} onClick={() => setDraft(blank)}>New voice</Button></div>
      {saved.length > 0 && <ul>{saved.map(([name, voice]) => <li key={name}><span><strong>{name}</strong> <span className="muted">{voiceMeaning(voice)}</span></span><span className="saved-voice-actions">{(described || splitMix(voice)) && <Button disabled={blocked || !!draft || !!problem} aria-label={`Edit ${name}`} onClick={() => edit(name, voice)}>Edit</Button>}<Button disabled={blocked || !!draft} aria-label={`Remove ${name}`} onClick={() => void remove(name, voice)}>Remove</Button></span></li>)}</ul>}
      {saved.length === 0 && !draft && <p className="field-help">{described ? "Describe a voice once and use it by name." : "Name a voice, or mix two into a new one."}</p>}
      {draft && <form aria-labelledby="voice-form-title" onSubmit={(event) => { event.preventDefault(); if (ready) void add(); }}>
        <h4 id="voice-form-title">{draft.editing ? `Edit ${draft.editing}` : "New voice"}</h4>
        {!draft.editing && <div><label htmlFor="voice-name">Name</label><input id="voice-name" autoFocus value={draft.name} maxLength={64} disabled={blocked} placeholder="A name, such as Kitchen" aria-invalid={!!nameProblem} aria-describedby="voice-name-note" onChange={(event) => setDraft({ ...draft, name: event.target.value })} /><p id="voice-name-note" role="status" className={nameProblem ? "inline-error" : "field-help"}>{nameProblem ?? (replaces ? `Replaces the saved voice ${replaces}.` : "")}</p></div>}
        {described
          ? <div><label htmlFor="voice-description">Description</label><textarea id="voice-description" autoFocus={!!draft.editing} rows={2} value={draft.description} disabled={blocked} placeholder="A calm older narrator with a low voice" onChange={(event) => setDraft({ ...draft, description: event.target.value.replaceAll("\n", " ") })} />{long && <p role="alert" className="inline-error">Shorten the description to save it.</p>}</div>
          : <>
            <div><label htmlFor="voice-first">Base voice</label><VoiceSelect id="voice-first" voices={list} aliases={row?.aliases} value={draft.first} disabled={blocked} placeholder="Choose a voice" onChange={(first) => setDraft({ ...draft, first, second: draft.second === first ? "" : draft.second })} /></div>
            <div><label htmlFor="voice-second">Mix with</label><VoiceSelect id="voice-second" voices={list.filter((voice) => voice !== draft.first)} aliases={row?.aliases} value={draft.second} disabled={blocked || !draft.first} placeholder="Nothing" leading={[["", "Nothing"]]} onChange={(second) => setDraft({ ...draft, second })} /></div>
            {draft.first && draft.second && <label className="voice-share"><input type="range" aria-label={`Share of ${draft.first}`} aria-valuetext={`${draft.share * 10}%`} min={1} max={9} value={draft.share} disabled={blocked} onChange={(event) => setDraft({ ...draft, share: Number(event.target.value) })} /><span className="numeric">{draft.first} {draft.share * 10}% · {draft.second} {100 - draft.share * 10}%</span></label>}
          </>}
        <Listen model={model} client={client} voice={long ? "" : meaning} disabled={blocked} />
        <div className="action-row"><Button variant="primary" type="submit" disabled={!ready}>{replaces ? "Replace voice" : "Save voice"}</Button><Button disabled={busy} onClick={close}>Cancel</Button></div>
      </form>}
    </section>
  </>;
}
