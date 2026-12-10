import { useState } from "react";
import type { Client } from "./api";
import { bytes } from "./domain";
import { plainError } from "./modelErrors";
import { notify } from "./toast";
import { Button, Dialog } from "./ui";

const BATCH = 64;

/** Deletes files no model uses, in batches the service accepts. Returns the bytes freed. */
export async function deleteFiles(client: Client, files: string[]): Promise<number> {
  let freed = 0;
  for (let start = 0; start < files.length; start += BATCH) {
    const reply = await client.request<{ freed_bytes?: number }>("juiced/library/local/delete", { files: files.slice(start, start + BATCH) });
    freed += reply.freed_bytes ?? 0;
  }
  return freed;
}

/** One confirmation before deleting files on disk that are not a model. */
export function DeleteFiles({ client, name, files, size, onClose, onDeleted }: { client: Client; name: string; files: string[]; size: number; onClose: () => void; onDeleted: () => void | Promise<void> }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  async function run() {
    setBusy(true); setError("");
    try {
      const freed = await deleteFiles(client, files);
      notify(`Deleted ${name}. Freed ${bytes(freed)}.`);
      onClose();
      await onDeleted();
    } catch (failure) { setError(plainError(failure, "The files weren't deleted. Retry.")); }
    finally { setBusy(false); }
  }
  return <Dialog title={`Delete ${name}?`} onClose={onClose}>
    <p>Deletes {files.length} {files.length === 1 ? "file" : "files"} and frees {bytes(size)}. No model uses {files.length === 1 ? "it" : "them"}. This can't be undone.</p>
    {error && <p className="inline-error" role="alert">{error}</p>}
    <div className="dialog-actions"><Button onClick={onClose}>Cancel</Button><Button variant="danger" disabled={busy} onClick={() => void run()}>{busy ? "Deleting…" : "Delete"}</Button></div>
  </Dialog>;
}
