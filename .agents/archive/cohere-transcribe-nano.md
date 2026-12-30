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
- [x] Home Assistant uses Nano on mage.
- [x] Short voice-command audio (the Home Assistant case) checked, not only read speech.
- [x] Engine route chosen from the measured options (llama.cpp).
- [x] Juiced installs the engine, pulls the model and serves it on `/v1/audio/transcriptions` and Wyoming.

## Scope
In: model and engine choice, the engine adapter, its settings, console and docs.
Out: training or converting weights; streaming speech; the 2B sibling unless Nano falls short.

## Current state
Phase: shipped in v0.11.55 and running on mage; Home Assistant's speech entity `stt.redux` reaches it through the Wyoming route; whisper-large-v3-turbo stays loaded.
Dependencies: none
Integration: released in v0.11.55 (79c84f8a); mage runs it hot.
Next action: the user tries it by voice; close this ledger if they keep it.

## Decisions
| Decision | Reason | Evidence |
| --- | --- | --- |
| Serve it with llama.cpp, not transcribe.cpp | Same accuracy and speed; Juiced already runs and updates llama.cpp, and transcribe.cpp has no HTTP server | user, 2026-12-28: "do it on mage via Juiced, edit an push changes for Juiced if needed" |
| Switch Home Assistant to Nano | Faster and at least as accurate on English | user, 2026-12-28: "we can also try switching whisper to nano" |

## Findings
| Finding | Evidence | Status |
| --- | --- | --- |
| "Transcribe 2 nano" is `CohereLabs/cohere-transcribe-2.0-nano`: 450M, 14 languages, word timestamps, verbatim and clean modes, Apache 2.0, not streaming | model card, 2026-12-28 | confirmed |
| Two GGUF routes exist: Handy's transcribe.cpp (one file, 528 MB Q8_0) and llama.cpp since #34034 (model plus mmproj, 473 MB Q8_0, no word timestamps) | both repositories' cards | confirmed |
| transcribe.cpp ships libraries and Python wheels for CPU, Vulkan and CUDA; ROCm needs a source build | v0.6.0 release assets | confirmed; no HTTP server is shipped, so Juiced would have to write one |
| Voice commands (300 SLURP clips): Nano 12.8% WER on either engine, whisper-large-v3-turbo 15.3%; paired 95% CI of the gap is 0.8 to 4.4 points | kdesk, 2026-12-28, Q8_0 | confirmed |
| Read speech (150 LibriSpeech test-clean clips): Nano 1.41%, turbo 1.72%; the gap is within noise | same run | confirmed |
| Median time per command on the RTX 5080: Nano 25 ms (llama.cpp CUDA), 30 ms (transcribe.cpp Vulkan); turbo 47 ms (whisper.cpp CUDA) | same run | confirmed |
| Nano on the Ryzen 3700X CPU alone: about 0.15 s per command, 0.3 s per read sentence, on either engine | same run, 25 clips each | confirmed |
| mage through Juiced v0.11.55, 60 commands: Nano 12.1% WER at 75 ms median, turbo 14.0% at 668 ms; the accuracy gap is within noise | bench on the same clips, 2026-12-28 | confirmed |
| mage, 60 read sentences: Nano 0.84% WER at 137 ms, turbo 3.28% at 771 ms; Nano better on 17 clips, worse on none | same run | confirmed |
| Wyoming on mage, one command end to end: Nano 0.28 to 0.33 s, turbo 0.84 s | Wyoming client, 2026-12-28 | confirmed |
| Clips over 35 s return 413 `transcription_too_long` | tried on mage with a 40 s clip | confirmed |
| With `stt_model` unset, Wyoming uses the first enabled speech model by name, so enabling another model can switch Home Assistant silently | service/src/wyoming.rs `resolve_stt`; seen on mage | open |

## Changes
| Path or artifact | Change | Verification |
| --- | --- | --- |
| service/src engines, config, speech, supervisor; docs | llama.cpp runs `cohere_asr_v2` as speech to text (79c84f8a, v0.11.55) | service, integration and browser suites; live on mage |
| service/src/supervisor.rs | transcription models no longer get the vision label (ff06b4ce) | suites pass; no test of its own; not released |

## Risks and unknowns
- Only English was tested.
- Nano sometimes turns a clear command into nonsense where turbo is right (42 of 300 clips worse, 66 better).
- llama.cpp speech drops word timestamps; #35955 is open to add them.
- FUTO's engine is also named transcribe.cpp; the two are unrelated projects.
