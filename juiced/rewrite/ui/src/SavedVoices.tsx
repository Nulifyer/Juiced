import { useState } from "react";
import type { Client } from "./api";
import type { Model } from "./domain";
import type { Mutate } from "./Models";
import { CommonRow } from "./RequestDefaults";
import { VoiceSelect } from "./VoiceSelect";
import { mixVoices, parseVoiceRow, voiceMeaning } from "./voices";
import { Button, HelpTip } from "./ui";
import { useResource } from "./useResource";

export const speaks = (model: Model) => model.operations.includes("audio/speech");

const blank = { name: "", first: "", second: "", share: 5, description: "" };

export function SpeechVoices({ model, client, disabled, mutate }: { model: Model; client: Client; disabled: boolean; mutate: Mutate }) {
  const voices = useResource(client, `juiced/voices?model=${encodeURIComponent(model.id)}`, parseVoiceRow, 0);
  const [busy, setBusy] = useState(false);
  const [draft, setDraft] = useState<typeof blank | null>(null);
  const row = voices.data;
  const list = row?.list ?? [];
  const saved = Object.entries(model.saved_voices ?? {});
  const described = model.engine !== "kokoros";
  const usual = described ? null : list.includes("af_heart") ? "af_heart" : list[0];
  const blocked = disabled || busy;
  const save = async (change: { voice?: string | null; voices?: Record<string, string | null> }, success: string) => {
    setBusy(true);
    try { return await mutate(`models/${encodeURIComponent(model.id)}/request-defaults`, change, success); } finally { setBusy(false); }
  };
  const meaning = draft && (described ? draft.description.trim() : draft.first && mixVoices(draft.first, draft.second, draft.share));
  const add = async () => {
    const name = draft!.name.trim();
    if (await save({ voices: { [name]: meaning as string } }, `Saved the voice ${name}.`)) setDraft(null);
  };
  return <>
    <CommonRow id="default-voice" label="Voice"
      tip="Applies when a request doesn't name a voice, and to Home Assistant unless you chose a voice for it under Connect. It applies from the next request, without a reload."
      control={<VoiceSelect id="default-voice" voices={list} aliases={row?.aliases} value={model.default_voice ?? ""} disabled={blocked || !row} placeholder={voices.error ? "Voices unavailable" : "Loading voices…"} leading={[["", usual ? `Default (${usual})` : "Default"], ...saved.map(([name]): [string, string] => [name, name])]} onChange={(voice) => void save({ voice: voice || null }, voice ? `${model.id} speaks as ${voice}.` : `${model.id} speaks with its default voice.`)} />}
      origin={model.default_voice ? "Set for this model." : described ? "Chosen by the engine." : "Juiced default."}
      effect="Who speaks when a request doesn't say. Try them in Test services. Saves as you choose." />
    {voices.error && <p role="alert" className="inline-error">{voices.error}</p>}
    <section className="saved-voices" aria-label="Saved voices">
      <div className="saved-voices-head"><span className="field-label">Saved voices</span><HelpTip label="Saved voices">{described ? "A name for a voice you describe in words." : "A name for a voice or a mix of two."} Any client can send the name as its voice, and Home Assistant lists it.</HelpTip>
        {!draft && <Button disabled={blocked || !row} onClick={() => setDraft(blank)}>New voice</Button>}</div>
      {saved.length > 0 && <ul>{saved.map(([name, voice]) => <li key={name}><span><strong>{name}</strong> <span className="muted">{voiceMeaning(voice)}</span></span><Button disabled={blocked} aria-label={`Remove ${name}`} onClick={() => void save({ voices: { [name]: null } }, `Removed the voice ${name}.`)}>Remove</Button></li>)}</ul>}
      {saved.length === 0 && !draft && <p className="field-help">{described ? "Describe a voice once and use it by name." : "Name a voice, or mix two into a new one."}</p>}
      {draft && <form aria-label="New voice" onSubmit={(event) => { event.preventDefault(); if (draft.name.trim() && meaning && !blocked) void add(); }}>
        <div><label htmlFor="voice-name">Name</label><input id="voice-name" autoFocus value={draft.name} maxLength={64} disabled={blocked} placeholder="Kitchen" onChange={(event) => setDraft({ ...draft, name: event.target.value })} /></div>
        {described
          ? <div><label htmlFor="voice-description">Description</label><textarea id="voice-description" rows={2} value={draft.description} maxLength={1000} disabled={blocked} placeholder="A calm older narrator with a low voice" onChange={(event) => setDraft({ ...draft, description: event.target.value.replaceAll("\n", " ") })} /></div>
          : <>
            <div><label htmlFor="voice-first">Voice</label><VoiceSelect id="voice-first" voices={list} aliases={row?.aliases} value={draft.first} disabled={blocked} placeholder="Choose a voice" onChange={(first) => setDraft({ ...draft, first })} /></div>
            <div><label htmlFor="voice-second">Mix with</label><VoiceSelect id="voice-second" voices={list.filter((voice) => voice !== draft.first)} aliases={row?.aliases} value={draft.second === draft.first ? "" : draft.second} disabled={blocked || !draft.first} placeholder="Nothing" leading={[["", "Nothing"]]} onChange={(second) => setDraft({ ...draft, second })} /></div>
            {draft.first && draft.second && draft.second !== draft.first && <label className="inline-field voice-share">{draft.first} <input type="range" aria-label={`Share of ${draft.first}`} aria-valuetext={`${draft.share * 10}%`} min={1} max={9} value={draft.share} disabled={blocked} onChange={(event) => setDraft({ ...draft, share: Number(event.target.value) })} /><span className="numeric">{draft.share * 10}%</span></label>}
          </>}
        <div className="action-row"><Button variant="primary" type="submit" disabled={blocked || !draft.name.trim() || !meaning}>Save voice</Button><Button disabled={busy} onClick={() => setDraft(null)}>Cancel</Button></div>
      </form>}
    </section>
  </>;
}
