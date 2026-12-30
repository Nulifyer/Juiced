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
- [x] A model's page says what it does as set up, shows its type's common settings first and gives a working request (phase B).
- [x] Embedding, rerank, transcription and speech models are checked against a known answer after a start (phase D).
- [x] A speech request without a voice gets the model's voice, a saved name works for any client, and Wyoming offers each model's languages (phase E; checked on mage over HTTP and Wyoming, v0.16.0).
- [x] A recipe says what backs it, stays off a GPU backend it was not measured on, and shows in the request history when it changes a request (phase C).

## Scope
In: the phases the user accepts from the [design](model-setup/design.md).
Out: choosing or recommending models; converting or quantizing weights.

## Current state
Phase: E (default and saved voices, Wyoming languages) in v0.16.0, reviewed by Fable. A released in v0.12.2, B in v0.13.0; C (gaps G6, G7, G8, G13, G17) in v0.14.0; D: checks for embeddings, rerank, transcription and speech, and the settings list in the service, in v0.16.0
Plan: phase E of the design
Dependencies: console work needs a Fable design review before release
Integration: ships with the container release
Next action: a voice turn through Home Assistant on v0.16.0. G18 (cloning) is parked by the user (2026-12-30).

## Decisions
| Decision | Reason | Evidence |
| --- | --- | --- |
| D1 to D8 as recommended in the design | The user accepted every recommendation | user, 2026-12-29 |
| Wyoming keeps its automatic default in `wyoming-defaults.json`, not `config.json` | A new `config.json` field would stop an older Juiced from starting after a rollback | `service/src/supervisor/wyoming.rs` |
| Default thinking and language live in the model's `config.json` entry, only once set | They belong to the model and move with it; the settings guide says to clear them before a rollback | `service/src/supervisor/request_defaults.rs` |
| A recipe's sampler applies only when neither the request nor the saved settings hold a sampler value | Mixing a client's temperature with recipe penalties gives a combination nobody tested | `service/src/model_discovery.rs` |
| Image recipes match an exact repository and are written when the model is added | D7; sd.cpp reads these values from the model's settings | `service/src/supervisor/engines.rs` |
| The transcription check uses the English clip Juiced already ships for Barista's test, not a generated one | It needs no second model; D6 assumed no clip shipped | `service/src/barista/tools/check.rs` |
| Default and saved voices live with thinking and language in the model's `config.json` entry | They follow a rename, a removal and a backup without a second store | `service/src/supervisor/request_defaults.rs` |
| Image and sound checks stay on request | An image takes the GPU from other models for much longer than the other checks | user is told in the settings guide |

## Findings
| Finding | Evidence | Status |
| --- | --- | --- |
| Embedding GGUFs from Discover registered as chat models | `service/src/engines/models.rs` | Fixed |
| bge and jina rerankers declare no pooling; only `attention.causal` false and `cls.*` tensors mark them | headers of 12 published GGUFs, 2026-12-29 | Confirmed |
| Kokoro on mage says Spanish, French, Italian and Portuguese correctly; Japanese and Mandarin come out wrong | one sentence per language transcribed back by Nano, v0.14.0, 2026-12-29 | Confirmed; Hindi not checked |
| The pinned OpenMOSS v0.3.0 takes a reference clip (`reference_wav_b64`) and keeps named ones (`--voice-dir`) | its README and `moss_tts_server.cpp` | Read, not run; removes the technical reason to hold G18 |
| Wyoming spoke with the first enabled speech model, not the one it remembered | `service/src/wyoming.rs` | Fixed |
| Cohere Transcribe 2 Nano ignores a language it doesn't know, so the full language list is safe to offer | `language` `sw`, `jw` and `xx` on mage, v0.12.2 | Confirmed |
| Qwen4 without thinking does about as well on the model card's sampler as on the file's: 87 against 91 of 96 tool tests, 16 against 14 of 21 agent tasks, 4,654 against 4,203 s | side by side on mage, Q5_K_XL, v0.13.0, 2026-12-29; stopped by a time limit in round 3 of 3 | No clear winner; the card's values stay, labelled Model card |
| Pooled models need a prompt batch as long as the input unless they pool the last token | bge-m3, bge-reranker-v2-m3, Qwen3-Embedding and Qwen3-Reranker 0.6B on llama.cpp b13800, CPU | Confirmed |

## Changes
| Path or artifact | Change | Verification |
| --- | --- | --- |
| `work/model-setup/design.md` | Design by a Fable delegate | Read in full by the owner; its unsure items are listed at its end |
| `service/src/profiles.rs`, `engines/`, `library.rs` | Embedding and rerank GGUFs register for their own endpoints | Unit and process tests, live run on four models |
| `service/src/wyoming.rs`, `supervisor/wyoming.rs` | Remembered default speech and voice models | Unit and process tests |
| `service/src/supervisor/request_defaults.rs`, `ui/src/{modelPage.ts,RequestDefaults.tsx,ModelConnect.tsx,ContextInspector.tsx}` | Phase B: request defaults, ready line, common and advanced tiers, Connect, rerank and classify tests | Process tests in `protocol_parity.rs` and `speech_pipeline.rs`; `e2e/model-settings.spec.ts`, `test-panels.spec.ts` |
| `service/src/model_recipes.json`, `engines/recipes.rs`, `supervisor/{fit,discovery}.rs`, `model_discovery.rs`, `ui/src/modelDefaults.ts` | Phase C: recipes with evidence, per-backend speed settings, request values and speech facts | Unit tests; `protocol_parity.rs`; `media_pipeline.rs`; `e2e/model-settings.spec.ts` |
| `service/src/barista/tools/{check,verify}.rs`, `barista.rs`, `supervisor.rs` | Phase D: checks with a known answer per type, run after a start | Unit tests; `api_end_to_end.rs`; the clip and one Kokoro reply tried on mage by hand |
| `service/src/launch_fields.{rs,json}`, `supervisor/options.rs`, `ui/src/{modelSettings.ts,ContextInspector.tsx}` | Phase D: llama.cpp, image and asr4all settings described by the service with tier and effect; the console has no list of its own | Unit test tries every limit and choice against the service's own validation; `e2e/model-settings.spec.ts` |
| `service/src/{voice,wyoming}.rs`, `supervisor/{request_defaults,voices}.rs`, `ui/src/{SavedVoices.tsx,voices.ts}` | Phase E: a voice per model, named voices, Wyoming languages and OpenMOSS over Wyoming | Unit tests; `media_pipeline.rs`, `generation_surface.rs`; `e2e/model-settings.spec.ts` |

## Risks and unknowns
- Home Assistant's behavior with several advertised languages is not tried yet; check its pipeline on mage after the release.
- The design's own list of unconfirmed items is under "What I am unsure of".
- Models added as chat before v0.12.2 stay chat until removed and added again.
- An untagged reranker converted without its ranking head still lists as chat; nothing in the file says otherwise.
- The ready line leaves out where a chat model runs and whether an image model edits; the second needs the model's repository when the page loads.
