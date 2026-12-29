# Status

## Project state
Phase: 3 of the [plan](PLAN.md), with phase 2 engine work still open.
v0.11.55 is the latest release; it adds Cohere Transcribe 2 on llama.cpp and runs on mage. It serves chat, embeddings, rerank, speech, images, audio and 3D through supervised engines, with runtime engine updates from the shared mirror.

## Active tasks
- [Muse Glimmer 1.5](work/muse-glimmer.md), nulifyer, active
- [Inkling 2 Mini](work/inkling-2-mini.md), nulifyer, active
- [Cohere Transcribe 2 Nano](work/cohere-transcribe-nano.md), nulifyer, active
- [Engine refresh](work/engine-refresh.md), nulifyer, active
- [Open follow-ups](work/open-follow-ups.md), nulifyer, active

## Next action
User decides on the Inkling 2 Mini recommendation (keep Qwen4 on mage); the Glimmer recipe goes out with the next release.

## Blockers
- None known.

## Verification
- The release gate last passed for v0.11.55 (b359816e). The Glimmer recipe and the speech label fix are newer than that tag.
