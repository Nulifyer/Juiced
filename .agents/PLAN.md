# Plan

## Goal
Juiced runs any local model well with no research by the user. Search finds the model; Juiced picks the best engine, build and settings for the hardware, installs or updates the engine inline, and serves standard APIs with one cohesive console. Source: user, 2026-12-06, 2026-12-07 and 2026-12-10. [The platform plan](../juiced/PLATFORM-PLAN.md) holds the approved product direction and [the rewrite plan](../juiced/rewrite/PLAN.md) the staged R0-R9 detail.

## Success conditions
- [ ] A model that fits the host downloads and runs with the right engine, companions and parameters, each with a visible source.
- [ ] Every catalogued engine installs, updates and is removed from the console without a Juiced release ([engine refresh](work/engine-refresh.md)).
- [ ] The rewrite plan's R1-R9 gates for the selected core scope pass.

## Scope
In: engines, runtimes, models, caches and their settings, the service APIs and the console.
Out: model conversion or quantization, curated model suggestions, user-uploaded engine bundles, and new agent, tool or MCP features (a separate future product). The platform plan lists the other exclusions.

## Product boundaries
- The contracts under [juiced/](../juiced/README.md) are normative. `sync-plan.ts` and `MAIN-SNAPSHOT.json` hash several of them, so they stay where they are.
- Compatibility identifiers (`lemond`, `lemonade`, `LEMONADE_*`, `lemonade_` MCP tools) keep their names.

## Architecture boundaries
The critical invariants in [AGENTS.md](../AGENTS.md) apply.

## Phases
1. Replace the C++ service with the Rust and Bun rewrite: done, C++ retired after v0.11.54 (ae5cc5ee).
2. Every engine current and managed from the console: [engine refresh](work/engine-refresh.md).
3. New models worth serving, measured on the user's hardware: [Muse Glimmer 1.5](work/muse-glimmer.md) and [Cohere Transcribe 2 Nano](work/cohere-transcribe-nano.md).
4. Later platform work follows the R1-R9 order in the rewrite plan.

## Open planning questions
- None.
