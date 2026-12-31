import { effortName } from "./api";
import type { Model } from "./domain";
import { voiceMeaning } from "./voices";
import { modelType, type ModelType } from "./modelPicker";

export function pageType(model: Model): ModelType | "classify" | null {
  return modelType(model) ?? (model.operations.includes("classify") ? "classify" : null);
}

export function tokenCount(tokens: number): string {
  return tokens >= 1024 && tokens % 1024 === 0 ? `${(tokens / 1024).toLocaleString()}K` : tokens.toLocaleString();
}

export function languageName(code: string): string {
  try { return new Intl.DisplayNames(["en"], { type: "language" }).of(code) ?? code; } catch { return code; }
}

/** Languages whisper models take, by the codes they use. */
const whisperCodes = "af am ar as az ba be bg bn bo br bs ca cs cy da de el en es et eu fa fi fo fr gl gu ha haw he hi hr ht hu hy id is it ja jw ka kk km kn ko la lb ln lo lt lv mg mi mk ml mn mr ms mt my ne nl nn no oc pa pl ps pt ro ru sa sd si sk sl sn so sq sr su sv sw ta te tg th tk tl tr tt uk ur uz vi yi yo yue zh".split(" ");
export function languageChoices(saved: string | null, known: string[] = whisperCodes): [string, string][] {
  return [...new Set([...known, ...(saved ? [saved] : [])])].map((code): [string, string] => [code, languageName(code)]).sort((left, right) => left[1].localeCompare(right[1]));
}

export type ThinkingChoices = { value: string; choices: [string, string][]; note: string | null };

/** What the Thinking row offers, or null when the model has nothing to choose. */
export function thinkingChoices(model: Model | null): ThinkingChoices | null {
  const thinking = model?.thinking;
  if (!thinking || thinking.default_level === undefined || thinking.supported !== true) return null;
  const saved = thinking.default_level;
  // "On" can't be saved: it is what a model without levels does when nothing is.
  const listed = (thinking.choices ?? []).map((choice) => choice.value).filter((value) => value !== "on");
  const waiting = !Array.isArray(thinking.effort_levels) && typeof thinking.request_control === "string";
  if (listed.length === 0 && !saved && !waiting) return null;
  if (saved && !listed.includes(saved)) listed.push(saved);
  const own = saved ? null : thinking.default_choice;
  return {
    value: saved ?? "",
    choices: [["", thinking.recipe ? `Tested default (${effortName(thinking.recipe.level)})` : `Model default${own ? ` (${effortName(own)})` : ""}`], ...listed.map((level): [string, string] => [level, effortName(level)])],
    note: waiting ? "Load the model once to see whether it has levels." : null,
  };
}

/** The alias's level when its model lacks it. A model that never loaded may not list every level. */
export function missingAliasLevel(model: Model | undefined, saved: string | null): string | null {
  return saved && Array.isArray(model?.thinking?.effort_levels) && !thinkingChoices(model)?.choices.some(([level]) => level === saved) ? saved : null;
}

/** What an alias can hold its requests to, or null when its model has no thinking to choose. */
export function aliasThinkingChoices(model: Model | undefined, saved: string | null): [string, string][] | null {
  const levels = (model && thinkingChoices(model)?.choices.slice(1)) ?? [];
  if (saved && !levels.some(([level]) => level === saved)) levels.push([saved, effortName(saved)]);
  const missing = missingAliasLevel(model, saved);
  return levels.length ? [["", "As requested"], ...levels.map(([level, label]): [string, string] => [level, `${level === "none" ? "Never thinks" : `Always ${label.toLowerCase()}`}${level === missing ? " (not on this model)" : ""}`])] : null;
}

const plural = (count: number, word: string) => `${count.toLocaleString()} ${word}${count === 1 ? "" : "s"}`;

