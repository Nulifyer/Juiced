# Status

## Project state
Phase: 3 of the [plan](PLAN.md), with phase 2 engine work still open.
v0.20.0 is the latest release: KTransformers runs mixture-of-experts checkpoints larger than the GPU on NVIDIA, and SGLang gives Qwen3-Next its own rope base. mage runs it. It serves chat, embeddings, rerank, speech, images, video, audio and 3D through supervised engines, with engine builds from the shared mirror.

## Active tasks
- [Engine refresh](work/engine-refresh.md), nulifyer, active
- [Open follow-ups](work/open-follow-ups.md), nulifyer, active

## Next action
The user decides on QEngine and the open GPU-planning changes; see [engine refresh](work/engine-refresh.md).

## Blockers
- None known.

## Verification
- The automatic engine release first passed end to end for v0.12.0 (4fca8e75). The release gate runs on each tag.
