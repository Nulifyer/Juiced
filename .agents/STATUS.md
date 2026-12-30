# Status

## Project state
Phase: 3 of the [plan](PLAN.md), with phase 2 engine work still open.
v0.16.0 is the latest release (v0.15.0 was tagged but its image failed to build): speech models have a default voice and saved voices, embedding, rerank, transcription and speech models are checked against a known answer after they start, recipes say what backs them, each model page shows its everyday settings first, and engines update only with Juiced, which releases itself when they change. mage runs v0.16.0. It serves chat, embeddings, rerank, speech, images, audio and 3D through supervised engines, with engine builds from the shared mirror.

## Active tasks
- [Muse Glimmer 1.5](work/muse-glimmer.md), nulifyer, active
- [Cohere Transcribe 2 Nano](work/cohere-transcribe-nano.md), nulifyer, active
- [Engine refresh](work/engine-refresh.md), nulifyer, active
- [Model setup by type](work/model-setup.md), nulifyer, active
- [Open follow-ups](work/open-follow-ups.md), nulifyer, active

## Next action
The user tries a voice turn with Home Assistant and picks the next item from [open follow-ups](work/open-follow-ups.md) or [engine refresh](work/engine-refresh.md).

## Blockers
- None known.

## Verification
- The automatic engine release first passed end to end for v0.12.0 (4fca8e75). The release gate runs on each tag.
