import { useEffect, useState } from "react";
import type { Client } from "./api";
import type { Model } from "./domain";
import { parseVoiceRow } from "./voices";
import { wyomingHost } from "./connectData";
import { Button } from "./ui";
import { ModelSelect } from "./ModelSelect";
import { VoiceSelect } from "./VoiceSelect";
import { useOperation, useResource } from "./useResource";

type Settings = { enabled: boolean; listen: string; stt_model: string | null; tts_model: string | null; tts_voice: string | null };
type View = { generation: number; settings: Settings; listening: boolean; address: string | null; error: string | null; connections: number; last: { type: string; outcome: string; duration_ms: number; at_unix_ms: number } | null; sttModels: string[]; sttDefault: string | null; ttsModel: string | null; voices: string[]; ttsDefault: string | null };

const text = (value: unknown) => typeof value === "string" ? value : null;
export function parseWyoming(value: unknown): View {
  const body = value && typeof value === "object" ? value as Record<string, any> : {};
  const settings = body.settings ?? {};
  if (typeof body.configuration_generation !== "number" || typeof settings.listen !== "string") throw new Error("The service returned unexpected Wyoming settings.");
  return {
    generation: body.configuration_generation,
    settings: { enabled: settings.enabled === true, listen: settings.listen, stt_model: text(settings.stt_model), tts_model: text(settings.tts_model), tts_voice: text(settings.tts_voice) },
    listening: body.listener?.listening === true, address: text(body.listener?.address), error: text(body.listener?.error?.message),
    connections: typeof body.active_connections === "number" ? body.active_connections : 0,
    last: body.last_event && typeof body.last_event.type === "string" ? body.last_event : null,
    sttModels: Array.isArray(body.resolved?.stt_models) ? body.resolved.stt_models.filter((model: unknown) => typeof model === "string") : [], sttDefault: text(body.resolved?.stt_default),
    ttsModel: text(body.resolved?.tts_model), ttsDefault: text(body.resolved?.tts_default), voices: Array.isArray(body.resolved?.tts_voices) ? body.resolved.tts_voices.filter((voice: unknown) => typeof voice === "string") : [],
  };
}

export function WyomingSettings({ client, models, online }: { client: Client; models: Model[]; online: boolean }) {
  const view = useResource(client, "juiced/wyoming", parseWyoming, 3000);
  const operation = useOperation(client, view.reload);
  const [draft, setDraft] = useState<Settings | null>(null);
  const [voices, setVoices] = useState<{ model: string; list: string[]; fallback: string | null } | null>(null);
  const data = view.data;
  const current = draft && data ? { ...draft, enabled: data.settings.enabled } : data?.settings ?? null;
  const ttsTarget = current?.tts_model ?? data?.ttsModel ?? null;
  useEffect(() => {
    if (!ttsTarget || ttsTarget === data?.ttsModel) return;
    const controller = new AbortController();
    client.request(`juiced/voices?model=${encodeURIComponent(ttsTarget)}`, undefined, controller.signal).then((value) => { const row = parseVoiceRow(value); setVoices({ model: ttsTarget, list: [...row.saved.map(([name]) => name), ...row.list], fallback: row.fallback }); }).catch(() => undefined);
    return () => controller.abort();
  }, [client, ttsTarget, data?.ttsModel]);
  if (!data || !current) return view.error ? <p className="inline-error" role="alert">{view.error}</p> : null;
  const voiceList = ttsTarget === data.ttsModel ? data.voices : voices?.model === ttsTarget ? voices.list : [];
  const modelVoice = ttsTarget === data.ttsModel ? data.ttsDefault : voices?.model === ttsTarget ? voices.fallback : null;
  const speech = models.filter((model) => model.operations.includes("audio/transcriptions"));
  const tts = models.filter((model) => model.operations.includes("audio/speech"));
  const dirty = !!draft && JSON.stringify(draft) !== JSON.stringify(data.settings);
  const blocked = !online || operation.busy;
  const save = (settings: Settings, success: string) => void operation.run("juiced/wyoming", { settings, expected_generation: data.generation }, success).then((result) => { if (result !== undefined) setDraft(null); });
  const edit = (change: Partial<Settings>) => setDraft({ ...current, ...change });
  const address = wyomingHost(data.settings.listen, data.address, location.hostname);
  return <div className="wyoming">
    {data.error && <p className="inline-error" role="alert">{data.error}</p>}
    {data.settings.enabled && data.listening && <p className="field-help">Listening on <code>{address}</code> · {data.connections} {data.connections === 1 ? "connection" : "connections"}.</p>}
    {!data.settings.enabled && <p className="field-help">Turn Wyoming on in the list to start its listener.</p>}
    <div className="form-grid wyoming-grid">
      <div><label htmlFor="wyoming-listen">Listen on</label><input id="wyoming-listen" value={current.listen} disabled={blocked} spellCheck={false} onChange={(event) => edit({ listen: event.target.value })} /></div>
      <div><label htmlFor="wyoming-stt">Speech to text</label><ModelSelect id="wyoming-stt" models={speech} disabledModels="never" value={current.stt_model ?? ""} disabled={blocked} leading={[["", "Every enabled speech model"]]} onChange={(id) => edit({ stt_model: id || null })} /></div>
      <div><label htmlFor="wyoming-tts">Text to speech</label><ModelSelect id="wyoming-tts" models={tts} disabledModels="never" value={current.tts_model ?? ""} disabled={blocked} leading={[["", data.settings.tts_model === null && data.ttsModel ? `Automatic (${data.ttsModel})` : "Automatic"]]} onChange={(id) => edit({ tts_model: id || null, tts_voice: null })} /></div>
      <div><label htmlFor="wyoming-voice">Voice</label><VoiceSelect id="wyoming-voice" voices={voiceList} value={current.tts_voice ?? ""} disabled={blocked || voiceList.length === 0} leading={[["", modelVoice ? `Model's voice (${modelVoice})` : "Model's voice"]]} placeholder="Model's voice" onChange={(voice) => edit({ tts_voice: voice || null })} /></div>
    </div>
    {current.stt_model === null && data.settings.stt_model === null && data.sttDefault && data.sttModels.length > 1 && <p className="field-help">Home Assistant gets {data.sttDefault} unless it asks for another model. Choose a model above to offer only that one.</p>}
    {dirty && <div className="action-row"><Button variant="primary" disabled={blocked} onClick={() => save(current, "Wyoming settings saved.")}>Save</Button><Button disabled={operation.busy} onClick={() => setDraft(null)}>Cancel</Button></div>}
    {operation.error && <p className="inline-error" role="alert">{operation.error}</p>}
    {data.last && <p className="field-help">Last {data.last.type === "transcribe" ? "transcription" : "speech"}: {data.last.outcome === "completed" ? `done in ${(data.last.duration_ms / 1000).toFixed(1)} s` : data.last.outcome.replaceAll("_", " ")}.</p>}
  </div>;
}
