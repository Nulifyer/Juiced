# Follow-ups left by closed work

Status: active
Owner: nulifyer
Repository: juiced/rewrite
Base: main at ae5cc5ee (v0.11.54)
Project: [plan](../PLAN.md)
Request source: collected on 2026-12-28 from the ledgers now in `.agents/archive/` when the records moved to this layout

## Goal
Keep the small open items from finished tasks in one place until each is done, given its own ledger, or dropped by the user.

## Acceptance checks
- [ ] Every item below is done, moved to a ledger, or dropped.

## Scope
In: the listed items.
Out: engine work, which [engine-refresh](engine-refresh.md) holds.

## Current state
Phase: backlog; nothing in progress. Every item was checked against the code on 2026-12-30.
Dependencies: none
Integration: not applicable
Next action: the user confirms dropping the Whisper item; the other two wait for a wanted model and for the deferred release checks.

## Decisions
| Decision | Reason | Evidence |
| --- | --- | --- |

## Findings
| Finding | Evidence | Status |
| --- | --- | --- |
| ISTA GSQ-RCO Qwen3.8-27B and Qwen4-35B-A3B were never launched on real hardware | archive/model-variants-discover.md | open |
| Discover: text encoders, split F32 Wan GGUFs and repeated `owner/name` rows | fcbed232 | fixed; the empty last page on audio generation and the task order that depends on `limit` are accepted as they are |
| Library: drafters attach after install; a split update notices a change in any part | fcbed232 | fixed |
| llama.cpp settings check: only the settings file itself makes a running model stale | fcbed232 | fixed |
| Split models copy from the server part by part (59a54eee); Storage deletes FastFlowLM weights (fcbed232) | those commits | fixed. API keys stay out of settings backups on purpose: a backup is a file people copy around |
| Barista how-to answers may name only screens a tool returned | `service/src/barista.rs` | done |
| Whisper requests cancelled mid-computation: whisper-server has no cancellation, so the slot stays busy until it finishes | archive/whisper-settlement-design.md | not implemented; proposed drop, since Nano on llama.cpp is the speech model |
| Release checks deferred on 2026-11-15: council review, full browser inspection, flame-graph profiling, artifact-controller ownership | archive/rewrite-release.md | deferred by the user |
| A cold start rehashes every artifact unless `JUICED_REMEMBER_CHECKSUMS=1`, which mage sets; it restarts in about 20 s | mage, 2026-12-30 | closed |
| An idle ROCm model read as 100% GPU use, because the driver reports idle queues as busy; Juiced now reads the compute units | ffa22cdf | fixed |
| Lemonade changes since the fork: nine candidates | [survey](open-follow-ups/lemonade-survey.md) | waiting for the user's choice |
| A restart downloaded a deleted model again, because its finished download stayed in the journal | mage, 2026-12-30, after v0.17.0 | fixed on `main` |

## Changes
| Path or artifact | Change | Verification |
| --- | --- | --- |

## Risks and unknowns
- Some items may already be fixed; the first step for each is a code check.
