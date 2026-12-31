import { useState, type ReactNode } from "react";
import type { Model } from "./domain";
import type { Mutate } from "./Models";
import { languageChoices, languageName, thinkingChoices } from "./modelPage";
import { evidenceNote } from "./modelDefaults";
import { HelpTip } from "./ui";

/** One everyday setting: its control, who chose the value and what changing it does. */
export function CommonRow({ id, label, tip, control, origin, effect }: { id?: string; label: string; tip?: ReactNode; control: ReactNode; origin?: ReactNode; effect: ReactNode }) {
  return <div className="common-row">
    <span className="common-label">{id ? <label htmlFor={id}>{label}</label> : <span className="field-label">{label}</span>}{tip && <HelpTip label={label}>{tip}</HelpTip>}</span>
    <div className="common-control">{control}</div>
    <p className="field-help" id={id && `${id}-note`}>{effect}{origin && <> <span className="common-origin">{origin}</span></>}</p>
  </div>;
}

type Props = { model: Model; disabled: boolean; mutate: Mutate };

function useSave({ model, mutate }: Pick<Props, "model" | "mutate">) {
  const [picked, setPicked] = useState<string | null>(null);
  const save = async (value: string, change: Record<string, string | null>, success: string) => {
    setPicked(value);
    try { await mutate(`models/${encodeURIComponent(model.id)}/request-defaults`, change, success); } finally { setPicked(null); }
  };
  return { picked, save };
}

export function ThinkingRow({ model, disabled, mutate }: Props) {
  const { picked, save } = useSave({ model, mutate });
  const view = thinkingChoices(model);
  const recipe = model.thinking?.recipe;
  if (!view) return null;
  return <CommonRow id="default-thinking" label="Thinking"
    tip={`Applies when a request doesn't choose a level or turn thinking on or off itself. Clients that send their own level keep it. It applies from the next request, without a reload.${recipe ? ` ${recipe.reason} ${evidenceNote(recipe.evidence, null)}` : ""}`}
    control={<select id="default-thinking" aria-describedby="default-thinking-note" value={picked ?? view.value} disabled={disabled || picked !== null || view.choices.length < 2} onChange={(event) => { const level = event.target.value; void save(level, { thinking: level || null }, level ? `Saved the default thinking for ${model.id}.` : recipe ? `${model.id} thinks at the tested level.` : `${model.id} thinks as its own default says.`); }}>{view.choices.map(([value, label]) => <option key={value} value={value}>{label}</option>)}</select>}
    origin={view.value ? "Set for this model." : recipe ? "From a tested recipe." : model.thinking?.default === "off" ? "Turned off in the launch settings." : "Chosen by the model."}
    effect={<>How long it reasons before answering. Less is faster and can be less accurate.{view.note && ` ${view.note}`} Saves as you choose.</>} />;
}

/** Engines that take a language with the audio; the others pick it themselves or know only one. */
const languageEngines = ["whisper.cpp", "llama.cpp"];
export const takesLanguage = (model: Model) => model.operations.includes("audio/transcriptions") && languageEngines.includes(model.engine ?? "");

export function LanguageRow({ model, disabled, mutate }: Props) {
  const { picked, save } = useSave({ model, mutate });
  if (!takesLanguage(model)) return null;
  const saved = model.default_language ?? "";
  return <CommonRow id="default-language" label="Language"
    tip="Applies when a request doesn't name a language. Home Assistant and other clients that send one keep theirs. It applies from the next request, without a reload."
    control={<select id="default-language" aria-describedby="default-language-note" value={picked ?? saved} disabled={disabled || picked !== null} onChange={(event) => { const language = event.target.value; void save(language, { language: language || null }, language ? `${model.id} expects ${languageName(language)}.` : `${model.id} detects the language.`); }}><option value="">Detect</option>{languageChoices(saved || null, model.speech?.languages).map(([code, name]) => <option key={code} value={code}>{name}</option>)}</select>}
    origin={saved ? "Set for this model." : "Juiced default."}
    effect="Choose the language you speak so short clips aren't mistaken for another one. Saves as you choose." />;
}
