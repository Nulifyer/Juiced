# Cohere Transcribe 2 Nano as the speech-to-text model

Status: active
Owner: nulifyer
Repository: juiced/rewrite
Base: main at ae5cc5ee (v0.11.54)
Project: [plan phase 3](../PLAN.md)
Request source: user, 2026-12-28: "second lets look into transcribe 2 nano as the stt model"

## Goal
Decide whether Cohere Transcribe 2 Nano should replace Juiced's current speech-to-text model on the user's hosts, and through which engine, then make Juiced run it.

## Acceptance checks
- [x] Transcription accuracy and speed measured against whisper-large-v3-turbo on the same audio.
- [x] Short voice-command audio (the Home Assistant case) checked, not only read speech.
- [ ] Engine route chosen by the user from the measured options.
- [ ] Juiced installs the engine, pulls the model and serves it on `/v1/audio/transcriptions` and Wyoming.

## Scope
In: model and engine choice, the engine adapter, its settings, console and docs.
Out: training or converting weights; streaming speech; the 2B sibling unless Nano falls short.

## Current state
Phase: evaluated on kdesk; waiting for the engine-route choice.
Dependencies: none
Integration: none yet; Juiced has no route for this model.
Next action: the user picks the engine route; then add a llama.cpp audio adapter (recommended) and test on mage.

## Decisions
| Decision | Reason | Evidence |
| --- | --- | --- |

## Findings
| Finding | Evidence | Status |
| --- | --- | --- |
| "Transcribe 2 nano" is `CohereLabs/cohere-transcribe-2.0-nano`: 450M, 14 languages, word timestamps, verbatim and clean modes, Apache 2.0, not streaming | model card, 2026-12-28 | confirmed |
| Two GGUF routes exist: Handy's transcribe.cpp (one file, 528 MB Q8_0) and llama.cpp since #34034 (model plus mmproj, 473 MB Q8_0, no word timestamps) | both repositories' cards | confirmed |
| transcribe.cpp ships libraries and Python wheels for CPU, Vulkan and CUDA; ROCm needs a source build | v0.6.0 release assets | confirmed; no HTTP server is shipped, so Juiced would have to write one |
| Juiced's transcription route does not use llama.cpp audio models, and `handy-transcribe-cpp` is only an inventory entry | service/src/config.rs, catalog-design/inventory.json | open |
| Voice commands (300 SLURP clips): Nano 12.8% WER on either engine, whisper-large-v3-turbo 15.3%; paired 95% CI of the gap is 0.8 to 4.4 points | kdesk, 2026-12-28, Q8_0 | confirmed |
| Read speech (150 LibriSpeech test-clean clips): Nano 1.41%, turbo 1.72%; the gap is within noise | same run | confirmed |
| Median time per command on the RTX 5080: Nano 25 ms (llama.cpp CUDA), 30 ms (transcribe.cpp Vulkan); turbo 47 ms (whisper.cpp CUDA) | same run | confirmed |
| Nano on the Ryzen 3700X CPU alone: about 0.15 s per command, 0.3 s per read sentence, on either engine | same run, 25 clips each | confirmed |

## Changes
| Path or artifact | Change | Verification |
| --- | --- | --- |

## Risks and unknowns
- Only English was tested. Nano and turbo are not measured on mage.
- Nano sometimes turns a clear command into nonsense where turbo is right (42 of 300 clips worse, 66 better).
- llama.cpp speech drops word timestamps; #35955 is open to add them.
- FUTO's engine is also named transcribe.cpp; the two are unrelated projects.
