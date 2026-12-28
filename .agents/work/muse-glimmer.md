# Muse Glimmer 1.5: which quant to run, and where

Status: active
Owner: nulifyer
Repository: juiced/rewrite
Base: main at ae5cc5ee (v0.11.54)
Project: [plan phase 3](../PLAN.md)
Request source: user, 2026-12-28: "lets explore using the new muse glimmer, we might need to spend time investigating quants since they are not all equal and different people have made different quants"

## Goal
Find the best published quant of Muse Glimmer 1.5 30B for each of the user's hosts, judged by measurement rather than file name or size, and have Juiced run it with the right companions and settings.

## Acceptance checks
- [ ] Quants from the main publishers compared by KLD on the same reference and text, against bytes on the GPU.
- [ ] The QAT build (Meta INT4) compared by task results, since KLD does not measure it fairly.
- [ ] The chosen quant holds up on tool calls and multi-step agent tasks against Qwen4-35B-A3B.
- [ ] Speed, memory and drafter gain measured on kdesk, and on mage when it is idle.
- [ ] Juiced pulls and launches the chosen build with its projector and drafter without manual flags.

## Scope
In: published GGUF quants, llama.cpp settings, the Juiced changes this model needs.
Out: making our own quants; uncensored or fine-tuned variants; the 1.0 model.

## Current state
Phase: quant comparison on kdesk.
Plan: finish KLD; run the agent eval on the finalists; test on mage; then the Juiced changes.
Dependencies: none
Integration: not started.
Next action: finish the KLD table.

## Decisions
| Decision | Reason | Evidence |
| --- | --- | --- |
| Compare by GPU bytes, not file size | llama.cpp keeps the token embedding in RAM, and publishers store it from Q2_K to BF16, so it hides up to 2.7 GB | GGUF headers, 2026-12-28 |

## Findings
| Finding | Evidence | Status |
| --- | --- | --- |

## Changes
| Path or artifact | Change | Verification |
| --- | --- | --- |

## Risks and unknowns
- Publishers' scores use their own test sets and cannot be compared with each other.
