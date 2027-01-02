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
Next action: none; the open items wait for a wanted model and for the deferred release checks.

## Decisions
| Decision | Reason | Evidence |
| --- | --- | --- |
| No Whisper settlement work; Whisper stays On demand and Nano stays Hot on mage | Nano is the speech model, so a busy Whisper slot is rare | user, 2026-12-30 |
| Build all nine survey items; item 9 is [video generation](../archive/video-generation.md) | The user chose them all | user, 2026-12-30 |

## Findings
| Finding | Evidence | Status |
| --- | --- | --- |
| ISTA GSQ-RCO Qwen3.8-27B and Qwen4-35B-A3B were never launched on real hardware | archive/model-variants-discover.md | open |
| Discover: text encoders, split F32 Wan GGUFs and repeated `owner/name` rows | fcbed232 | fixed; the empty last page on audio generation and the task order that depends on `limit` are accepted as they are |
| Library: drafters attach after install; a split update notices a change in any part | fcbed232 | fixed |
| llama.cpp settings check: only the settings file itself makes a running model stale | fcbed232 | fixed |
| Split models copy from the server part by part (59a54eee); Storage deletes FastFlowLM weights (fcbed232) | those commits | fixed. API keys stay out of settings backups on purpose: a backup is a file people copy around |
| Barista how-to answers may name only screens a tool returned | `service/src/barista.rs` | done |
| Whisper requests cancelled mid-computation: whisper-server has no cancellation, so the slot stays busy until it finishes | archive/whisper-settlement-design.md | dropped by the user |
| Release checks deferred on 2026-11-15: council review, full browser inspection, flame-graph profiling, artifact-controller ownership | archive/rewrite-release.md | deferred by the user |
| A cold start rehashes every artifact unless `JUICED_REMEMBER_CHECKSUMS=1`, which mage sets; it restarts in about 20 s | mage, 2026-12-30 | closed |
| An idle ROCm model read as 100% GPU use, because the driver reports idle queues as busy; Juiced now reads the compute units | ffa22cdf | fixed |
| Lemonade changes since the fork: nine candidates | [survey](open-follow-ups/lemonade-survey.md) | items 1 to 5 released in v0.18.0 (db64b075, 82a4319b); 6 to 9 in v0.19.0 (b730f33e, 9a784c7e, 7510644d, archive/video-generation.md) |
| The fit answer for a model that is already loaded describes a split as if it had to start beside itself ("6 of 42 layers on the GPU" for Qwen4, which runs with about 55 GB on the GPU) | `/v1/models/{id}/fit` on mage, v0.19.0 | fixed in v0.21.1: a loaded model reports the placement it runs with |
| Stopping a Whisper transcription leaves the model in `speech_transfer_uncertain`, which the Dashboard calls "Failed to start"; the dashboard e2e spec fails when it runs right after the transcription spec | local e2e run, 2026-12-30 | fixed in v0.21.1: the console says Stopped, and the spec transcribes again after stopping |
| A restart downloaded a deleted model again, because its finished download stayed in the journal | mage, 2026-12-30, after v0.17.0 | fixed in v0.18.0 |
| README and `docs/` laid out like [guget's](https://github.com/Nulifyer/guget), together with Bottled's: demo GIF, badges, feature table, install, try it, guide links. `docs/` is already indexed, so the work is the README, its demo and a check of each guide against the current console | user, 2027-01-01 | open; last, after the planned console changes |

## Changes
| Path or artifact | Change | Verification |
| --- | --- | --- |

## Risks and unknowns
- Some items may already be fixed; the first step for each is a code check.
