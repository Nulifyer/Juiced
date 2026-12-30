import { expect, test } from "bun:test";

const read = (path: string) => Bun.file(new URL(path, import.meta.url)).text();

test("Barista's console map names every screen and tab", async () => {
  const [app, models, barista] = await Promise.all([read("../src/App.tsx"), read("../src/Models.tsx"), read("../../service/src/barista.rs")]);
  const map = barista.match(/const CONSOLE_MAP: &str = "([^"]+)"/)![1]!;
  const labels = (source: string) => [...source.matchAll(/\["[a-z]+", (?:downloads \? `[^`]*` : )?"([^"]+)"/g)].map((match) => match[1]!);
  const screens = labels(app.slice(app.indexOf("const destinations"), app.indexOf("] as const satisfies")));
  const tabs = labels(app.slice(app.indexOf("const tabs"), app.indexOf("<nav aria-label")));
  const sections = labels(models.slice(models.indexOf("const tabs = [[\"overview")).split("\n")[0]!);
  expect(screens.length + tabs.length + sections.length).toBe(25);
  for (const label of [...screens, ...tabs, ...sections]) expect(map).toContain(label);
});
