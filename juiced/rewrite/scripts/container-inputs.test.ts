import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { dirname, relative, resolve } from "node:path";
import { Glob } from "bun";

const root = resolve(import.meta.dir, "../../..");
const ui = resolve(root, "juiced/rewrite/ui");

test("the container copies every file the console's type check reads from outside the console", () => {
  const containerfile = readFileSync(resolve(root, "juiced/rewrite/container/Containerfile"), "utf8");
  const stage = containerfile.slice(containerfile.indexOf(" AS ui"), containerfile.indexOf(" AS runtime"));
  const outside = new Set<string>();
  for (const folder of ["src", "test", "e2e", "scripts"]) for (const file of new Glob(`${folder}/**/*.{ts,tsx}`).scanSync(ui)) {
    const path = resolve(ui, file);
    for (const [, target] of readFileSync(path, "utf8").matchAll(/(?:from|import) "(\.[^"]+)"/g)) {
      const imported = resolve(dirname(path), target!);
      if (relative(ui, imported).startsWith("..")) outside.add(relative(root, imported));
    }
  }
  expect(outside.size).toBeGreaterThan(0);
  expect([...outside].filter((path) => !stage.includes(`COPY ${path} `))).toEqual([]);
});
