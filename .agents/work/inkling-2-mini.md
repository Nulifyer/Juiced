# Inkling 2 Mini against Qwen4 on mage

Status: active
Owner: nulifyer
Repository: juiced/rewrite
Base: main at v0.11.55
Project: [plan phase 3](../PLAN.md)
Request source: user, 2026-12-28: "can we explore inkling mini 2 quants now against qwen4? we already ran a lot of qwen4, we only need to run it on mage not kdesk."

## Goal
Find the best published Inkling 2 Mini quant for mage and decide by measurement whether it should replace Qwen4-35B-A3B UD-Q5_K_XL there.

## Acceptance checks
- [x] Quants from the main publishers compared by KLD against one reference and by size.
- [x] Best llama.cpp settings found on mage: drafter depth, prompt batch, KV type.
- [x] Time from prompt to a correct finished task compared with Qwen4 on the same eight agent tasks.
- [x] Tool calls checked on the 32-case suite.
- [x] mage restored: Qwen4 hot, test files removed.

## Scope
In: published GGUF quants of the original model, run in plain llama.cpp on mage.
Out: kdesk; uncensored or fine-tuned variants; making our own quants; new Qwen4 runs beyond a baseline check.

## Current state
Phase: measured; waiting for the user to accept the recommendation.
Plan: close this ledger once accepted.
Dependencies: none
Integration: no Juiced change. The existing recipe stays: the gain came from the Vulkan engine, which recipes cannot select, and no other setting clearly beat it.
Next action: user decides whether mage keeps Qwen4 (recommended) or tries Inkling at low effort.

## Decisions
| Decision | Reason | Evidence |
| --- | --- | --- |
| Test 3-bit to 8-bit builds, mostly 4-bit and up | mage has the memory, and smaller builds only save space | 72 GiB GPU limit |
| Rerun Qwen4 instead of reusing its timings | The suite gained three harder tasks and now sends reasoning back between turns | user, 2026-12-28: judge by time to completion and output quality |
| Recommend keeping Qwen4 Q5 on mage | Level with Inkling on time at low effort, faster on routine tasks, already set up; Inkling's extra solved tasks are within noise | Findings below |

## Findings
| Finding | Evidence | Status |
| --- | --- | --- |
| Mixture of experts, 26B total, about 3.4B active; layers 6 to 17 run three times, so about 5.4B is computed per token | model card | publisher's claim |
| DSpark is the only drafter llama.cpp supports for it; Unsloth recommends depth 3 for its current file | unsloth and AtomicChat pages, 2026-12-28 | publisher's claim |
| The model card warns of loops in long reasoning, weaker tool use and misreported outcomes | model card | no loop ended a task, but high effort spent 29 and 41 min on one task |
| KLD against ref Q8_0, wiki / code, 10 x 2048 tokens: unsloth UD-Q4_K_XL (17.6 GB) 0.0029 / 0.0046; bartowski Q6_K (24.7) 0.0031 / 0.0040; unsloth UD-Q8_K_XL (22.9) 0.0033 / 0.0043; unsloth UD-IQ4_XS (15.7) 0.0036 / 0.0047; AtomicChat AD-Q5_K (19.1) 0.0047 / 0.0055; APEX I-Quality (20.1) 0.0059 / 0.0062; bartowski Q4_K_M (18.7) 0.0067 / 0.0059; AtomicChat AD-Q4_K (16.5) 0.0074 / 0.0066; ISTA IQ3_S (11.4) 0.0339 / 0.0180. Pick: UD-Q4_K_XL | llama.cpp b13741 ROCm on mage | confirmed |
| Vulkan beats ROCm for Inkling at depth, UD-Q4_K_XL, ubatch 512, no drafter: read 232 against 182 tok/s and write 12.5 against 9.9 at 32K; about equal at 4K | [depth.py](inkling-2-mini/depth.py), b13741 | confirmed |
| Best Inkling setup used: Vulkan, ubatch 2048, DSpark depth 2: read 309 / 289 / 260 and write 17.8 / 17.2 / 15.9 tok/s at 4K / 16K / 32K. Depth 3 at ubatch 1024 is about level. DSpark helps code and edits and slows prose | same | confirmed |
| Qwen4 Q5 reads equally at 16K and 32K on both backends and writes faster on ROCm (26.6 against 23.4 tok/s at 32K) | same | confirmed |
| Prompt to done, eight tasks behind a 12K-token prompt, low effort, three rounds: Qwen4 932, 1310, 1809 s, 22 of 24; Inkling 1640, 1400, 1206 s, 23 of 24 | [compare.sh](inkling-2-mini/compare.sh); round 1 at 64K context, later rounds at 128K | confirmed; pass counts are noisy |
| Same, high effort, two rounds: Qwen4 1279 and 1202 s, 12 of 16; Inkling 3752 and 4648 s, 15 of 16. One Qwen4 failure ran out of the 64K context | same | confirmed; pass counts are noisy |
| Inkling medium effort, same tasks, two rounds: 2143 and 2652 s, 16 of 16; Qwen4's template has no medium | [compare.sh](inkling-2-mini/compare.sh) with efforts `medium`, 2026-12-29; first rounds back to back on mage | confirmed; more accurate than either model at low effort within noise, and slower |
| Tool suite at low effort: both 30 of 32 | same, one run | confirmed |
| GPU memory at 128K context is about equal: 29.7 GiB for Inkling with its drafter, 30.5 for Qwen4. Vulkan fills the 16 GiB VRAM carve-out first, so GTT alone understates it | mem_info_vram_used plus mem_info_gtt_used, less the idle value | confirmed |
| llama.cpp #35361 (merged 2026-12-28) reads Inkling prompts 24 to 27% faster on CUDA; no container image had it yet and AMD is untested | pull request | publisher's claim |

## Changes
| Path or artifact | Change | Verification |
| --- | --- | --- |
| [eval.py](inkling-2-mini/eval.py), [hard_tasks.py](inkling-2-mini/hard_tasks.py) | agent and tool tasks; three harder tasks with hidden checks; reasoning kept between turns | reference solutions pass, starting files fail |
| [speed.py](inkling-2-mini/speed.py), [depth.py](inkling-2-mini/depth.py), [backends.sh](inkling-2-mini/backends.sh), [compare.sh](inkling-2-mini/compare.sh), [summary.py](inkling-2-mini/summary.py) | speed, depth and prompt-to-done runs; the shell scripts need the server launcher that lived on mage and is deleted | used for the runs above |

## Risks and unknowns
- Eight tasks and a few rounds cannot show a small quality gap. Over all 40 task runs each, Qwen4 solved 34 and Inkling 38.
- Retest if a llama.cpp image with #35361 speeds up AMD.
