import { expect, test } from "bun:test";
import type { Model } from "../src/domain";
import { parseLocal } from "../src/localLibraryData";
import { quantRows } from "../src/ModelQuants";
import { diskBytes, sortModels } from "../src/Models";
import { parseRemoval, removalSteps } from "../src/RemoveModel";
import { parseRemovals, parseRemovalsResult, removalsSummary, rowNote } from "../src/RemoveModels";

test("a loaded model's removal says it is unloaded first and what else happens before the delete", () => {
  const plan = parseRemoval({ removable: true, revision: 3, unload: true, active_requests: 2, downloads: [{ pull: "p", name: "acme/Demo Q8_0" }], deletes: [], keeps: [] });
  expect([plan.unload, plan.activeRequests, plan.downloads]).toEqual([true, 2, ["acme/Demo Q8_0"]]);
  expect(removalSteps(plan)).toBe("It has 2 requests running. New requests stop and Juiced waits up to 30 s for them to finish. It is loaded, so Juiced unloads it first. Cancels the download of acme/Demo Q8_0.");
  expect(removalSteps(parseRemoval({ removable: true, deletes: [], keeps: [] }))).toBeNull();
});

test("several models: one preview with the total freed and each refusal, then the outcome per model", () => {
  const plan = parseRemovals({
    models: [
      { model: "a", revision: 2, removable: true, refusal: null, unload: true, active_requests: 0 },
      { model: "b", revision: 5, removable: true, refusal: null, unload: false, active_requests: 1 },
      { model: "c", revision: 1, removable: false, refusal: { code: "model_files_read_only", message: "c.gguf is in a read-only folder." }, unload: false, active_requests: 0 },
    ],
    freed_bytes: 2 * 1024 ** 3, deletes: [{ name: "a.gguf" }, { name: "ab.gguf" }],
    keeps: [{ name: "bc.gguf", reason: "shared", used_by: ["c"], location: "/hub/bc.gguf" }], downloads: [],
  });
  expect(plan.models.map((row) => [row.model, row.revision, row.removable, row.refusal])).toEqual([["a", 2, true, null], ["b", 5, true, null], ["c", 1, false, "c.gguf is in a read-only folder."]]);
  expect([plan.freedBytes, plan.deletes, plan.keeps[0]!.usedBy]).toEqual([2 * 1024 ** 3, 2, ["c"]]);
  expect(plan.models.map(rowNote)).toEqual(["Unloads first", "1 request running; unloads when it finishes", null]);
  expect(() => parseRemovals({})).toThrow();

  const result = parseRemovalsResult({
    models: [{ model: "a", removed: true, refusal: null }, { model: "b", removed: false, refusal: { code: "model_busy", message: "1 request was still running on b after 30 s." }, disabled: true }],
    freed_bytes: 1024 ** 3, kept: [{ name: "x.gguf", reason: "undeleted" }, { name: "bc.gguf", reason: "shared" }],
  });
  expect(result.models[1]).toEqual({ model: "b", removed: false, refusal: "1 request was still running on b after 30 s.", disabled: true });
  expect(removalsSummary(result)).toBe("Removed 1 model and freed 1.0 GiB. 1 model stayed. 1 file couldn't be deleted; review them under Storage.");
  expect(removalsSummary(parseRemovalsResult({ models: [{ model: "a", removed: false }] }))).toBe("No model was removed. 1 model stayed.");
});

test("Installed sorts by disk size from the files each model uses", () => {
  const inventory = parseLocal({ groups: [{ id: "g", name: "g", quants: [], files: [
    { id: "f1", name: "a.gguf", bytes: 30, used_by: ["a"] }, { id: "f2", name: "shared.gguf", bytes: 5, used_by: ["a", "b"] }, { id: "f3", name: "c.gguf", bytes: 100, used_by: ["c"] },
  ] }] });
  const disk = diskBytes(inventory);
  expect([...disk]).toEqual([["a", 35], ["b", 5], ["c", 100]]);
  const models = ["a", "b", "c", "none"].map((id) => ({ id, loaded: false, state: "unloaded", policy: "disabled" }) as Model);
  expect(sortModels(models, { key: "disk", descending: true }, disk).map((model) => model.id)).toEqual(["c", "a", "b", "none"]);
  expect(sortModels(models, { key: "disk", descending: false }, disk).map((model) => model.id)).toEqual(["none", "b", "a", "c"]);
});

test("quants on disk that are not a model carry the files Delete removes", () => {
  const group = parseLocal({ groups: [{ id: "hf:acme/Demo-GGUF", repo: "acme/Demo-GGUF", name: "Demo-GGUF",
    quants: [
      { label: "Q4_K_M", file: "f4", bytes: 40, files: ["f4"], used_by: ["demo"] },
      { label: "Q2_K", file: "f2", bytes: 20, files: ["f2"], used_by: [], install: { state: "unusable", message: "Not a model." } },
      { label: "Q6_K", file: "p1", parts: 2, complete: false, bytes: 30, files: ["p1"], used_by: [] },
    ],
    files: [{ id: "f4", name: "Demo-Q4_K_M.gguf" }, { id: "f2", name: "Demo-Q2_K.gguf" }, { id: "p1", name: "Demo-Q6_K-00001-of-00002.gguf" }] }] }).groups[0]!;
  const { rows } = quantRows({ id: "demo" }, [], group, null);
  expect(rows.filter((row) => row.kind === "pending" || row.kind === "partial").map((row) => [row.kind, row.label, "files" in row ? row.files : null, "size" in row ? row.size : null])).toEqual([["pending", "Q2_K", ["f2"], 20], ["partial", "Q6_K", ["p1"], 30]]);
});
