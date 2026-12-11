import { bytes } from "./domain";
import type { TensorView } from "./libraryData";

const share = (percent: number) => percent > 0 && percent < 1 ? "<1%" : `${Math.round(percent)}%`;

/** A build's tensor types by the bytes they hold, largest first. */
export function TensorTypes({ tensors, limit = 6 }: { tensors: TensorView; limit?: number }) {
  const shown = tensors.types.slice(0, limit), rest = tensors.types.slice(limit);
  const restShare = rest.reduce((sum, kind) => sum + kind.percent, 0);
  return <div className="tensor-types">
    <span className="field-label">Tensor types</span>
    <ul aria-label="Tensor types by size">{shown.map((kind) => <li key={kind.type}>
      <span className="tensor-type">{kind.type}</span>
      <span className="meter" role="img" aria-label={`${kind.type}: ${share(kind.percent)} of the model's bytes in ${kind.tensors} tensors`}><span style={{ width: `${Math.min(100, kind.percent)}%` }} /></span>
      <span className="numeric muted">{share(kind.percent)}</span>
    </li>)}</ul>
    {rest.length > 0 && <p className="field-help">{rest.length} more {rest.length === 1 ? "type holds" : "types hold"} {share(restShare)}.</p>}
    {tensors.tableBytes > 0 && <p className="field-help">Leaves out the per-layer table, {bytes(tensors.tableBytes)} in {tensors.tableTensors} {tensors.tableTensors === 1 ? "tensor" : "tensors"}, which the engine reads from disk.</p>}
  </div>;
}
