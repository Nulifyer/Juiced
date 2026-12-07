import { useEffect, useId, useState, type ReactNode } from "react";
import { ApiError, type Client } from "./api";
import { bytes, policyNames, type Policy } from "./domain";
import { engineChoices, engineName, installEngine, parseEngines, type EngineJob } from "./engines";
import { backendNames } from "./hardware";
import { plainError } from "./modelErrors";
import { Button, HelpTip } from "./ui";
import { useResource } from "./useResource";

/** `projector` is an artifact for stored models and a path for models used in place. */
export type AddTarget = ({ path: string } | { artifact: string } | { artifact_set: string } | { parts: string[] }) & { projector?: string };
type Install = { engine: string; backend: string; size: number | null; name?: string };

export const supportedFormats = "GGUF (llama.cpp, sd.cpp, parakeet.cpp, FUTO asr4all), whisper.cpp ggml, diffusion safetensors, Kokoro ONNX and Moonshine ORT.";

/** An install or import failure; the format list for an unknown file stays behind a tip. */
export function AddError({ error, code }: { error: string; code?: string }) {
  if (!error) return null;
  return <p className="inline-error" role="alert">{error}{code === "unsupported_model_format" && <> <HelpTip label="Supported formats">{supportedFormats}</HelpTip></>}</p>;
}

export const policyLabel = "Loading policy";
/** The service rehashes stored files when it registers them; past this size the wait is long enough to explain. */
const LARGE = 16 * 1024 ** 3;

/** Starts a download whose files become a model with `policy` once it finishes. */
export type DownloadThenAdd = { disabled: boolean; start: (policy: Policy, engine?: string) => Promise<void> };

/** A source the service registers through its own route, such as a FastFlowLM checkpoint. */
export type Register = (policy: Policy) => Promise<{ model: string | { id?: string }; backend: string }>;

