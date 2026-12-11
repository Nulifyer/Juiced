import { expect, test } from "bun:test";
import { adapterScale, drafterStatus, parseCompanions } from "../src/companionsData";

test("a model's companions read with their sizes and why a drafter sits out", () => {
  const companions = parseCompanions({
    projector: { name: "mmproj.gguf", bytes: 800, in_use: false },
    drafter: { name: "dflash-M-Q8_0.gguf", bytes: 500, kind: "dflash", spec_type: "draft-dflash", in_use: false, idle_reason: "parallel_slots", support: "supported" },
    adapter: { name: "adapter.gguf", bytes: 90, scale: 0.5, in_use: true },
  })!;
  expect(companions.projector).toEqual({ name: "mmproj.gguf", bytes: 800, inUse: false });
  expect(companions.drafter).toMatchObject({ kind: "dflash", inUse: false, idleReason: "parallel_slots" });
  expect(companions.adapter).toEqual({ name: "adapter.gguf", bytes: 90, scale: 0.5, inUse: true });
  expect(drafterStatus(companions.drafter!)).toBe("Not used while more than one slot runs. Set Slots to 1 to draft.");
  expect(drafterStatus({ ...companions.drafter!, support: "needs_engine_update" })).toContain("Needs an engine update");
  expect(drafterStatus({ ...companions.drafter!, idleReason: "operator_spec_type" })).toContain("--spec-type");
  expect(drafterStatus({ ...companions.drafter!, idleReason: null, inUse: true })).toBeNull();
  expect(parseCompanions({ projector: null, drafter: null, adapter: null })).toBeNull();
  expect(parseCompanions(undefined)).toBeNull();
});

test("an adapter scale is a number from -4 to 4 other than 0", () => {
  expect(adapterScale("0.75")).toBe(0.75);
  expect(adapterScale("-1")).toBe(-1);
  for (const text of ["", "0", "4.5", "abc", "NaN"]) expect(adapterScale(text)).toBeNull();
});