/** One plain sentence or two on what the model does as it is set up now. */
export function readyLine(model: Model): string | null {
  const type = pageType(model);
  const context = model.context?.per_request_tokens ?? null;
  switch (type) {
    case "chat": {
      const setup = [context ? `${tokenCount(context)} context per request` : null, plural(model.max_inflight, "request") + " at once"].filter(Boolean).join(", ");
      const level = model.thinking?.default_level ?? model.thinking?.recipe?.level;
      const thinking = level === "none" || (!level && model.thinking?.supported === true && model.thinking.default === "off") ? " Thinking is off by default." : level ? ` Thinks at ${effortName(level)} by default.` : model.thinking?.supported === true ? " Thinks before it answers." : "";
      return `Chat${model.vision ? " with images" : ""}. ${setup}.${thinking}`;
    }
    case "embeddings": return `Turns text into vectors${model.embedding_dimensions ? ` of ${model.embedding_dimensions.toLocaleString()} numbers` : ""}.${context ? ` Reads up to ${tokenCount(context)} tokens per text.` : ""}`;
    case "rerank": return `Sorts documents by how well they answer a query.${context ? ` Reads up to ${tokenCount(context)} tokens per query and document.` : ""}`;
    case "classify": return "Scores a text against the model's labels.";
    case "transcription": return `Speech to text${model.speech ? ` in ${plural(model.speech.languages.length, "language")}. Clips can be up to ${model.speech.max_seconds} seconds long.` : "."}${model.default_language ? ` Expects ${languageName(model.default_language)} unless a request names another language.` : ""}`;
    case "speech": return `Text to speech.${model.default_voice ? ` Speaks as ${voiceMeaning(model.default_voice)} unless a request names another voice.` : ""}`;
    case "images": return "Makes images from a prompt.";
    case "videos": return "Makes short video clips from a prompt, a first image or both.";
    case "audio": return "Makes music or sound from a prompt.";
    case "3d": return "Makes a 3D model from a photo of an object.";
    default: return null;
  }
}

export type Example = { endpoint: string; text: string; note: string | null };

/** A request that works for this model's type, ready to paste into a shell. */
export function modelExample(model: Model, origin: string, keyed: boolean): Example | null {
  const type = pageType(model);
  const auth = keyed ? " \\\n  -H 'Authorization: Bearer YOUR_API_KEY'" : "";
  const quoted = (text: string) => `'${text.replaceAll("'", `'\\''`)}'`;
  const json = (path: string, body: Record<string, unknown>, output = "", note: string | null = null): Example => ({
    endpoint: `${origin}${path}`, note,
    text: `curl ${origin}${path}${auth} \\\n  -H 'Content-Type: application/json' \\\n  -d ${quoted(JSON.stringify({ model: model.id, ...body }))}${output ? ` \\\n  --output ${output}` : ""}`,
  });
  switch (type) {
    case "chat": return json("/v1/chat/completions", { messages: [{ role: "user", content: "Hello" }] });
    case "embeddings": return json("/v1/embeddings", { input: "A cat sits on the mat" }, "", "Vectors from different models or quants don't mix. After changing the model, index your documents again.");
    case "rerank": return json("/v1/rerank", { query: "How do cats sleep?", documents: ["Cats nap through the day.", "Stock prices fell today."] });
    case "classify": return json("/v1/classify", { input: "Your parcel is waiting, confirm your card" });
    case "transcription": return { endpoint: `${origin}/v1/audio/transcriptions`, note: null, text: `curl ${origin}/v1/audio/transcriptions${auth} \\\n  --form-string ${quoted(`model=${model.id}`)} \\\n  -F file=@speech.wav` };
    case "speech": return json("/v1/audio/speech", { input: "Hello from Juiced.", ...(model.default_voice ? { voice: model.default_voice } : {}), response_format: "wav" }, "speech.wav", "Add a voice to choose who speaks. Settings and Test services list this model's voices.");
    case "images": return json("/v1/images/generations", { prompt: "A lighthouse at dusk", response_format: "b64_json" }, "image.json", "The reply holds the image as base64 text in data[0].b64_json. Test services shows the picture itself.");
    case "videos": return { endpoint: `${origin}/v1/videos`, note: "The reply names a job. Read /v1/videos/ID until its status is completed, then download /v1/videos/ID/content.", text: `curl ${origin}/v1/videos${auth} \\\n  -H 'Content-Type: application/json' \\\n  -d ${quoted(JSON.stringify({ model: model.id, prompt: "A fox walking through snow", seconds: "2" }))}` };
    case "audio": return json("/v1/audio/generations", { prompt: "Rain on a tin roof", duration: 10 }, "clip.wav");
    case "3d": return { endpoint: `${origin}/v1/3d/generations`, note: null, text: `curl ${origin}/v1/3d/generations${auth} \\\n  -H 'Content-Type: application/json' \\\n  -d "{\\"model\\":\\"${model.id}\\",\\"image\\":\\"$(base64 < photo.png | tr -d '\\n')\\"}" \\\n  --output model.glb` };
    default: return null;
  }
}
