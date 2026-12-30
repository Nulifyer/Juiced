# Status

## Project state
Phase: 3 of the [plan](PLAN.md), with phase 2 engine work still open.
v0.17.0 is the latest release: engine installs can be cancelled, drafters attach to installed models, split models copy from the server, Storage finds unused engine environments and FastFlowLM weights, TheNoise installs, and ik_llama.cpp and Strata come from the shared mirror. It serves chat, embeddings, rerank, speech, images, audio and 3D through supervised engines, with engine builds from the shared mirror.

## Active tasks
- [Engine refresh](work/engine-refresh.md), nulifyer, active
- [Model setup by type](work/model-setup.md), nulifyer, active
- [Open follow-ups](work/open-follow-ups.md), nulifyer, active

## Next action
The user tries a voice turn with Home Assistant and answers the open questions in [open follow-ups](work/open-follow-ups.md) and [engine refresh](work/engine-refresh.md).

## Blockers
- None known.

## Verification
- The automatic engine release first passed end to end for v0.12.0 (4fca8e75). The release gate runs on each tag.
