// Moves the engine catalog's pins to the newest published builds and works out the next Juiced
// version. `bun scripts/engine-pins.ts [--write] [--out FILE]`; without --write it only reports.
// ENGINE_HOLD names engines to leave alone, separated by spaces. Python engines are locked again
// from catalog/locks/environments.json with uv, or $UV, when ENGINE_PYTHON=true: no automatic test
// runs them, so a person decides.
import { Glob } from "bun";
import { resolve } from "node:path";

export type Asset = { name: string; size: number; digest: string | null };
export type Release = { tag_name: string; published_at: string; html_url: string; draft: boolean; prerelease: boolean; assets: Asset[] };
export type Level = "minor" | "patch";
export type Move = { old: Asset; new: Asset };
export type Change = { engine: string; from: string; to: string; level: Level; url: string; repository: string; assets: Move[] };
export type Held = { engine: string; from: string; to: string; reason: string };

export type Manifest = { digest: string; layers: { digest: string; size: number }[] };
export type Environment = { engine: string; name: string; package?: string; wheel?: string; platform?: string; torch_backend?: string; indexes?: string[]; requirements: string[] };
export type Lock = { from: string; to: string; text: string };

const REPOSITORY = "Nulifyer/engine-builds";
/** Repositories whose own releases the catalog pins, by the start of the tags it follows. */
const PROJECTS = [
  { engine: "futo-transcribe", repository: "Nulifyer/futo-transcribe", tag: "" },
  { engine: "llama-xdna-hybrid", repository: "Nulifyer/llama-xdna-hybrid", tag: "rocm-" },
];
const IMAGES = { engine: "ik_llama.cpp", repository: "ikawrakow/ik-llama-cpp", url: "https://github.com/ikawrakow/ik_llama.cpp/pkgs/container/ik-llama-cpp", series: ["cpu-server", "cu13-server"] };
const LOCKS = "service/src/engines/catalog/locks";
const ROOT = resolve(import.meta.dir, "..");
const CATALOG = ["service/src/engines/catalog/llm.rs", "service/src/engines/catalog/media.rs"];
const FOLLOWERS = ["service/src/engines/*.rs", "rust-tests/tests/*.rs", "ui/scripts/*.ts"];

const hash = /(?<=\d-)[0-9a-f]{7,40}$/;
const shape = (tag: string) => tag.replace(hash, "H").replace(/\d+/g, "N");
const numbers = (tag: string) => (tag.replace(hash, "").match(/\d+/g) ?? []).map(Number);

export function compare(left: string, right: string): number {
  const [a, b] = [numbers(left), numbers(right)];
  for (let i = 0; i < Math.max(a.length, b.length); i++) if ((a[i] ?? 0) !== (b[i] ?? 0)) return (a[i] ?? 0) - (b[i] ?? 0);
  return 0;
}

/** Dotted versions follow semantic versioning; build counters such as b13729 and dates only ever count up, so they are patches. */
export function level(from: string, to: string): Level {
  const [a, b] = [from, to].map((tag) => tag.match(/(\d+)\.(\d+)/));
  const dated = a?.[1]?.length === 4;
  return a && b && !dated && (a[1] !== b[1] || a[2] !== b[2]) ? "minor" : "patch";
}

export function latestVersion(tags: string[]): [number, number, number] {
  const versions = tags.map((tag) => tag.match(/^v(\d+)\.(\d+)\.(\d+)$/)).filter((match) => match !== null).map((match) => [Number(match[1]), Number(match[2]), Number(match[3])] as [number, number, number]);
  const latest = versions.sort((a, b) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2]).at(-1);
  if (!latest) throw new Error("no released version tag");
  return latest;
}

export function nextVersion(tags: string[], levels: Level[]): string {
  const [major, minor, patch] = latestVersion(tags);
  return levels.includes("minor") ? `${major}.${minor + 1}.0` : `${major}.${minor}.${patch + 1}`;
}

/** The newest release of the pin's series, or null when the pin is current. */
export function newest(prefix: string, pinned: string, releases: Release[]): Release | null {
  return releases
    .filter((release) => !release.draft && !release.prerelease && release.tag_name.startsWith(prefix) && shape(release.tag_name) === shape(pinned) && compare(release.tag_name, pinned) > 0)
    .sort((a, b) => compare(b.tag_name, a.tag_name))[0] ?? null;
}

const digest = (asset: Asset) => asset.digest?.match(/^sha256:([0-9a-f]{64})$/)?.[1] ?? null;

