# Test model services

Use **Test services** to check a model before you connect another app. The model
must be Hot or On demand. A model that is not loaded loads on first use.

**Try a model** has one model menu, grouped by service. The page shows the form
for the chosen model's service.

## Test chat

1. Open **Test services → Try a model**.
2. Choose a chat model.
3. Send a short prompt and check that the answer completes.
4. Use **Stop** to cancel the request. **New chat** clears the conversation.

**Max reply** caps each reply in tokens, up to the model's output limit.
**Thinking** lists what the model can do, such as **Off**, **Low** and **High**, and
marks the default. Some models only turn thinking on or off, and models with nothing
to choose show no control. A model that has never been loaded shows its levels after
the first load. If the engine doesn't report what the model can do, you get a plain
on/off switch.

Under each reply, the token count and speed are followed by the reply's context
numbers when the engine reports them, for example **1,650 prompt · 1,631 cached
· 19 evaluated · 4 generated · 5% of 32,768 context**. **cached** tokens came
from the engine's prompt cache and **evaluated** ones were read for this reply.
Numbers the engine doesn't report are left out. **Compare** shows the same line
under each model's speed.

Replies render as Markdown: tables, lists, links and code blocks with a copy
button. When the model reasons first, a **Thinking** line shows while it works
and becomes **Thought for Ns**. Select it to read the reasoning.

When the model line says **accepts images**, you can paste, drop or pick up to
four images per message. Only llama.cpp models with a vision projector accept
images. The browser shrinks each image to at most 1280 pixels on the long edge
and sends it as JPEG. A chat request, images included, must stay under 2 MiB, so
start a new chat if earlier images fill it.

Chat results clear when you leave, change models, or reload. Connected clients
own saved conversations.

## Test video

1. Choose a video model under **Try a model**.
2. Enter a **Prompt**. **Add first image** starts the clip from a picture.
3. Select **Generate video**. The clip keeps rendering if you leave the page.
4. Play the clip when it says **Ready**, and select **Download** to keep it.

Videos disappear after an hour or when Juiced restarts. A smaller size, a shorter
length or fewer steps finish sooner, but a size far below the model's own shows only
colored noise. Wan 2.2 5B works at 704 × 480 and up.

## Test transcription

1. Choose a speech-to-text model under **Try a model**.
2. Choose an audio file, or select **Record** and speak, then **Stop**.
3. Select **Transcribe** and review the **Transcript**. A recording transcribes
   when you stop.

Any audio the browser can play works. The browser converts it to 16 kHz mono WAV
before upload, up to 8 MiB (about 4 minutes). Recording needs HTTPS or localhost.
Enter **auto** or a language code such as `en` under **Language**.

## Test speech

1. Choose a text-to-speech model under **Try a model**.
2. Enter the **Text** to read.
3. Choose a **Voice**, a speed and an audio format.
4. Select **Speak** and listen to the result.
5. Select **Download** to keep the audio before you leave.

Available voices depend on the engine, and the ones you saved come first. A running worker does not prove that a
voice produces intelligible audio.

## Test images

1. Choose an image model under **Try a model**.
2. Enter a **Prompt**, and optionally what to **Avoid**.
3. Choose a **Size**. Leave **Steps** and **Seed** empty to use the model's defaults.
4. Select **Generate** and inspect the image.
5. Select **Download** to keep the image before you leave.

Values you set here override the model's image defaults for this request.
Check [image API limits](../api/automatic1111.md) before configuring another client.

## Test embeddings

1. Choose an embedding model under **Try a model**.
2. Enter a few texts, one per line.
3. Select **Embed** and compare the cosine similarity of each pair.

## Test rerank

1. Choose a rerank model under **Try a model**.
2. Enter a **Query** and a few documents, one per line.
3. Select **Rank**. The documents show best first, each with its score.

## Test classification

1. Choose a classification model under **Try a model**.
2. Enter a text and select **Classify**. Each label shows with its score,
   highest first.

## Test audio and 3D generation

Audio models take a prompt, optional lyrics, a length and a seed, then select
**Generate**. 3D models take an object photo, then select **Generate mesh** and
download the `.glb` file. Both can take minutes, and the first request also loads
the model.

## Compare chat models

1. Open **Test services → Compare**. It needs at least two chat models that are
   Hot or On demand.
2. Choose two models, and an optional third.
3. Enter a shared prompt and select **Compare**. Images are offered when every
   selected model accepts them.
4. Read each reply with its **Total**, **First token** and **Speed** figures.
   Total is the time from sending the prompt to the finished reply.

Keep the prompt, settings and host load the same when you compare. A single test
does not establish general model quality or performance.
Use [Diagnostics](diagnostics.md#inspect-requests) to investigate failed requests.
