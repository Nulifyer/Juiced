import { expect, test } from "bun:test";
import { compare, level, move, moveImage, moveLock, newest, newestImage, nextVersion, notes, type Release } from "./engine-pins";

const sha = (letter: string) => letter.repeat(64);
const release = (tag_name: string, assets: [string, number, string][]): Release => ({
  tag_name, published_at: "2026-12-29T00:00:00Z", html_url: "", draft: false, prerelease: false,
  assets: assets.map(([name, size, letter]) => ({ name, size, digest: `sha256:${sha(letter)}` })),
});
const LLM = "service/src/engines/catalog/llm.rs";
const TEST = "rust-tests/tests/engines.rs";

test("dotted versions raise the matching part and build counters are patches", () => {
  expect(level("mistral.rs-v0.9.5", "mistral.rs-v0.9.6")).toBe("patch");
  expect(level("mistral.rs-v0.9.5", "mistral.rs-v0.10.0")).toBe("minor");
  expect(level("whisper.cpp-v1.9.6", "whisper.cpp-v2.0.0")).toBe("minor");
  expect(level("llama.cpp-b13729", "llama.cpp-b13800")).toBe("patch");
  expect(level("2026.11.12-2763a3e277ce", "2026.12.02-0a1b2c3d4e5f")).toBe("patch");
  expect(level("stable-diffusion.cpp-master-1221-9e2415c", "stable-diffusion.cpp-master-1352-400a530")).toBe("patch");
});

test("the highest change decides the next Juiced version", () => {
  const tags = ["v0.11.9", "v0.11.55", "v0.12.0-rc1", "engine-tabbyapi-1", ""];
  expect(nextVersion(tags, ["patch"])).toBe("0.11.56");
  expect(nextVersion(tags, ["patch", "minor"])).toBe("0.12.0");
});

test("only a newer release of the same series replaces a pin", () => {
  const releases = [release("llama.cpp-b900", []), release("llama.cpp-b13800", []), release("llama.cpp-b13721", []), release("llama.cpp-v2.0.0", []), release("ik_llama.cpp-b99999", [])];
  expect(newest("llama.cpp-", "llama.cpp-b13729", releases)?.tag_name).toBe("llama.cpp-b13800");
  expect(newest("llama.cpp-", "llama.cpp-b13800", releases)).toBeNull();
  expect(compare("x-master-1352-400a530", "x-master-1221-9e2415c")).toBeGreaterThan(0);
});

const old = release("llama.cpp-b1", [["llama-b1-linux-cuda-sm_80.tar.gz", 1000001, "a"], ["llama-b1-linux-cpu.tar.gz", 1000002, "b"], ["SHA256SUMS", 5, "c"]]);
const files = () => new Map([
  [LLM, `const TAG: &str = "llama.cpp-b1";\nconcat!("llama-b1-linux-cuda-", $sm)\ncuda!("sm_80", 1000001, "${sha("a")}")\n("llama-b1-linux-cpu.tar.gz", 1000002, "${sha("b")}")\n"llama.cpp-b10"`],
  [TEST, `"llama-b1/llama-server" "${sha("b")}" assert_eq!(bytes, 1000002);`],
]);

test("commit hashes are recognised by position, not by their letters", () => {
  const sd = (tag: string) => release(`stable-diffusion.cpp-${tag}`, []);
  expect(newest("stable-diffusion.cpp", "stable-diffusion.cpp-master-1352-400a530", [sd("master-1360-1234567")])?.tag_name).toEndWith("1234567");
  expect(newest("llama.cpp-", "llama.cpp-b99999", [release("llama.cpp-b100000", [])])?.tag_name).toBe("llama.cpp-b100000");
});

test("the notes name other changes on main but not records", () => {
  const text = notes([], [], ["feat(engines): a recipe", "docs(records): a ledger", ""]);
  expect(text).toContain("- feat(engines): a recipe");
  expect(text).not.toContain("ledger");
});