/** Policy choice, engine choice and engine install for a download, or for a file the operator brought in (an upload, a linked file, a FastFlowLM checkpoint). `baseEngine` is the engine the files would run on by default; when the service offers alternatives for it, the operator picks one, starting from `preferred` when that is one of them. */
export function AddModel({ client, online, target, size, id, engine, baseEngine, preferred, architecture, ready, blocked, fallback, download, downloadLabel = "Download", register, onRegistered, onOpenModel, resetKey }: { client: Client; online: boolean; target: AddTarget | null; size?: number; id: string; engine?: string; baseEngine?: string; preferred?: string | null; architecture?: string | null; ready: boolean; blocked?: string; fallback?: ReactNode; download?: DownloadThenAdd; downloadLabel?: string; register?: Register; onRegistered: () => Promise<void>; onOpenModel: (id: string) => void; resetKey: string }) {
  const [needs, setNeeds] = useState<Install | null>(null);
  const [installing, setInstalling] = useState<EngineJob | null>(null);
  const [added, setAdded] = useState<{ model: string; backend: string; policy: Policy } | null>(null);
  const [policy, setPolicy] = useState<Policy>("on-demand");
  const [adding, setAdding] = useState(false);
  const [error, setError] = useState("");
  const [code, setCode] = useState<string | undefined>();
  const [chosen, setChosen] = useState("");
  const label = useId();
  const engineLabel = useId();
  const engines = useResource(client, "juiced/engines", parseEngines, 30000, true, !!baseEngine);
  const choices = baseEngine ? engineChoices(engines.data, baseEngine, architecture) : [];
  const selected = chosen || (preferred && choices.includes(preferred) ? preferred : "");
  const picked = choices.length > 1 && selected && selected !== baseEngine ? selected : engine;
  const pickedMeta = engines.data?.descriptors.find((entry) => entry.engine === (selected || baseEngine));
  useEffect(() => { setNeeds(null); setAdded(null); setError(""); setCode(undefined); setChosen(""); }, [resetKey]);
  async function add(install?: Install) {
    if (!target && !register) return;
    setAdding(true); setError("");
    try {
      if (install) await installEngine(client, install.engine, install.backend, setInstalling);
      setInstalling(null);
      const response = register ? await register(policy) : await client.request<{ model: string | { id?: string }; backend: string }>("juiced/models/add", { ...target, id, policy, ...(picked ? { engine: picked } : {}) });
      const created = typeof response.model === "string" ? response.model : response.model?.id ?? "the model";
      setNeeds(null); setAdded({ model: created, backend: response.backend, policy });
      await onRegistered();
    } catch (failure) {
      setInstalling(null);
      const body = failure instanceof ApiError ? failure.body as { install?: { engine?: string; backend?: string } } | undefined : undefined;
      if (failure instanceof ApiError && failure.code === "engine_not_installed" && body?.install?.engine && body.install.backend) {
        const { engine, backend } = body.install;
        const listed = await client.request("juiced/engines").then(parseEngines).catch(() => null);
        setNeeds({ engine, backend, name: engineName(listed, engine), size: listed?.installable.find((row) => row.engine === engine && row.backend === backend)?.archive_bytes ?? null });
      }
      else {
        setCode(failure instanceof ApiError ? failure.code : undefined);
        setError(failure instanceof ApiError && failure.code === "model_exists" ? "A model already has this name. Choose another name." : plainError(failure, "The model couldn't be installed."));
      }
    } finally { setAdding(false); }
  }
  if (added) return <div className="added"><p className="inline-success" role="status">Installed {added.model}. {policyNames[added.policy]} on {backendNames[added.backend] ?? added.backend}.</p><div className="action-row"><Button variant="primary" onClick={() => onOpenModel(added.model)}>Open model</Button></div></div>;
  return <>
    {(ready || download) && choices.length > 1 && <div className="add-policy"><span className="field-label" id={engineLabel}>Engine</span><div className="segmented" role="radiogroup" aria-labelledby={engineLabel}>{choices.map((value) => <button key={value} role="radio" aria-checked={(selected || baseEngine) === value} disabled={adding} onClick={() => { setChosen(value); setNeeds(null); }}>{engineName(engines.data, value)}</button>)}</div>{pickedMeta && <p className="field-help">{pickedMeta.purpose}{pickedMeta.note ? ` ${pickedMeta.note}` : ""}</p>}</div>}
    {(ready || download) && <div className="add-policy"><span className="field-label" id={label}>{policyLabel}</span><div className="segmented" role="radiogroup" aria-labelledby={label}>{(["disabled", "on-demand", "hot"] as Policy[]).map((value) => <button key={value} role="radio" aria-checked={policy === value} disabled={adding} onClick={() => setPolicy(value)}>{policyNames[value]}</button>)}</div></div>}
    {needs ? <div className="needs-engine"><p className="field-help">Needs the {needs.name ?? needs.engine} {backendNames[needs.backend] ?? needs.backend} engine{needs.size ? ` (${bytes(needs.size)})` : ""}.</p>
      {installing ? <><progress aria-label="Engine install progress" max={installing.total_bytes ?? 1} value={installing.total_bytes ? installing.downloaded_bytes : undefined} /><p className="field-help">Installing engine… {installing.state}</p></> : <Button variant="primary" disabled={!online || adding || !target} onClick={() => void add(needs)}>Install engine and model</Button>}</div>
      : <div className="action-row wrap">{ready ? <Button variant="primary" disabled={!online || adding || (!register && (!target || !id)) || !!blocked} title={blocked} onClick={() => void add()}>{adding ? "Installing…" : "Install"}</Button> : download ? <Button variant="primary" disabled={!online || adding || download.disabled} onClick={() => { setAdding(true); void download.start(policy, picked).finally(() => setAdding(false)); }}>{downloadLabel}</Button> : fallback}</div>}
    {adding && !installing && size !== undefined && size >= LARGE && <p className="field-help" role="status">Checking {bytes(size)} first. This takes a few minutes.</p>}
    <AddError error={error} code={code} />
  </>;
}
