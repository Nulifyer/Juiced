import { useEffect, useRef, useState } from "react";
import { chatTestTokenLimit, chatTokenCeiling, effortName, replyLimitNote, type Client } from "./api";
import { eligible, operationEligible, type Model } from "./domain";
import { speechModels } from "./speech";
import { Badge, Button, Empty, HelpTip, Switch } from "./ui";
import { ModelSelect } from "./ModelSelect";
import { thinkingChoices } from "./modelPage";
import { AssistantBody, Composer, UserBody, thinkingClock, useAttachments } from "./ChatParts";
import { withImages } from "./chatImages";
import { contextSummary, type ResponseContext } from "./performance";
import { TranscriptionTest } from "./TranscriptionTest";
import { ClassifyTest, CompareTest, EmbeddingsTest, RerankTest } from "./TestPanels";
import { ImagesTest, SpeakTest } from "./MediaTests";
import { AudioGenerationTest, Model3dTest, VideoTest } from "./GenerationTests";

export type TestMode = "try" | "compare";
type Kind = "chat" | "embeddings" | "rerank" | "classify" | "transcription" | "speech" | "images" | "videos" | "audio" | "3d";
const kinds: [Kind, string, (model: Model) => boolean][] = [
  ["chat", "Chat", (model) => eligible(model)],
  ["embeddings", "Embeddings", (model) => operationEligible(model, "embeddings")],
  ["rerank", "Rerank", (model) => operationEligible(model, "rerank")],
  ["classify", "Classify", (model) => operationEligible(model, "classify")],
  ["transcription", "Speech to text", (model) => speechModels([model]).length > 0],
  ["speech", "Text to speech", (model) => operationEligible(model, "audio/speech")],
  ["images", "Images", (model) => operationEligible(model, "images/generations")],
  ["videos", "Video", (model) => operationEligible(model, "videos")],
  ["audio", "Audio", (model) => operationEligible(model, "audio/generations")],
  ["3d", "3D", (model) => operationEligible(model, "3d/generations")],
];
function readLocal(key: string) { try { return localStorage.getItem(key) ?? ""; } catch { return ""; } }
function writeLocal(key: string, value: string) { try { localStorage.setItem(key, value); } catch { /* Storage can be unavailable in private sessions. */ } }

export function ServiceTest({ mode, models, client, online }: { models: Model[]; client: Client; online: boolean; mode: TestMode }) {
  if (mode === "compare") return <section className="service-tests wide"><CompareTest models={models} client={client} online={online} /></section>;
  return <TryModel models={models} client={client} online={online} />;
}

function TryModel({ models, client, online }: { models: Model[]; client: Client; online: boolean }) {
  const [id, setId] = useState(() => readLocal("juiced.rewrite.testModel"));
  const seen = new Set<string>();
  const groups = kinds.map(([kind, label, accepts]) => ({ kind, label, list: models.filter((model) => accepts(model) && !seen.has(model.id) && (seen.add(model.id), true)).sort((left, right) => Number(right.loaded) - Number(left.loaded) || left.id.localeCompare(right.id)) })).filter((group) => group.list.length > 0);
  const choices = groups.flatMap((group) => group.list.map((model) => ({ model, kind: group.kind, label: group.label })));
  const current = choices.find((choice) => choice.model.id === id) ?? choices.find((choice) => choice.kind === "chat" && choice.model.loaded) ?? choices[0];
  const [maxTokens, setMaxTokens] = useState("");
  const [picked, setPicked] = useState("");
  if (!current) return <section className="service-tests"><Empty title="Nothing to try yet">Set a model to Hot or On demand in Loading policy, then pick it here.</Empty></section>;
  const props = { model: current.model, client, online };
  const ceiling = chatTokenCeiling(current.model);
  const ways = current.model.thinking?.choices ?? [];
  const own = current.model.thinking?.default_choice ?? "";
  // A model whose engine doesn't say what it can do still gets a switch.
  const unknown = ways.length === 0 && typeof current.model.thinking?.supported !== "boolean";
  const way = ways.some((choice) => choice.value === picked) ? picked : own;
  const thinking = (unknown ? picked : way) !== "none";
  const fields = unknown ? thinking ? undefined : { chat_template_kwargs: { enable_thinking: false } } : ways.find((choice) => choice.value === way && way !== own)?.request;
  return <section className="service-tests" aria-label="Try a model">
    <div className="toolbar test-toolbar">
      <ModelSelect aria-label="Model" models={choices.map((choice) => choice.model)} value={current.model.id} onChange={(next) => { setId(next); setPicked(""); writeLocal("juiced.rewrite.testModel", next); }} />
      <Badge>{current.label}</Badge>
      <span className="muted">{current.model.loaded ? "Loaded" : "Loads on first use"}{current.kind === "chat" && current.model.vision ? " · accepts images" : ""}</span>
      {current.kind === "chat" && <span className="chat-options">
        <label className="inline-field">Max reply <input className="short-input" inputMode="numeric" aria-label="Max tokens per reply" value={maxTokens} placeholder={String(chatTestTokenLimit(current.model, thinking))} onChange={(event) => setMaxTokens(event.target.value.replace(/\D/g, ""))} /> tokens</label>
        {unknown && <Switch checked={thinking} label="Thinking" onChange={(on) => setPicked(on ? "" : "none")}>Thinking</Switch>}
        {ways.length > 0 && <label className="inline-field">Thinking <select aria-label="Thinking" value={way} onChange={(event) => setPicked(event.target.value === own ? "" : event.target.value)}>{!own && <option value="">Default</option>}{ways.map(({ value }) => <option key={value} value={value}>{effortName(value)}{value === own ? " (default)" : ""}</option>)}</select></label>}
        <HelpTip label="Chat test options">Max reply caps each reply, thinking included{ceiling ? `, up to ${ceiling.toLocaleString()} tokens` : ""}.{unknown ? " Turning thinking off asks a reasoning model to answer directly; other models ignore it." : ways.length > 0 ? " Thinking sets how much the model reasons before it answers. More thinking takes longer." : ""}{thinkingChoices(current.model)?.note && ` ${thinkingChoices(current.model)?.note}`}</HelpTip>
      </span>}
    </div>
    {current.kind === "chat" ? <ChatTest {...props} maxTokens={Math.min(ceiling ?? Infinity, Math.max(1, Number(maxTokens) || chatTestTokenLimit(current.model, thinking)))} thinking={fields} />
      : current.kind === "embeddings" ? <EmbeddingsTest {...props} />
      : current.kind === "rerank" ? <RerankTest key={current.model.id} {...props} />
      : current.kind === "classify" ? <ClassifyTest key={current.model.id} {...props} />
      : current.kind === "transcription" ? <TranscriptionTest {...props} />
      : current.kind === "speech" ? <SpeakTest {...props} />
      : current.kind === "audio" ? <AudioGenerationTest {...props} />
      : current.kind === "videos" ? <VideoTest key={current.model.id} {...props} />
      : current.kind === "3d" ? <Model3dTest {...props} />
      : <ImagesTest {...props} />}
  </section>;
}