test("a move rewrites tags, names, sizes and digests in the catalog and the tests", () => {
  const next = release("llama.cpp-b2", [["llama-b2-linux-cuda-sm_80.tar.gz", 1000003, "d"], ["llama-b2-linux-cpu.tar.gz", 1000004, "e"]]);
  const moved = move(files(), "llama.cpp-", old, next);
  expect(moved.assets).toHaveLength(2);
  expect(moved.files.get(LLM)).toBe(`const TAG: &str = "llama.cpp-b2";\nconcat!("llama-b2-linux-cuda-", $sm)\ncuda!("sm_80", 1000003, "${sha("d")}")\n("llama-b2-linux-cpu.tar.gz", 1000004, "${sha("e")}")\n"llama.cpp-b10"`);
  expect(moved.files.get(TEST)).toBe(`"llama-b2/llama-server" "${sha("e")}" assert_eq!(bytes, 1000004);`);
});

test("a release that lacks a pinned build, or a size that disagrees, is refused", () => {
  expect(() => move(files(), "llama.cpp-", old, release("llama.cpp-b2", [["llama-b2-linux-cpu.tar.gz", 4, "e"]]))).toThrow("has no llama-b2-linux-cuda-sm_80.tar.gz");
  const wrong = files();
  wrong.set(LLM, wrong.get(LLM)!.replace("1000001", "7"));
  expect(() => move(wrong, "llama.cpp-", old, release("llama.cpp-b2", [["llama-b2-linux-cuda-sm_80.tar.gz", 3, "d"], ["llama-b2-linux-cpu.tar.gz", 4, "e"]]))).toThrow("pins 7 bytes");
});

test("a new bundled runtime needs a person", () => {
  expect(() => move(files(), "thenoise-", release("thenoise-thenoise-0.20.0-rocm10.3.0", []), release("thenoise-thenoise-0.21.0-rocm11.0.0", []))).toThrow("bundled runtime");
});

test("dated releases with a commit follow their date", () => {
  const futo = (tag: string) => release(tag, []);
  expect(newest("", "2026.11.12-2763a3e277ce", [futo("2026.10.30-ffffffffffff"), futo("2026.12.02-0a1b2c3d4e5f")])?.tag_name).toBe("2026.12.02-0a1b2c3d4e5f");
  expect(newest("", "2026.11.12-2763a3e277ce", [futo("2026.11.12-2763a3e277ce")])).toBeNull();
});

test("an image moves only to a build every series publishes", () => {
  const tags = ["cpu-server-10", "cu13-server-10", "cpu-server-12", "cpu-server-11", "cu13-server-11", "cu13-swap-13", "cpu-server-11-ab12cd3"];
  expect(newestImage("10", tags, ["cpu-server", "cu13-server"])).toBe("11");
  expect(newestImage("11", tags, ["cpu-server", "cu13-server"])).toBeNull();
});

test("an image move replaces its manifest and each kept layer by position", () => {
  const text = `("cpu-server-10", "${sha("a")}") Layer { position: 1, sha256: "${sha("c")}", bytes: 20, members }`;
  const manifest = (digest: string, layers: [string, number][]) => ({ digest: sha(digest), layers: layers.map(([letter, size]) => ({ digest: `sha256:${sha(letter)}`, size })) });
  const old = manifest("a", [["b", 10], ["c", 20]]);
  expect(moveImage(text, "cpu-server-10", "cpu-server-11", old, manifest("d", [["b", 10], ["e", 30]]))).toBe(`("cpu-server-11", "${sha("d")}") Layer { position: 1, sha256: "${sha("e")}", bytes: 30, members }`);
  expect(() => moveImage(text, "cpu-server-10", "cpu-server-11", old, manifest("d", [["b", 10]]))).toThrow("1 layers, not 2");
});

test("a new lock changes only its own environment", () => {
  const block = (name: string, version: string) => `static ${name}: Environment = Environment {\n    version: "vllm ${version} (CUDA 13.0)",\n        lock: include_str!("locks/${name}-${version}.txt"),\n        lock_sha256: "${sha("a")}",\n    release: Some("${version}"),\n};\n`;
  const moved = moveLock(block("one", "0.34.0") + block("two", "0.34.0"), "0.34.0", "0.36.0", { from: "two-0.34.0.txt", to: "two-0.36.0.txt", text: "x" });
  expect(moved).toStartWith(block("one", "0.34.0"));
  expect(moved).toContain('version: "vllm 0.36.0 (CUDA 13.0)"');
  expect(moved).toContain('include_str!("locks/two-0.36.0.txt")');
  expect(moved).toContain('release: Some("0.36.0")');
});
