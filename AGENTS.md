# AGENTS.md

This file provides guidance to agent driven code reviews when working with this repository.

## Project overview

Juiced is an independent local model appliance. A Rust service supervises model
engines as subprocesses and serves standard client APIs and a browser console.
All current source lives under `juiced/rewrite/`.

The root README introduces the product. `docs/` owns current end-user how-to
instructions. `CONTRIBUTING.md` owns developer setup and verification.
`juiced/*.md` owns product contracts and future plans. The inherited C++ service,
its tests and the earlier console were retired after v0.11.54; Git history at
`e4427ccf` retains them. Retain legal provenance and exact compatibility
identifiers such as executable names, environment variables and `lemonade_` MCP
tool names.

## Architecture

### Executables

- **lemond** (`juiced/rewrite/service/src/main.rs`) — the service: HTTP API, console hosting, engine supervision, model library and cache. Run with `--config PATH`.
- **lemonade** (`juiced/rewrite/service/src/bin/lemonade.rs`) — CLI client that talks to `lemond` over HTTP.

### Service (`juiced/rewrite/service/src/`)

- `http.rs` registers routes and their authority. `native_api.rs` holds the native management routes; `protocols.rs` holds the OpenAI, Anthropic, Ollama and MCP adapters; `a1111.rs`, `realtime.rs` and `wyoming.rs` hold the other protocols.
- `supervisor/` owns model state, loading policy, residency, launch and worker lifecycle.
- `engines/` owns the engine catalog, release downloads, memory fit (`engines/memory.rs`) and engine settings.
- `library/` owns Hugging Face search, repository resolution and local model files.
- `admission/`, `cache/`, `artifacts/` and `storage/` own request admission, conversation snapshots, downloaded artifacts and storage roots.
- `barista/` owns the optional operator assistant's tools and bundled docs.
- `resources/server_models.json` and `resources/architecture_defaults.json` are the native model registry and per-architecture defaults, embedded at compile time. `docs_api.rs` and `barista/docs.rs` embed `docs/api/` and `docs/guide/`.

### Console (`juiced/rewrite/ui/`)

Bun, TypeScript and React 19 with plain CSS. React, React DOM, react-markdown and
remark-gfm are the only runtime dependencies. The build is static and the service
serves it. Lists that grow with user data use the shared `Picker`.

### Release container (`juiced/rewrite/container/`)

`Containerfile` builds the service and console into a Debian image with no
engines or models. Engines install at runtime from upstream releases or the
`Nulifyer/engine-builds` mirror, checked against pinned digests.

## Build and test

From `juiced/rewrite/`:

```bash
cargo build -p juiced-service --bins --features test-fixture --locked
cargo test -p juiced-service --features test-fixture --locked
cargo test -p juiced-rust-tests --locked
cargo fmt --all --check
cargo clippy --workspace --all-targets --features test-fixture --locked -- -D warnings

cd ui
bun install --frozen-lockfile
bun test test/
bun run build
bun run test:e2e
```

`bun scripts/quick-check.ts` runs the quick lane and `--full` adds formatting,
Clippy, the console build and the browser suite. CI runs the service checks on
Linux, Windows and macOS (`.github/workflows/juiced-rewrite.yml`); the release
workflow (`.github/workflows/juiced-release.yml`) also builds and smoke-tests the
container.

## Code Style

### Comments & Documentation

**Default to writing no comments.** Only add a comment when the WHY is non-obvious: a hidden constraint, a subtle invariant, a workaround for a specific bug, or behavior that would surprise a reader. If removing the comment wouldn't confuse a future reader, don't write it.

**Never write comments that explain WHAT the code does** — well-named identifiers already do that. Don't reference the current task, fix, or callers ("used by X", "added for the Y flow", "handles the case from issue #123") — those belong in the PR description and rot as the codebase evolves.

### Rust
- `cargo fmt` formatting; Clippy with `-D warnings`.
- `snake_case` for functions and variables, `CamelCase` for types.

### TypeScript/React
- React 19, plain CSS, `tsc --noEmit` clean.
- UI/frontend changes are handled by core maintainers only.

## Critical Invariants

These MUST be maintained in all changes:

1. **Many-clients-one-server topology** — One `lemond` serves many browsers, CLIs and API clients, possibly on different machines. Per-client UI state (layout, view selection, the client's own base URL and credentials) lives in the client, never in `lemond`. Shared configuration lives in the service's `config.json`.
2. **API key enforcement** — When API keys are configured (`LEMONADE_API_KEY`, `LEMONADE_ADMIN_API_KEY` or keys created in the console), every API route enforces authentication. Internal and operator routes require operator authority.
3. **Subprocess model** — Engines (llama-server, whisper-server, sd-server and the rest) run as supervised subprocesses, never in-process.
4. **Quad-prefix registration** — Every native endpoint is registered under `/api/v0/`, `/api/v1/`, `/v0/` and `/v1/`. Documented exceptions: Ollama (`/api/*` without a version prefix), Anthropic (`POST /v1/messages` and `/v1/messages/count_tokens`), AUTOMATIC1111 (`/sdapi/v1/*`) and MCP (`POST /mcp`). All remain covered by authentication.
5. **Cross-platform** — The service must build and pass its tests on Linux, Windows and macOS. Platform-specific code uses `cfg` guards.
6. **No hardcoded paths** — Derive paths from configuration and platform conventions.
7. **Thread safety** — The service handles concurrent requests. Shared state must be properly guarded.

## Project records

This project keeps its plan, decisions, status, task ledgers, and upkeep list in `.agents/`. Before substantial work, read `.agents/README.md`, which says which files to read and how to keep them, then the ledger in `.agents/work/` for your task. Before changing an area, search `.agents/` for it. Check `.agents/UPKEEP.md`, when present, before a release and before changing a path it lists.
