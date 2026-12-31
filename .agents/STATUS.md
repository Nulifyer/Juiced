# Status

## Project state
Phase: 3 of the [plan](PLAN.md), with phase 2 engine work still open.
v0.22.0 is the latest release. It lists every way a model can think, also while the model is unloaded. Since v0.21.0 a model larger than the GPU runs partly from system memory on llama.cpp, ik_llama.cpp and mistral.rs, not only mixture-of-experts models on llama.cpp. mage runs it. It serves chat, embeddings, rerank, speech, images, video, audio and 3D through supervised engines, with engine builds from the shared mirror.

## Active tasks
- [Engine refresh](work/engine-refresh.md), nulifyer, active
- [Open follow-ups](work/open-follow-ups.md), nulifyer, active

## Next action
None waiting; the open items are in [open follow-ups](work/open-follow-ups.md).

## Blockers
- None known.

## Verification
- The automatic engine release first passed end to end for v0.12.0 (4fca8e75). The release gate runs on each tag.
