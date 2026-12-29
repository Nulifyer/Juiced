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
- [ ] Quants from the main publishers compared by KLD against one reference and by size.
- [ ] Best llama.cpp settings found on mage: drafter depth, prompt batch, KV type.
- [ ] Time from prompt to a correct finished task compared with Qwen4 on the same five agent tasks.
- [ ] Tool calls checked on the 32-case suite.
- [ ] mage restored: Qwen4 hot, test files removed.

## Scope
In: published GGUF quants of the original model, run in plain llama.cpp on mage.
Out: kdesk; uncensored or fine-tuned variants; making our own quants; new Qwen4 runs beyond a baseline check.

## Current state
Phase: downloading quants and measuring KLD.
Plan: KLD; settings sweep on the finalists; agent and tool runs; recommendation.
Dependencies: none
Integration: Juiced already has a recipe for this model in `service/src/model_recipes.json`; update it if the sweep beats it.
Next action: finish the KLD table.

## Decisions
| Decision | Reason | Evidence |
| --- | --- | --- |
| Test 3-bit to 8-bit builds, mostly 4-bit and up | mage has the memory, and smaller builds only save space | 72 GiB GPU limit |
| Reuse the 2026-12-28 Qwen4 timings after a speed check | Same tasks, same image build | [Glimmer ledger](muse-glimmer.md) |

## Findings
| Finding | Evidence | Status |
| --- | --- | --- |
| Mixture of experts, 26B total, about 3.4B active; layers 6 to 17 run three times, so about 5.4B is computed per token | model card | publisher's claim |
| DSpark is the only drafter llama.cpp supports for it; Unsloth recommends depth 3 for its current file | unsloth and AtomicChat pages, 2026-12-28 | publisher's claim |
| The model card warns of loops in long reasoning, weaker tool use and misreported outcomes | model card | to check in the agent runs |

## Changes
| Path or artifact | Change | Verification |
| --- | --- | --- |
| [eval.py](inkling-2-mini/eval.py), [speed.py](inkling-2-mini/speed.py) | agent and tool tasks with read and write timing; tok/s check | used for the runs above |

## Risks and unknowns
- The agent suite has five short tasks, so pass counts are noisy.
