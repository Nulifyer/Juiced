# Video generation

Status: active
Owner: Juiced maintainer
Repository: juiced
Base: main
Project: ../PLAN.md
Request source: user, 2026-12-30: "1) yes all" to the remaining Lemonade survey ideas, item 9

## Goal
Let clients and the console make short video clips with models Juiced's own engines run.

## Acceptance checks
- [x] `POST /v1/videos` starts a job in OpenAI's shape on sd.cpp and TheNoise, and the clip downloads
- [x] A Wan 2.2 TI2V-5B model downloads from Discover in one step and is registered as a video model
- [x] A real clip renders on mage and plays
- [ ] Test services has a video form, reviewed by Fable
- [ ] Released and deployed

## Scope
In: Wan models with one transformer (Wan 2.2 TI2V-5B on TheNoise and sd.cpp; Wan 2.1 T2V on sd.cpp).
Out: Wan 2.2 A14B (two transformers), LTX, HunyuanVideo, MiniMax-H3, and Wan variants that need an audio, control or CLIP vision encoder.

## Current state
Phase: verification
Plan: console review, release, check on mage.
Dependencies: none
Integration: main
Next action: apply the console review, then release.

## Decisions
| Decision | Reason | Evidence |
| --- | --- | --- |
| Jobs and clips live in memory for an hour, 512 MiB at most | No new state file, no cleanup on disk | service/src/video.rs |
| A job belongs to the key that made it; operators see all | Clips can be private | service/src/video.rs |
| One clip per model at a time, waiting outside admission | A clip outlasts the admission queue's limit | service/src/video.rs |

## Findings
| Finding | Evidence | Status |
| --- | --- | --- |
| TheNoise's Discover list was empty because it scanned every safetensors repository; the hub tag `diffusion-single-file` finds them | Live search on mage, 2026-12-30 | fixed |
| Wan 2.2 TI2V-5B on mage: 704x480, 33 frames, 12 steps gives a good clip in 139 s with 30.9 GB of GPU memory at the peak; 480x320 gives noise | Live test on mage, 2026-12-30 | documented |
| TheNoise's job report omits the frame count | Live test on mage, 2026-12-30 | fixed: Juiced reports the requested count |

## Changes
| Path or artifact | Change | Verification |
| --- | --- | --- |
| service/src/video.rs, rust-tests/tests/generation_surface.rs | Job API and both engine adapters | unit and fixture tests |
| service/src/library*, engines/models.rs | Video task, detection, pairing | unit tests, live search |
| ui/src/GenerationTests.tsx, e2e/media.spec.ts | Video form | e2e on three widths |

## Risks and unknowns
- A GGUF Wan model needs its VAE and text encoder published as an artifact set by API, as GGUF image models do.
