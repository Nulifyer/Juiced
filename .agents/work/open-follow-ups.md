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
Phase: backlog; nothing in progress. Items were open when their ledger was last written and were not rechecked against the code on 2026-12-28.
Dependencies: none
Integration: not applicable
Next action: recheck an item against the code before starting it.

## Decisions
| Decision | Reason | Evidence |
| --- | --- | --- |

## Findings
| Finding | Evidence | Status |
| --- | --- | --- |
| ISTA GSQ-RCO Qwen3.8-27B and Qwen4-35B-A3B were never launched on real hardware | archive/model-variants-discover.md | open |
| Discover: untyped text encoders listed as sd.cpp builds; split F32 Wan GGUFs shown as chat; a typed `owner/name` row can repeat on the next page; empty last page on audio generation; task order depends on `limit` | archive/model-variants-discover.md | open |
| Library: no drafter attach after install; split update misses a change in part 2 only; `discard_started` snapshot race | archive/model-variants-discover.md | open |
| llama.cpp config folder check marks models stale when anything in `/etc` or `~/.config` changes | archive/drop-in-replacement.md | open |
| No copy-mode import of split models; FastFlowLM weights in `/data/flm` cannot be deleted from Storage; `api-keys.json` is not in settings backups | archive/drop-in-replacement.md | open |
| Barista can invent console paths in how-to answers | archive/drop-in-replacement.md | open |
| Whisper requests cancelled mid-computation: the proposed settlement change is not confirmed as implemented | archive/whisper-settlement-design.md | open |
| Release checks deferred on 2026-11-15: council review, full browser inspection, flame-graph profiling, artifact-controller ownership | archive/rewrite-release.md | deferred by the user |
| A cold start rehashes every artifact before it answers: about 2 minutes for 212 GB on mage, and Docker marks the container unhealthy meanwhile. `JUICED_REMEMBER_CHECKSUMS=1` is the existing opt-out | mage, 2026-12-28 | open |
| An idle loaded llama.cpp model reads as 100% GPU use on mage | mage, 2026-12-28 | open; cause not checked |
| The service compiles on Windows and macOS but not every service test passes there: 26 of 920 fail on Windows (locked files, free disk space, path separators) and 18 of 1,090 on macOS (mostly cache snapshot inspection). rust-tests have not run on either | `juiced-rewrite.yml` run 52608544688, 2026-12-29 | open; the user decides whether to support them or make the project Linux only |

## Changes
| Path or artifact | Change | Verification |
| --- | --- | --- |

## Risks and unknowns
- Some items may already be fixed; the first step for each is a code check.
