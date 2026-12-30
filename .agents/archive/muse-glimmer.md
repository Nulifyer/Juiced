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
- [x] Quants from the main publishers compared by KLD on the same reference and text, against bytes on the GPU.
- [ ] The QAT build (Meta INT4) compared by task results, since KLD does not measure it fairly.
- [x] The chosen quant holds up on tool calls and multi-step agent tasks against Qwen4-35B-A3B.
- [x] Speed, memory and drafter gain measured on kdesk and mage.
- [x] Time from prompt to finished task compared with Qwen4, not only tok/s (user, 2026-12-28).
- [ ] Juiced pulls and launches the chosen build with its projector and drafter without manual flags.

## Scope
In: published GGUF quants, llama.cpp settings, the Juiced changes this model needs.
Out: making our own quants; uncensored or fine-tuned variants; the 1.0 model.

## Current state
Phase: measured on both hosts; the launch settings are fixed on `main` (781acecf) and not released.
Plan: release the recipe with the next version; settle the Meta INT4 check or drop it. The test models and scratch files are deleted from both machines.
Dependencies: none
Integration: recipe on `main`, not released; mage, the only Juiced host, keeps Qwen4 hot.
Next action: include the recipe in the next release.

## Decisions
| Decision | Reason | Evidence |
| --- | --- | --- |
| Compare by GPU bytes, not file size | llama.cpp keeps the token embedding in RAM, and publishers store it from Q2_K to BF16, so it hides up to 2.7 GB | GGUF headers, 2026-12-28 |
| mage keeps Qwen4; Glimmer is not deployed. kdesk is a development machine and does not run Juiced, so its results are reference only | Prompt-to-done times below | user, 2026-12-28 |

## Findings
| Finding | Evidence | Status |
| --- | --- | --- |
| Drift from Q8_0 on wiki text, mean KLD at GPU GB: unsloth UD-IQ4_XS 0.019 at 15.0; unsloth UD-IQ3_XXS 0.044 at 12.4; Meta INT4 0.054 at 14.9; Atomic IQ3_S 0.076 at 12.0; ISTA IQ3_S 0.081 at 10.8; bartowski IQ3_XS 0.094 at 11.7; Magnitude IQ3_XXS 0.096 at 10.5; Ora 3.1bpw 0.100 at 10.2; Atomic RCO-10650M 0.107 at 10.2; ISTA IQ3_XXS 0.128 at 9.9 | llama-perplexity, 10 chunks of 2048 tokens, kdesk, 2026-12-28 | confirmed; code text gives nearly the same order |
| Size alone does not rank them: unsloth UD-IQ3_XXS has less than half the drift of bartowski IQ3_XS for 0.6 GB more | same run | confirmed |
| kdesk, 32K context: UD-IQ3_XXS writes 53 to 57 tok/s and leaves no room for the drafter; ISTA IQ3_XXS writes 67, or 88 to 160 with DFlash, and ran out of memory once in 5 drafter runs; 4-bit builds do not fit beside the desktop | single runs, llama.cpp b13729 CUDA | confirmed |
| mage through Juiced, tok/s for code, prose, edit: Qwen4 Q5 with MTP 29, 20, 32; Glimmer UD-IQ3_XXS 5.9, 5.6, 5.9; with DFlash 11, 9, 14; UD-Q4_K_XL with DFlash 8.7, 8.0, 12.9. Prefill 465 against 133 to 150 | single runs, llama.cpp b13729 ROCm | confirmed |
| Glimmer is dense, so mage reads all its weights for each token; Qwen4 is a mixture of experts and does not | model metadata and the speeds above | confirmed |
| Best llama.cpp settings on mage: official ROCm image, draft depth 7, ubatch 512 (code 13.8, prose 10.5, edits 25.3, prefill 164 tok/s). Depths 5, 10 and 15, ubatch 1024 and up, and Vulkan were no better overall; IQ3 was no faster than Q4 | sweep, b13741, 2026-12-28 | confirmed, single runs |
| Prompt to done on mage, five agent tasks behind a 12K-token system prompt: Qwen4 Q5 high effort 298 to 394 s, 13 of 15 right; low effort 297 to 404 s, 10 of 15. Glimmer Q4 low effort 561 and 883 s, 13 of 13 (third run cut short); medium 1000 s and xhigh 2542 s, 5 of 5 each | bare llama.cpp b13741 ROCm, 2026-12-28 | confirmed |
| Prompt to done on kdesk, same tasks at 64K context: Glimmer ISTA IQ3_XXS with DFlash 51 to 59 s, 14 of 15; UD-IQ3_XXS without a drafter 103 to 109 s, 13 of 15; UD-IQ3_XXS xhigh 281 s, 5 of 5; Qwen4 IQ4_XS 154 to 174 s, 15 of 15 at ubatch 512, but 187 and 311 s with 5 of 10 at ubatch 2048 | bare llama.cpp b13741 CUDA, 2026-12-28 | confirmed; pass counts are noisy |
| Glimmer's default reasoning effort is xhigh; low cuts tokens from about 15000 to 4700 for the same tasks | model card and the runs above | confirmed |

## Changes
| Path or artifact | Change | Verification |
| --- | --- | --- |
| service/src/model_recipes.json, engines/memory.rs | recipes can match by architecture; `muse-glimmer` gets draft depth 7 and ubatch 512 (781acecf) | service and integration suites; not launched through Juiced |

## Risks and unknowns
- Publishers' scores use their own test sets and cannot be compared with each other.
- Meta INT4 is not in the task comparison, and it does not fit beside the desktop on kdesk.
- The ISTA build with its drafter used 15.3 of 16.3 GB at 64K on kdesk; a second GPU program can make it fail to load.
- On mage the second low-effort run wrote at about half the speed of the first, after 50 minutes of load at 86 °C; heat is suspected, not shown.