/** Rewrites every pinned tag, asset name, size and digest of one engine. Throws when the new release cannot replace the old one exactly. */
export function move(files: Map<string, string>, prefix: string, old: Release, next: Release): { files: Map<string, string>; assets: Move[] } {
  const [from, to] = [old.tag_name, next.tag_name].map((tag) => tag.slice(prefix.length)) as [string, string];
  const runtime = (tag: string) => tag.match(/rocm[\d.]+/)?.[0];
  if (runtime(from) !== runtime(to)) throw new Error(`the bundled runtime moved from ${runtime(from)} to ${runtime(to)}`);
  const tokens = ([[from, to], [from.replace(/^\D+/, ""), to.replace(/^\D+/, "")]] as const).filter(([token], index) => index === 0 || token.includes("."));
  const catalog = CATALOG.map((path) => files.get(path) ?? "").join("\n");
  const replace = new Map<string, string>([[old.tag_name, next.tag_name]]);
  const assets: Move[] = [];
  const sizes: { size: number; sha: string; newSize: number }[] = [];
  for (const asset of old.assets) {
    const sha = digest(asset);
    if (!sha || !catalog.includes(sha)) continue;
    const token = tokens.find(([token]) => asset.name.includes(token));
    const name = token ? asset.name.replace(token[0], token[1]) : asset.name;
    const found = next.assets.find((candidate) => candidate.name === name);
    const newSha = found && digest(found);
    if (found && !Number.isSafeInteger(found.size)) throw new Error(`${name} has no usable size`);
    if (!found || !newSha) throw new Error(`${next.tag_name} has no ${name} with a digest`);
    if (token) {
      const end = asset.name.indexOf(token[0]) + token[0].length;
      replace.set(asset.name.slice(0, end), asset.name.slice(0, end).replace(token[0], token[1]));
    }
    replace.set(sha, newSha);
    sizes.push({ size: asset.size, sha, newSize: found.size });
    assets.push({ old: asset, new: found });
  }
  if (!assets.length) throw new Error(`no pinned digest belongs to ${old.tag_name}`);
  const result = new Map<string, string>();
  for (const [path, text] of files) {
    let output = text;
    for (const { size, sha, newSize } of sizes) {
      output = output.replace(new RegExp(`(\\d+)(,\\s*"${sha}")`, "g"), (_, bytes: string, rest: string) => {
        if (Number(bytes) !== size) throw new Error(`${path} pins ${bytes} bytes for ${sha}, but the release says ${size}`);
        return `${newSize}${rest}`;
      });
    }
    if (!CATALOG.includes(path)) for (const { size, newSize } of sizes) if (size > 1_000_000) output = output.replace(new RegExp(`\\b${size}\\b`, "g"), String(newSize));
    for (const [before, after] of replace) output = output.replaceAll(new RegExp(`${before.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}(?![0-9])`, "g"), after);
    result.set(path, output);
  }
  const moved = CATALOG.map((path) => result.get(path) ?? "").join("\n");
  for (const { old: asset, new: found } of assets) {
    if (!moved.includes(digest(found)!)) throw new Error(`${found.name} was not pinned`);
    if (digest(asset) !== digest(found) && moved.includes(digest(asset)!)) throw new Error(`${asset.name} is still pinned`);
  }
  return { files: result, assets };
}

/** The newest build number every series publishes, when it is later than the pinned one. */
export function newestImage(pinned: string, tags: string[], series: string[]): string | null {
  const number = (tag: string, name: string) => tag.match(new RegExp(`^${name}-(\\d+)$`))?.[1];
  const common = tags.map((tag) => number(tag, series[0]!)).filter((build) => build !== undefined && Number(build) > Number(pinned) && series.every((name) => tags.includes(`${name}-${build}`)));
  return common.sort((a, b) => Number(b) - Number(a))[0] ?? null;
}

/** Rewrites one image pin: its tag, manifest digest and the digest and size of each layer the catalog keeps. */
export function moveImage(text: string, from: string, to: string, old: Manifest, next: Manifest): string {
  if (old.layers.length !== next.layers.length) throw new Error(`${to} has ${next.layers.length} layers, not ${old.layers.length}`);
  const bare = (digest: string) => digest.replace(/^sha256:/, "");
  if (!text.includes(bare(old.digest))) throw new Error(`${from} is not pinned at ${old.digest}`);
  let output = text.replaceAll(`"${from}"`, `"${to}"`).replaceAll(bare(old.digest), bare(next.digest));
  let kept = 0;
  old.layers.forEach((layer, position) => {
    output = output.replace(new RegExp(`(position: ${position},\\s*sha256: )"${bare(layer.digest)}"(,\\s*bytes: )\\d+`, "g"), (_, before: string, between: string) => {
      kept++;
      return `${before}"${bare(next.layers[position]!.digest)}"${between}${next.layers[position]!.size}`;
    });
  });
  if (!kept) throw new Error(`no pinned layer belongs to ${from}`);
  return output;
}

