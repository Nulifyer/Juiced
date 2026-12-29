# Status

## Project state
Phase: 3 of the [plan](PLAN.md), with phase 2 engine work still open.
v0.12.1 is the latest release: engines update only with Juiced, which releases itself when they change, and clients' thinking levels fit the loaded model. mage runs it. It serves chat, embeddings, rerank, speech, images, audio and 3D through supervised engines, with engine builds from the shared mirror.

## Active tasks
- [Muse Glimmer 1.5](work/muse-glimmer.md), nulifyer, active
- [Inkling 2 Mini](work/inkling-2-mini.md), nulifyer, active
- [Cohere Transcribe 2 Nano](work/cohere-transcribe-nano.md), nulifyer, active
- [Engine refresh](work/engine-refresh.md), nulifyer, active
- [Model setup by type](work/model-setup.md), nulifyer, blocked
- [Open follow-ups](work/open-follow-ups.md), nulifyer, active

## Next action
User decides on the Inkling 2 Mini recommendation (keep Qwen4 on mage) and on the open questions in the model setup design.

## Blockers
- None known.

## Verification
- The automatic engine release first passed end to end for v0.12.0 (4fca8e75). The release gate runs on each tag.
