import { expect, test } from "bun:test";
import { join } from "node:path";
import { moveVersion, pinned } from "./release-version";

test("a release moves Juiced's own pins and no other version", () => {
  expect(moveVersion("ghcr.io/nulifyer/juiced:v0.1.2\n`v0.1.2` ${X:-ghcr.io/nulifyer/juiced:v0.1.2} llama.cpp b1 v0.1.2", "3.4.5"))
    .toBe("ghcr.io/nulifyer/juiced:v3.4.5\n`v3.4.5` ${X:-ghcr.io/nulifyer/juiced:v3.4.5} llama.cpp b1 v0.1.2");
});

test("every listed file pins a release", async () => {
  for (const path of pinned) {
    const text = await Bun.file(join(import.meta.dir, "../../..", path)).text();
    expect(moveVersion(text, "99.0.0"), path).toContain("v99.0.0");
  }
});