/** Points one Python environment at its new lock. */
export function moveLock(text: string, from: string, to: string, lock: Lock): string {
  const at = text.indexOf(`include_str!("locks/${lock.from}")`);
  const start = text.lastIndexOf("Environment = Environment {", at), end = text.indexOf("\n};", at);
  if (at < 0 || start < 0 || end < 0) throw new Error(`${lock.from} is not in the catalog`);
  const sha = new Bun.CryptoHasher("sha256").update(lock.text).digest("hex");
  const block = text.slice(start, end)
    .replace(lock.from, lock.to)
    .replace(/(lock_sha256:\s*)"[0-9a-f]{64}"/, `$1"${sha}"`)
    .replace(/(version: "[^"]*?)\d+\.\d+[\w.]*/, `$1${to}`)
    .replace(new RegExp(`(release: Some\\("v?)${from.replaceAll(".", "\\.")}"`), `$1${to}"`);
  if (!block.includes(sha) || !new RegExp(`release: Some\\("v?${to.replaceAll(".", "\\.")}"`).test(block)) throw new Error(`${lock.from} could not be replaced`);
  return text.slice(0, start) + block + text.slice(end);
}

export function notes(changes: Change[], held: Held[], commits: string[]): string {
  const version = (engine: string, tag: string) => tag.startsWith(`${engine}-`) ? tag.slice(engine.length + 1) : tag;
  const line = (change: Change) => `- [${change.engine} ${version(change.engine, change.to)}](${change.url}), from ${version(change.engine, change.from)}`;
  const parts = [`Engine updates:\n\n${changes.map(line).join("\n")}`];
  const others = commits.filter((subject) => subject && !/^(docs|test|ci)\b/.test(subject));
  if (others.length) parts.push(`Also in this release:\n\n${others.map((subject) => `- ${subject}`).join("\n")}`);
  if (held.length) parts.push(`Not updated:\n\n${held.map((item) => `- ${item.engine} ${version(item.engine, item.to)}: ${item.reason}`).join("\n")}`);
  return `${parts.join("\n\n")}\n`;
}

async function get(url: string): Promise<unknown> {
  const token = url.startsWith("https://api.github.com/") ? process.env.GH_TOKEN : undefined;
  const response = await fetch(url, { headers: token ? { authorization: `Bearer ${token}` } : {} });
  if (!response.ok) throw new Error(`${url} answered ${response.status}`);
  return response.json();
}

async function manifests(): Promise<{ tags: string[]; read: (tag: string) => Promise<Manifest> }> {
  const base = "https://ghcr.io";
  const { token } = (await get(`${base}/token?scope=repository:${IMAGES.repository}:pull`)) as { token: string };
  const request = async (path: string) => {
    const response = await fetch(`${base}/v2/${IMAGES.repository}/${path}`, { headers: { authorization: `Bearer ${token}`, accept: "application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.docker.distribution.manifest.v2+json" } });
    if (!response.ok) throw new Error(`${IMAGES.repository} ${path} answered ${response.status}`);
    return response.text();
  };
  const read = async (reference: string): Promise<Manifest> => {
    const text = await request(`manifests/${reference}`);
    const document = JSON.parse(text);
    if (document.manifests) return read(document.manifests.find((entry: any) => entry.platform?.os === "linux" && entry.platform?.architecture === "amd64").digest);
    return { digest: new Bun.CryptoHasher("sha256").update(text).digest("hex"), layers: document.layers };
  };
  return { tags: JSON.parse(await request("tags/list?n=10000")).tags, read };
}

/** The newest stable version of a Python engine and, for one released as wheels, that release. */
async function published(environment: Environment): Promise<{ version: string; url: string; release?: Release }> {
  if (environment.package) {
    const { info } = (await get(`https://pypi.org/pypi/${environment.package}/json`)) as { info: { version: string } };
    return { version: info.version, url: `https://pypi.org/project/${environment.package}/${info.version}/` };
  }
  const repository = environment.wheel!.split("/").slice(0, 2).join("/");
  const release = (await get(`https://api.github.com/repos/${repository}/releases/latest`)) as Release;
  return { version: release.tag_name.replace(/^v/, ""), url: release.html_url, release };
}

