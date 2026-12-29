# Model setup by type

Status: blocked
Owner: nulifyer
Repository: juiced
Base: main
Project: [plan](../PLAN.md)
Request source: user, 2026-12-29: "think through each type of AI (stt,TTS,chat,etc) and the setup process of each both generic and then what each type needs as common often adjusted settings and finally advanced settings and recipes for specific models / engines"

## Goal
Every type of model has one short setup path, a few common settings, its advanced settings behind them, and recipes for specific models and engines.

## Acceptance checks
- [ ] The user has settled decisions D1 to D8 in the [design](model-setup/design.md).
- [ ] An embedding model and a reranker added from Discover answer their own endpoints on a real host.
- [ ] Wyoming keeps its speech model when another one is enabled.

## Scope
In: the phases the user accepts from the [design](model-setup/design.md).
Out: choosing or recommending models; converting or quantizing weights.

## Current state
Phase: design finished, waiting for the user
Plan: phase A fixes gaps G1 to G3; later phases follow the user's decisions
Dependencies: decisions D1 to D8 for phases B to E; none for phase A
Integration: not applicable
Next action: add one embedding GGUF from Discover on a test instance and call `/v1/embeddings` to confirm or reject G1.

## Decisions
| Decision | Reason | Evidence |
| --- | --- | --- |

## Findings
| Finding | Evidence | Status |
| --- | --- | --- |
| Embedding GGUFs from Discover register as chat models | `service/src/engines/models.rs` | Confirmed in code: `registration` has no embeddings branch; not run live |

## Changes
| Path or artifact | Change | Verification |
| --- | --- | --- |
| `work/model-setup/design.md` | Design by a Fable delegate | Read in full by the owner; its unsure items are listed at its end |

## Risks and unknowns
- The design's own list of unconfirmed items is under "What I am unsure of".
