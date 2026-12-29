# Model setup by type

Status: active
Owner: nulifyer
Repository: juiced
Base: main
Project: [plan](../PLAN.md)
Request source: user, 2026-12-29: "think through each type of AI (stt,TTS,chat,etc) and the setup process of each both generic and then what each type needs as common often adjusted settings and finally advanced settings and recipes for specific models / engines"

## Goal
Every type of model has one short setup path, a few common settings, its advanced settings behind them, and recipes for specific models and engines.

## Acceptance checks
- [x] The user has settled decisions D1 to D8 in the [design](model-setup/design.md).
- [x] An embedding model and a reranker added from Discover answer their own endpoints on a real host.
- [x] Wyoming keeps its speech model when another one is enabled.

## Scope
In: the phases the user accepts from the [design](model-setup/design.md).
Out: choosing or recommending models; converting or quantizing weights.

## Current state
Phase: A (gaps G1 to G3) done for v0.12.2; B not started
Plan: phases B to E of the design, in order
Dependencies: console work in phase B needs a Fable design review before release
Integration: ships with the container release
Next action: phase B: the ready line, the common tier of five chat settings and the per-model thinking level.

## Decisions
| Decision | Reason | Evidence |
| --- | --- | --- |
| D1 to D8 as recommended in the design | The user accepted every recommendation | user, 2026-12-29 |
| Wyoming keeps its automatic default in `wyoming-defaults.json`, not `config.json` | A new `config.json` field would stop an older Juiced from starting after a rollback | `service/src/supervisor/wyoming.rs` |

## Findings
| Finding | Evidence | Status |
| --- | --- | --- |
| Embedding GGUFs from Discover registered as chat models | `service/src/engines/models.rs` | Fixed |
| bge and jina rerankers declare no pooling; only `attention.causal` false and `cls.*` tensors mark them | headers of 12 published GGUFs, 2026-12-29 | Confirmed |
| Pooled models need a prompt batch as long as the input unless they pool the last token | bge-m3, bge-reranker-v2-m3, Qwen3-Embedding and Qwen3-Reranker 0.6B on llama.cpp b13800, CPU | Confirmed |

## Changes
| Path or artifact | Change | Verification |
| --- | --- | --- |
| `work/model-setup/design.md` | Design by a Fable delegate | Read in full by the owner; its unsure items are listed at its end |
| `service/src/profiles.rs`, `engines/`, `library.rs` | Embedding and rerank GGUFs register for their own endpoints | Unit and process tests, live run on four models |
| `service/src/wyoming.rs`, `supervisor/wyoming.rs` | Remembered default speech and voice models | Unit and process tests |

## Risks and unknowns
- The design's own list of unconfirmed items is under "What I am unsure of".
- Models added as chat before v0.12.2 stay chat until removed and added again.
- An untagged reranker converted without its ranking head still lists as chat; nothing in the file says otherwise.
