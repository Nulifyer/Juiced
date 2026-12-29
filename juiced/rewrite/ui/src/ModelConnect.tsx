import type { Client } from "./api";
import { Copy } from "./Connect";
import type { Model } from "./domain";
import { modelExample } from "./modelPage";
import { HelpTip } from "./ui";
import { useResource } from "./useResource";

const parseKeyed = (value: unknown) => (value as { mode?: string } | null)?.mode === "keys";

export function ModelConnect({ model, client }: { model: Model; client: Client }) {
  const keyed = useResource(client, "juiced/access", parseKeyed, 0, true);
  const example = modelExample(model, client.base || location.origin, keyed.data ?? client.keyed);
  if (!example) return null;
  return <section className="inspector-section model-connect" aria-label="Connect">
    <div className="section-heading"><div className="page-title"><h3>Connect</h3><HelpTip label="Connect">Apps need the service's address and this exact model ID. Connect in the main menu lists the address each kind of client expects.</HelpTip></div></div>
    <dl className="connect-facts">
      <div><dt>Model ID</dt><dd><code>{model.id}</code><Copy value={model.id} label="Copy model ID" /></dd></div>
      <div><dt>Endpoint</dt><dd><code>{example.endpoint}</code><Copy value={example.endpoint} label="Copy endpoint" /></dd></div>
    </dl>
    <pre className="code-block" tabIndex={0} aria-label="Example request">{example.text}</pre>
    <div className="action-row wrap"><Copy value={example.text} label="Copy example request" text="Copy request" />{example.text.includes("YOUR_API_KEY") && <span className="field-help">Replace YOUR_API_KEY with a key from Connect.</span>}</div>
    {model.policy === "disabled" && <p className="field-help">This model is Disabled, so requests fail until you choose On demand or Hot.</p>}
    {example.note && <p className="field-help">{example.note}</p>}
  </section>;
}
