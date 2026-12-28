# Status

## Project state
Phase: 3 of the [plan](PLAN.md), with phase 2 engine work still open.
v0.11.54 is the latest release and the first on `main` without the C++ service. It serves chat, embeddings, rerank, speech, images, audio and 3D through supervised engines, with runtime engine updates from the shared mirror.

## Active tasks
- [Muse Glimmer 1.5](work/muse-glimmer.md), nulifyer, active
- [Cohere Transcribe 2 Nano](work/cohere-transcribe-nano.md), nulifyer, active
- [Engine refresh](work/engine-refresh.md), nulifyer, active
- [Open follow-ups](work/open-follow-ups.md), nulifyer, active

## Next action
Finish the Muse Glimmer 1.5 and Cohere Transcribe 2 Nano evaluations, then ask the user which quant and which speech engine route to build on.

## Blockers
- None known.

## Verification
- The release gate last passed for v0.11.54 (e4427ccf). ae5cc5ee, which removes the C++ service, is newer than that tag.
