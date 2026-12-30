# Status

## Project state
Phase: 3 of the [plan](PLAN.md), with phase 2 engine work still open.
v0.19.0 is the latest release: Wan models make video clips as jobs, an alias can hold a thinking level, running models show the memory they hold, and the engine confirms the largest-context advice. mage runs it. It serves chat, embeddings, rerank, speech, images, video, audio and 3D through supervised engines, with engine builds from the shared mirror.

## Active tasks
- [Engine refresh](work/engine-refresh.md), nulifyer, active
- [Model setup by type](work/model-setup.md), nulifyer, active
- [Open follow-ups](work/open-follow-ups.md), nulifyer, active
- [Video generation](work/video-generation.md), nulifyer, active

## Next action
Release video, alias thinking levels and the memory changes, then add KTransformers from [engine refresh](work/engine-refresh.md).

## Blockers
- None known.

## Verification
- The automatic engine release first passed end to end for v0.12.0 (4fca8e75). The release gate runs on each tag.