type Turn = { role: "user" | "assistant"; content: string; images?: string[]; reasoning?: string; since?: number; thoughtMs?: number; tokens?: number | null; rate?: number | null; context?: ResponseContext | null; error?: string; note?: string | null; streaming?: boolean };

function ChatTest({ model: selected, client, online, maxTokens, thinking }: { model: Model; client: Client; online: boolean; maxTokens: number; thinking?: Record<string, unknown> }) {
  const [prompt, setPrompt] = useState("");
  const [turns, setTurns] = useState<Turn[]>([]);
  const [busy, setBusy] = useState(false);
  const vision = selected.vision === true;
  const attachments = useAttachments(vision);
  const request = useRef<AbortController | null>(null);
  const thread = useRef<HTMLDivElement>(null);
  useEffect(() => () => { request.current?.abort(); }, [client]);
  useEffect(() => { thread.current?.scrollTo({ top: thread.current.scrollHeight }); }, [turns]);
  async function send() {
    const text = prompt.trim();
    const images = attachments.list;
    if ((!text && images.length === 0) || busy) return;
    const history = [...turns.filter((turn) => !turn.error).map(({ role, content, images }) => ({ role, content: role === "user" ? withImages(content, (images ?? []).map((url) => ({ url }))) : content })), { role: "user", content: withImages(text, images) }];
    setTurns((current) => [...current, { role: "user", content: text, images: images.map((image) => image.url) }, { role: "assistant", content: "", streaming: true }]);
    setPrompt(""); attachments.clear(); setBusy(true);
    const controller = new AbortController(); request.current = controller;
    const clock = thinkingClock();
    const update = (patch: Partial<Turn>) => setTurns((current) => current.map((turn, index) => index === current.length - 1 ? { ...turn, ...patch } : turn));
    try {
      const final = await client.streamChat(selected.id, history, maxTokens, (state) => update({ content: state.content, reasoning: state.reasoning, ...clock.observe(state.reasoning, !!state.content) }), controller.signal, thinking);
      const note = replyLimitNote(final, maxTokens);
      update({ content: final.content || (note ? "" : "The model returned no text."), note, reasoning: final.reasoning, thoughtMs: clock.finish(), tokens: final.outputTokens, rate: final.decodeRate, context: final.context, streaming: false });
    } catch (error) {
      update({ streaming: false, thoughtMs: clock.finish(), error: controller.signal.aborted ? "Stopped." : error instanceof Error ? error.message : "The request failed." });
    } finally {
      if (request.current === controller) { request.current = null; setBusy(false); }
    }
  }
  return <section className="chat" aria-label="Chat test">
    <div ref={thread} className="chat-thread" aria-live="polite" aria-busy={busy}>
      {turns.length > 0 && !busy && <Button variant="ghost" className="new-chat" onClick={() => setTurns([])}>New chat</Button>}
      {turns.length === 0 ? <p className="muted chat-empty">Messages stay in this tab and aren't saved.{vision ? " This model accepts images." : ""}</p> : turns.map((turn, index) => <article key={index} className={`chat-turn ${turn.role}`} aria-label={turn.role === "user" ? "You" : "Model reply"}>
        {turn.role === "user" ? <UserBody text={turn.content} images={turn.images} /> : <AssistantBody text={turn.content} reasoning={turn.reasoning ?? ""} streaming={!!turn.streaming} since={turn.since} thoughtMs={turn.thoughtMs} />}
        {turn.note && <p className="inline-warning">{turn.note}</p>}
        {turn.error && <p className="inline-error" role="alert">{turn.error}</p>}
        {turn.role === "assistant" && !turn.streaming && !turn.error && <span className="chat-stats">{turn.tokens ?? "—"} tokens{turn.rate ? ` · ${Math.round(turn.rate)} tok/s` : ""}{turn.context && <span className="chat-context">{contextSummary(turn.context)}</span>}</span>}
      </article>)}
    </div>
    <Composer label="Prompt" placeholder={vision ? "Message the model, or add images" : "Message the model"} value={prompt} onChange={setPrompt} onSubmit={() => void send()} busy={busy} onStop={() => request.current?.abort()} canSend={(!!prompt.trim() || attachments.list.length > 0) && online} attachments={attachments} vision={vision} />
  </section>;
}