async function lock(environment: Environment, version: string, release?: Release): Promise<string> {
  let wheel = "";
  if (environment.wheel) {
    const name = environment.wheel.split("/")[2]!.replace("{version}", version);
    const asset = release?.assets.find((candidate) => candidate.name === name);
    const sha = asset && digest(asset);
    if (!sha) throw new Error(`the release has no ${name} with a digest`);
    wheel = `https://github.com/${environment.wheel.split("/").slice(0, 2).join("/")}/releases/download/${release!.tag_name}/${name.replaceAll("+", "%2B")}#sha256=${sha}`;
  }
  const [primary, ...extra] = environment.indexes ?? [];
  const index = primary ? ["--index-url", primary, ...extra.flatMap((url) => ["--extra-index-url", url]), "--index-strategy", "unsafe-best-match"] : ["--torch-backend", environment.torch_backend!];
  const input = environment.requirements.map((line) => line.replace("{version}", version).replace("{wheel}", wheel)).join("\n");
  const uv = Bun.spawn([process.env.UV ?? "uv", "pip", "compile", "-", "--python-version", "3.12", "--python-platform", environment.platform ?? "x86_64-manylinux_2_28", "--generate-hashes", "--no-header", "--no-annotate", "--quiet", ...index], { stdin: new Blob([`${input}\n`]), stdout: "pipe", stderr: "pipe" });
  const [text, errors, code] = await Promise.all([new Response(uv.stdout).text(), new Response(uv.stderr).text(), uv.exited]);
  if (code !== 0) {
    console.log(`uv could not lock ${environment.engine} ${version}: ${errors.replace(/\s+/g, " ").trim()}`);
    throw new Error("its Python packages can't be installed together yet");
  }
  const sha = wheel.split("#sha256=")[1];
  if (sha && !text.includes(`--hash=sha256:${sha}`)) throw new Error("its lock does not pin the published wheel");
  return sha ? text.replace(`#sha256=${sha}`, "") : text;
}

