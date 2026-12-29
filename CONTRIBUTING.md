# Contribute to Juiced

Develop Juiced's model service and console in this repository.
Use the [user guides](docs/README.md) for installation and everyday operation.

## Find the implementation

| Area | Owner |
| --- | --- |
| Model service, API, workers, engines and configuration (Rust) | `juiced/rewrite/service/` |
| Process, socket and real-engine tests | `juiced/rewrite/rust-tests/` |
| Console (Bun, TypeScript, React) | `juiced/rewrite/ui/` |
| Release container | `juiced/rewrite/container/` |
| Runtime catalog seed and integration list | `juiced/rewrite/catalog-design/` |
| Rewrite plan, feature coverage and verification record | `juiced/rewrite/*.md`, `juiced/rewrite/*.json` |
| Product plans and contracts | `juiced/*.md` |
| User documentation | `docs/` |

The service builds two executables that keep their compatibility names: the
daemon `lemond` and the CLI `lemonade`. The service embeds `docs/api/` and
`docs/guide/` at compile time, so edits there change the build.

The inherited C++ service, its tests and the earlier console were retired after
v0.11.54. Read them in Git history at `e4427ccf` when a migration question needs
the original behavior.

The [platform plan](juiced/PLATFORM-PLAN.md) describes staged work. Approval does
not establish implementation or device qualification.

## Build and run

Install Rust (the toolchain is pinned in `juiced/rewrite/rust-toolchain.toml`)
and Bun. From `juiced/rewrite/`:

```bash
cargo build -p juiced-service --bins --features test-fixture --locked
cd ui
bun install --frozen-lockfile
bun run build
bun run fixture
```

`bun run fixture` starts the real daemon with synthetic workers, temporary
configuration and fake weights at <http://127.0.0.1:13306>. `bun run dev` serves
the console with hot reload and proxies `/v1/` to `JUICED_DEV_API`
(default `http://127.0.0.1:13306`). Keep development configuration separate from
production state and device owners.

## Verify changes

Choose checks for the behavior you changed. From `juiced/rewrite/`:

```bash
bun scripts/quick-check.ts
bun scripts/quick-check.ts --full
```

The quick lane builds the executables, runs the Rust unit and process tests, the
console unit tests and the plan and catalog checks. `--full` adds formatting,
Clippy, the production console build and the Playwright browser suite. The
[rewrite README](juiced/rewrite/README.md#quick-verification-and-profiling)
describes the real-engine, speech, power and resource lanes and their inputs.
Each run writes a receipt to `local/verification/latest.json`.

Browser tests require Playwright Chromium (`bunx playwright install chromium` in
`ui/`), or set `JUICED_TEST_CHROMIUM` to an installed browser. Fixture tests do
not qualify unseen models or hardware.

`.github/workflows/juiced-rewrite.yml` runs the service checks on Linux, Windows
and macOS. `.github/workflows/juiced-release.yml` runs the release gates, builds
the container and smoke-tests the exact image before publishing it.

## Release engine updates

`Nulifyer/engine-builds` rebuilds every upstream engine release daily. Twice a
day `.github/workflows/juiced-engines.yml` moves the engine catalog to the
newest builds with `scripts/engine-pins.ts`, which also follows ik_llama.cpp's
images, FUTO transcribe, the llama.cpp hybrid build and the Python engines. It
runs the release gates on that commit, and tests the changed engines in the finished image with
`container/engine-test.sh`. When everything passes it pushes the commit to
`main`, tags it, and publishes the image and the release notes. A failed test
publishes nothing. If a step fails after the tag exists, use **Re-run failed
jobs**; a full re-run finds nothing to do and leaves the tag without an image.

- The release is a minor when an engine's own major or minor version changed, and
  a patch otherwise. Build counters such as llama.cpp's `b13800` count as patches.
- It releases whatever is on `main`, so keep `main` releasable. The notes list
  those commits.
- `scripts/release-version.ts VERSION` moves the version that the README, install guides and
  Compose file pin. The workflow runs it; run it yourself before tagging by hand.
- Set the repository variable `ENGINE_RELEASES` to `off` to stop scheduled
  releases, or `ENGINE_HOLD` to a list such as `llama.cpp whisper.cpp` to leave
  engines alone.
- Run the workflow by hand without `publish` to test without releasing.

Installed copies of Juiced get newer engines only from these releases, so an engine
the workflow leaves out stays old for everyone. vLLM's CUDA build, SGLang and
ExLlamaV3 move only when you run the workflow by hand with `python`, because no
automatic test runs them: try the new versions on a GPU first. Move the pins of Strata
and vLLM's ROCm environment by hand. An engine that cannot move, such as a Python
release whose packages do not resolve, keeps its pin and is listed under "Not updated"
in the notes. `catalog/locks/environments.json` holds what each Python engine locks.

## Build the container

From the repository root:

```bash
juiced/rewrite/container/build.sh
```

The script builds locally and never pushes. The image ships no engines or
models; the service downloads engine builds on demand and checks their pinned
digests. See the [container README](juiced/rewrite/container/README.md).

## Maintain documentation

Keep the README focused on what Juiced offers and where to start.
Write task instructions for end users under `docs/`. Keep contracts and future
plans under `juiced/`. Preserve legal credits and exact compatibility
identifiers without carrying upstream branding into Juiced's product description.

```bash
python3 -m venv .venv-docs
.venv-docs/bin/pip install -r docs/assets/docs_requirements.txt
.venv-docs/bin/zensical build --strict
python3 docs/tools/check_docs.py
```

`zensical serve` can serve the documentation locally during authoring.
The site uses `docs/README.md` as its landing page.

## Submit a change

Describe the concrete problem, resulting behavior, and relevant verification.
Keep unrelated changes out of the diff. Report limits of the evidence, especially
for hardware, model quality, and live deployment claims. Include user guide
updates with changes to user-facing behavior.

Retain source licenses and notices. See [credits](docs/credits.md).
