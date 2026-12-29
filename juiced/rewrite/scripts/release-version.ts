// Moves the release version that the install docs and the Compose file pin.
// `bun scripts/release-version.ts 0.12.1`
import { createHash } from "node:crypto";
import { join } from "node:path";

const root = join(import.meta.dir, "../../..");
export const pinned = ["README.md", "deploy/compose/compose.yaml", "docs/guide/install/README.md", "docs/guide/install/compose.md", "docs/guide/maintenance.md"];
const pin = /(ghcr\.io\/nulifyer\/juiced:v|`v)\d+\.\d+\.\d+(?=[}`\s])/g;

export const moveVersion = (text: string, version: string) => text.replace(pin, `$1${version}`);

export function movedSnapshot(snapshot: string, path: string, before: string, after: string): string {
  const hash = (text: string) => createHash("sha256").update(text).digest("hex");
  return snapshot.includes(`"path": "${path}"`) ? snapshot.replace(hash(before), hash(after)) : snapshot;
}

if (import.meta.main) {
  const version = process.argv[2] ?? "";
  if (!/^\d+\.\d+\.\d+$/.test(version)) throw new Error("Give a version such as 0.12.1.");
  const snapshotPath = join(root, "juiced/rewrite/MAIN-SNAPSHOT.json");
  let snapshot = await Bun.file(snapshotPath).text();
  for (const path of pinned) {
    const before = await Bun.file(join(root, path)).text();
    const after = moveVersion(before, version);
    if (!after.includes(`v${version}`)) throw new Error(`${path} pins no release version.`);
    snapshot = movedSnapshot(snapshot, path, before, after);
    await Bun.write(join(root, path), after);
  }
  await Bun.write(snapshotPath, snapshot);
}