async function main() {
  const out = process.argv.includes("--out") ? process.argv[process.argv.indexOf("--out") + 1] : undefined;
  const releases = (await get(`https://raw.githubusercontent.com/${REPOSITORY}/index/index.json`)) as Release[];
  let files = new Map<string, string>();
  for (const pattern of [...CATALOG, ...FOLLOWERS]) for (const path of new Glob(pattern).scanSync(ROOT)) files.set(path, await Bun.file(resolve(ROOT, path)).text());
  const before = files;
  const engines = [...new Set(releases.map((release) => release.tag_name))];
  const catalog = CATALOG.map((path) => files.get(path)).join("\n");
  const configs = (await get(`https://api.github.com/repos/${REPOSITORY}/contents/engines`)) as { name: string }[];
  const changes: Change[] = [];
  const held: Held[] = [];
  const hold = (process.env.ENGINE_HOLD ?? "").split(/[\s,]+/);
  for (const engine of configs.map((config) => config.name.replace(/\.json$/, "")).sort()) {
    const pins = [...catalog.matchAll(new RegExp(`"(${engine.replaceAll(".", "\\.")}-[^"\\s]+)"`, "g"))].map((match) => match[1]!);
    const pinned = pins.find((pin) => engines.some((tag) => shape(tag) === shape(pin)));
    const next = pinned && newest(`${engine}-`, pinned, releases);
    if (!pinned) console.log(`not pinned: ${engine}`);
    if (!pinned || !next) continue;
    if (hold.includes(engine)) {
      held.push({ engine, from: pinned, to: next.tag_name, reason: "held by the maintainer" });
      continue;
    }
    try {
      const old = (await get(`https://api.github.com/repos/${REPOSITORY}/releases/tags/${pinned}`)) as Release;
      const moved = move(files, `${engine}-`, old, next);
      files = moved.files;
      changes.push({ engine, from: pinned, to: next.tag_name, level: level(pinned.slice(engine.length), next.tag_name.slice(engine.length)), url: next.html_url, repository: REPOSITORY, assets: moved.assets });
    } catch (error) {
      held.push({ engine, from: pinned, to: next.tag_name, reason: (error as Error).message });
    }
  }
  const locks = new Map<string, Lock>();
  const attempt = async (engine: string, from: string, to: string, url: string, repository: string, run: () => Promise<{ files: Map<string, string>; assets?: Move[] }>) => {
    if (hold.includes(engine)) return void held.push({ engine, from, to, reason: "held by the maintainer" });
    try {
      const moved = await run();
      files = moved.files;
      changes.push({ engine, from, to, level: level(from, to), url, repository, assets: moved.assets ?? [] });
    } catch (error) {
      held.push({ engine, from, to, reason: (error as Error).message });
    }
  };
  /** One unreachable project must not stop the others from releasing. */
  const source = async (engine: string, run: () => Promise<void>) => {
    try { await run(); }
    catch (error) { console.log(`${engine} could not be checked: ${(error as Error).message}`); }
  };
  for (const { engine, repository, tag } of PROJECTS) await source(engine, async () => {
    const listed = (await get(`https://api.github.com/repos/${repository}/releases?per_page=100`)) as Release[];
    const old = listed.find((release) => release.tag_name.startsWith(tag) && catalog.includes(`"${release.tag_name}"`));
    if (!old) console.log(`not pinned: ${engine}`);
    const next = old && newest(tag, old.tag_name, listed);
    if (old && next) await attempt(engine, old.tag_name, next.tag_name, next.html_url, repository, async () => move(files, tag, old, next));
  });
  await source(IMAGES.engine, async () => {
  const pinnedImage = catalog.match(new RegExp(`"${IMAGES.series[0]}-(\\d+)"`))?.[1];
  const registry = pinnedImage ? await manifests() : null;
  const image = pinnedImage && registry && newestImage(pinnedImage, registry.tags, IMAGES.series);
  if (image) await attempt(IMAGES.engine, `${IMAGES.series[0]}-${pinnedImage}`, `${IMAGES.series[0]}-${image}`, IMAGES.url, IMAGES.repository, async () => {
    const moved = new Map(files);
    for (const name of IMAGES.series) {
      const [from, to] = [`${name}-${pinnedImage}`, `${name}-${image}`];
      moved.set(CATALOG[0]!, moveImage(moved.get(CATALOG[0]!)!, from, to, await registry.read(from), await registry.read(to)));
      for (const [path, text] of moved) if (!CATALOG.includes(path)) moved.set(path, text.replaceAll(`"${from}"`, `"${to}"`));
    }
    return { files: moved };
  });
  });
  const environments = (await Bun.file(resolve(ROOT, LOCKS, "environments.json")).json()) as Environment[];
  for (const engine of new Set(environments.map((environment) => environment.engine))) await source(engine, async () => {
    const builds = environments.filter((environment) => environment.engine === engine);
    const from = catalog.match(new RegExp(`locks/${builds[0]!.name.replace("{version}", "(\\d[\\w.]*)")}\\.txt`))?.[1];
    if (!from) throw new Error(`the catalog pins no ${engine} lock`);
    const { version, url, release } = await published(builds[0]!);
    if (shape(version) !== shape(from) || compare(version, from) <= 0) return;
    if (process.env.ENGINE_PYTHON !== "true") return void held.push({ engine, from, to: version, reason: "waiting for a test on a GPU" });
    await attempt(engine, from, version, url, "", async () => {
      const file = (name: string, of: string) => `${name.replace("{version}", of)}.txt`;
      const made = await Promise.all(builds.map(async (build) => ({ from: file(build.name, from), to: file(build.name, version), text: await lock(build, version, release) })));
      let text = files.get(CATALOG[0]!)!;
      for (const item of made) text = moveLock(text, from, version, item);
      for (const item of made) locks.set(item.from, item);
      return { files: new Map(files).set(CATALOG[0]!, text) };
    });
  });
  const tags = (await Bun.$`git tag --list ${"v*"}`.cwd(ROOT).text()).split("\n");
  const commits = (await Bun.$`git log --format=%s ${`v${latestVersion(tags).join(".")}..HEAD`}`.cwd(ROOT).text()).split("\n");
  const plan = { version: changes.length ? nextVersion(tags, changes.map((change) => change.level)) : null, changes, held, notes: notes(changes, held, commits) };
  if (process.argv.includes("--write")) {
    for (const [path, text] of files) if (before.get(path) !== text) await Bun.write(resolve(ROOT, path), text);
    for (const item of locks.values()) {
      await Bun.write(resolve(ROOT, LOCKS, item.to), item.text);
      await Bun.file(resolve(ROOT, LOCKS, item.from)).delete();
    }
  }
  if (out) await Bun.write(out, JSON.stringify(plan, null, 2));
  for (const change of changes) console.log(`${change.engine}: ${change.from} -> ${change.to} (${change.level}, ${change.assets.length} builds)`);
  for (const item of held) console.log(`held ${item.engine}: ${item.from} -> ${item.to}: ${item.reason}`);
  console.log(plan.version ? `next version ${plan.version}` : "every pin is current");
}

if (import.meta.main) await main();
