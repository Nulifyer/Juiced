# Status

## Project state
Phase: 3 of the [plan](PLAN.md), with phase 2 engine work still open.
v0.18.0 is the latest release: Ollama generate chats through the template, earlier thinking returns to the model, Anthropic streams ping and count input tokens, Strata and mistral.rs take downloads with a projector, and deleted models stay deleted after a restart. mage runs it. It serves chat, embeddings, rerank, speech, images, audio and 3D through supervised engines, with engine builds from the shared mirror.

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
