# Download or import models

Get weights through **Models → Discover** or from a local file. Then add the model
with the loading policy you want.

## Find and download a model

1. Open **Models → Discover**. It opens on the GGUF models trending on Hugging
   Face right now. Juiced does not keep a list of suggested models.
2. Search by name, for example `qwen3`, `llama`, `kokoro` or `whisper`, or set
   a filter beside the search box. Filters combine, and **Clear filters** resets
   them. Type a full repository name such as `unsloth/Qwen3-0.6B-GGUF` to put
   that repository first, even when Hugging Face lists it on no page. A search
   without an engine filter also finds non-GGUF models Juiced can run, listed
   after the GGUF results.

   | Filter | Choices |
   |---|---|
   | **Any type** | What the model does, such as **Chat** or **Speech to text** |
   | **Any engine** | Every engine Juiced knows, with the formats it loads. Engines not installed here are marked **not installed** |
   | **Any hardware** | **Fits GPU**, **Fits memory** (GPU or system memory) or **NPU** |
   | **Any size** | The parameter count, from **Under 4B parameters** to **Over 40B** |
   | **Trending** | The order: **Trending**, **Most downloads**, **Most liked**, **Recently updated** or **Newest**. With search text, **Best match** is the default |

   Hugging Face applies the search text, size and order. Juiced applies the type
   and hardware filters to each page Hugging Face returns and reads up to three
   pages to fill one. Without search text, **Embeddings**, **Rerank** and **Images** ask
   Hugging Face for GGUF repositories tagged for that task; search by name to
   find one published without the tag. Hugging Face sizes some repositories by
   an adapter or one file, so **Any size** also drops a row whose name or files
   say it belongs to another size. Without search text, Discover lists only
   models a Juiced engine runs; a search shows the others too, marked as not
   runnable. **Text to speech**, **Speech to text**, **Audio** and **3D** without
   search text also list what each engine for that type finds with its engine
   filter, described below, merged in Hugging Face's order; the info button next
   to the count says so. The order can shift by a few rows with the page size.
   Once those engines' lists run out and a page of Hugging Face's list holds
   too few models Juiced runs, the list ends there instead of offering **Show
   more**, and the info button says so; search by name for others. A repository that holds only adapters reads **Adapter for an
   installed model**. Results load 12 repositories at a time; when there are
   more, the count reads **First 12 models** and **Show more** loads the next
   page, which starts right after the last row shown. When Juiced stops reading
   before it found 12, the count reads, for example, **3 matches so far**, and
   **Show more** searches on. **Search more** appears when nothing matched yet.
   **Clear filters** keeps the order.

   With an engine filter, results show only files that engine runs: its model
   formats, its task, and for Strata only GGUFs of its one architecture. The
   detail panel's **Runs on** lists every engine that can run a quant. When
   there is a choice, **Engine** starts on the filter's engine, and Juiced
   offers to install it on download if it is missing.

   Hugging Face can't filter by the files some engines load, so for those
   engines Juiced searches differently and keeps what fits:

   - **whisper.cpp** and **Parakeet**: repositories tagged `whisper.cpp` or
     `parakeet.cpp`, with whisper.cpp's ggml `.bin` files or Parakeet GGUFs.
     A repository without the tag shows up when you search for it by name.
   - **Kokoro**, **Moonshine**, **FUTO transcribe** and **OpenMOSS**: ONNX or
     GGUF repositories named for the engine, laid out the way it loads them,
     such as a Kokoro model beside its `voices` pack.
   - **ACE-Step**, **ThinkSound** and **TRELLIS**: repositories laid out like a
     file set Juiced knows, including mirrors and copies in other folders.

   The info button next to the count says how the search was made. When nothing
   matches, the empty list says it instead.

   Some EXL3 publishers keep each bitrate on its own branch. Such a row reads,
   for example, **4 bitrates on branches**. **View** reads the branches and opens
   the model on the bitrate that fits this machine best.
3. Each result is one row: the repository, one quant with its size and a fit dot,
   and one action. Hugging Face lists file names without sizes, so a row first
   shows an estimate, such as **≈ 4.0 GiB est.**, worked out from the
   parameter count and what published builds of the smallest quant measure.
   Hover it to see how it was estimated.
   Such a row offers **View**. Once you open a model, its row shows exact sizes.
   The quant shown is the one on disk if there is one. Once the model is open, it
   is the quant Juiced picks for this machine: the highest precision up to 8-bit
   that fits. **Download** fetches that quant and adds the model as
   **On demand**. A row marked **✓ On disk** offers **Open model** or **View**
   instead. **View** also replaces **Download** for a quant that is too big for
   this machine, gated or not downloadable. Select the model's name or
   **N quants** to open the detail panel with every quant.
4. In the detail panel, compare the quants. Each row shows a fit dot, the quant,
   its state on this machine and its size. The quant Juiced picks for this
   machine is marked **Default**; it is never an MTP build when a plain build of
   the same quant exists, and an MTP build is marked **MTP**. A quant on disk is a model, so its
   state is that model's loading policy. An unfinished split download shows the
   parts on disk. **This machine** spells out the fit, such as
   **Fits in GPU memory** or **Runs on the CPU**. A model no Juiced engine
   runs, such as a text-to-speech GGUF, says so and can't be downloaded. So
   does a vision or OCR checkpoint that ships no chat format, such as
   Florence-2: vLLM can't chat with it, so Discover never offers it as chat.
   A speech-recognition GGUF language model, such as Qwen3-ASR, runs on
   llama.cpp as a chat model; Juiced's transcription endpoint doesn't use it. It
   takes audio input only when the repository has a llama.cpp audio projector,
   which downloads with it. Some Nemotron Transcribe repositories ship a
   nemo-speech encoder instead, which llama.cpp can't load: Juiced doesn't list
   that encoder, and their builds chat in text only. An embedding or reranker GGUF, such
   as bge-m3 or bge-reranker-v2-m3, serves only `/v1/embeddings` or
   `/v1/rerank`. Some conversions of a reranker leave out the part that ranks;
   Discover marks those as not runnable when the repository is tagged for
   ranking, and lists them as chat models otherwise.

   Opening a GGUF quant reads its tensor table from Hugging Face. **Weights**
   then shows its bits per weight, its main type and its output type, for
   example **4.83 bpw, mostly Q4_K (71%), Q6_K output**, and **Tensor types**
   breaks the model's bytes down by type. Bits per weight count the model's own
   tensors and leave out a per-layer table. Until the table is read, **Weights**
   reads **bpw unknown**: a quant name such as Q4_K_M names only the main type,
   so Juiced never takes the bits from it. A type Juiced doesn't know is named
   by its number, such as **uses ggml type 42, unknown to Juiced**. If Hugging
   Face limits requests, select **Retry**. Each quant read shows its bits per
   weight in the list. An EXL3 checkpoint shows the bitrate its branch states,
   such as **4.00 bpw**.
   A quant on disk offers
   **Open model** and **Remove** instead of **Download**. **Remove** deletes the
   model that uses it and the files nothing else uses, after one confirmation.
   When a quant is on disk but could not become a model, **Remove** deletes its
   files.
5. For a vision model, **Vision projector** names the projector that downloads
   with it. Choose another, or **None (text only)** to leave it out. Some
   repositories publish a model in two parts whose second part is an n-gram
   table. Juiced reads the files' headers to pair each quant with its table and
   shows it under **N-gram table**. When the repository offers the table at two
   precisions, such as BF16 and Q8_0, choose one there. The engine reads the
   table from disk, so it needs disk space but no GPU or system memory, and
   the quant's size and fit leave it out. **Download** shows the total. A build
   that keeps the table inside its own file has its fit marked **(estimate)**
   until its tensor table is read: its size still counts the table, and its fit
   leaves out a table sized from the other builds' table files. Once read, the
   fit leaves out the table's exact size and loses the mark. A model whose
   table is a separate file outside Juiced's store, such as one added from a
   folder, runs on llama.cpp only: other engines can't load a separate table
   file.
   If Hugging Face limits requests or a header can't be read, a note says the
   files are sorted by name only and when to retry.
   For a GGUF quant, **The model card suggests** lists the flags from the
   llama.cpp commands in the repository's README, without paths, hosts or
   ports. Juiced doesn't apply them. See
   [What the model card suggests](settings.md#what-the-model-card-suggests).

   When the repository publishes drafters for speculative decoding (MTP,
   DFlash or EAGLE-3 files), **Drafter** lists them with their kind and size.
   A drafter guesses the next few tokens for the model to check, which speeds
   up replies on llama.cpp while one request runs at a time. Juiced
   preselects the one beside the quant, nearest in precision. It preselects
   none when the repository mixes drafter kinds, or when the drafter is an MTP
   sidecar and the build already has its own MTP head. Choose **None** to
   download the model alone. A drafter that several quants share is kept until
   the last model that uses it is removed.
6. Choose a **Loading policy**: **Disabled**, **On demand** or **Hot**.
   **On demand** is the default.
7. Select **Download**. Progress shows in the panel and under **Downloads**.
   **Cancel download** stops it and deletes what it fetched.
   When the download finishes, the model is under **Installed** with that
   policy. For a
   split download that stopped part way, the button reads **Finish download**
   and fetches only the missing parts.

The fit estimate compares the file size with GPU and system memory. It does not
include context or engine buffers. **Size unknown** means the publisher did not
report a size.

A quant is a published weight format such as `Q4_K_M` or `Q6_K`. Smaller quants
use less storage and memory, with some loss of precision. Juiced downloads
published quants. It does not convert or quantize weights.

If Hugging Face cannot be reached, or Juiced runs offline, Discover lists only
the models already downloaded.

### Attach an adapter

A repository can publish LoRA adapters: small files that change how a model
answers without changing the model's file. Discover reads their headers and
shows each adapter's architecture and base model. A repository that holds only
adapters opens as an adapter rather than a model.

1. Open the repository in Discover. **Adapter** lists the file, its size, type,
   architecture and base model.
2. Under **Attach to**, choose an installed llama.cpp model with the same
   architecture. When none is installed, install the base model first.
3. Optionally set **Scale**, a number from -4 to 4 other than 0. `1` applies
   the adapter as trained; lower values weaken it.
4. Select **Attach**. Juiced downloads the adapter and attaches it to the
   model. A model with a different architecture is refused with the reason.

The model's memory reservation includes the adapter. Its **Settings** tab
lists it under **Companions**, where you can change the scale or **Detach**
it. Detaching keeps the file while another model uses it.

### Add a drafter later

Some repositories publish a drafter, a small file that guesses the next few
tokens so replies come faster. Before a download, **Drafter** picks one. For a
model you already have:

1. Open the model's repository in Discover and select the installed quant.
2. Under **Drafter**, choose the file and select **Attach**. When several models
   use the quant, choose which one under **Attach to**.

Juiced downloads the drafter and restarts the model if it was running. If the
repository has changed the model's file since you installed it, update the
model first. To take the drafter off, open the model's **Settings** tab and
select **Detach** under **Companions**.

## A download is a model

A model has two actions: download it, or remove it. There is no step in between.

When a download finishes, Juiced picks the engine and hardware build for this
machine, installs that engine first when it is missing, and lists the model
under **Installed**. The engine install shows under **Downloads** too. The
download keeps its policy on the server, so reloading the page or restarting
Juiced does not lose it.

If the model can't be made, the **Downloads** row says why and offers **Retry**
and **Remove**. Juiced retries by itself when the cause can pass.

The same holds for files already on disk. Juiced lists every complete model
file it finds in its own storage or in a Hugging Face cache as a **Disabled**
model, named after the file. It does this at startup and while the console is
open, and it never changes a model that already exists. When a file can't
become a model yet, for example because its engine is not installed,
**Installed** says so in one line. Files that can never be a model, such as a
text encoder on its own, are listed only under
[Reclaim space](storage.md#reclaim-space).

See [choose loading policies](loading-policy.md) and
[runtimes and hardware](runtimes.md).

## Add an NPU model

On a machine with an AMD XDNA 2 NPU and FastFlowLM installed, a search also
lists FastFlowLM's chat models, marked **FastFlowLM · Chat · NPU**. Each result
is a model family. Its row offers one size, such as `4b`, and **N sizes** opens
the rest. Pick **NPU** in **Any hardware** or **FastFlowLM (NPU)** in
**Any engine** to list only those.

1. Select **Download** on a result to fetch the size shown as **On demand**, or
   select the model's name to open the detail panel and pick another size.
2. In the detail panel, choose a **Loading policy**.
3. Select **Download**. The model is installed with that policy when the
   download finishes. A size that is already downloaded offers **Install**
   instead.

FastFlowLM downloads do not continue after a restart. If Juiced restarts during
one, download the model again.

## Download an original checkpoint

Some engines run a model's original folder instead of a GGUF file:

| Checkpoint | Engine | What Juiced downloads |
| --- | --- | --- |
| Transformers (`config.json` with `.safetensors` weights) | vLLM | Weights, shard index, config, generation config, tokenizer and chat template files |
| Exported ONNX classifier (`model.onnx`, `tokenizer.json`, `config.json`) | ONNX Runtime | The graph and its external data, tokenizer, vocabulary and config |
| Split diffusion files (`diffusion_models/`, `vae/`, `text_encoders/`) | TheNoise | One diffusion model with its VAE and text encoder |

1. Open **Models → Discover** and pick **vLLM**, **ONNX Runtime** or **TheNoise**
   in **Any engine**; without one, Discover lists GGUF repositories. Then search,
   for example `Qwen3-0.6B`. The **Classify** type lists text classifiers.
2. A checkpoint's row reads, for example, **Checkpoint · vLLM**. Select the
   model's name to see every file, the total size, the license and the engine. READMEs, images and
   other formats are skipped.
3. Choose a **Loading policy** and select **Download**. The files download at the
   repository's current commit and appear as one row under **Downloads**.
4. When the download finishes, Juiced names the model after the repository and
   installs it on the engine shown, installing that engine first if needed.

vLLM and TheNoise need a supported GPU. A checkpoint can still be downloaded on a
host without one, but its **Downloads** row then reports `no_usable_backend`.

Gated repositories need a Hugging Face token. Set `HF_TOKEN` on the server, or
sign in with `hf auth login`, and accept the repository's license on Hugging
Face. Juiced sends the token only to Hugging Face, never to the download mirrors
it redirects to. With `JUICED_HUGGINGFACE_URL` set to a mirror, only `HF_TOKEN`
is sent; the token file `hf auth login` writes is used only for Hugging Face.

Files that two models share are stored once. Removing a model deletes only the
files no other model uses. See [manage storage](storage.md).

## Download a video model

The **Video** type lists Wan models. The simplest to set up is
`Comfy-Org/Wan-2.2` on **TheNoise**, which downloads Wan 2.2 TI2V-5B with its VAE
and text encoder. A GGUF Wan model runs on **sd.cpp** and needs its VAE and UMT5
text encoder [added with it](../api/juiced.md).

Juiced doesn't run Wan 2.2 A14B, which is split into a high-noise and a low-noise
model, or the Wan variants that need an audio, control or image encoder. It doesn't
run LTX or HunyuanVideo either.

## Follow downloads

Open **Models → Downloads**. The tab lists only downloads in progress or failed,
and counts them. Model downloads and engine installs both appear here, with file
progress and errors. A finished download leaves the list by itself; its model is
under **Installed**.

- **Pause** stops a running transfer. **Resume** continues a paused or
  interrupted one, or a download that failed because the connection dropped,
  from the bytes already on disk. It still installs the model when done.
- **Retry** starts a failed transfer again from the beginning. On a row that
  reads **Not installed**, it tries to make the model again.
- **Cancel** stops a running download and deletes its partial files.
  **Remove** does the same for a queued, paused or failed one, and also deletes
  its finished files when no model uses them. A removed download that was
  waiting for its turn never starts.
- A split download is one row. It shows how many parts are on disk.
- A finished download shows **Installing** while Juiced makes its model.

Downloads continue after a restart from the bytes already on disk. Paused ones
stay paused. No download loads a model by itself.

## Download from a URL

To download one file from another site, select
**Add file → Download from a URL…**.

1. Enter the **Download URL**. It must be a direct link to the file, without a
   password, query or fragment.
2. Optionally enter the publisher's **SHA256**. Juiced then keeps the file only
   when it matches.
3. Select **Start download**.

Juiced reads the file size from the server. If the server does not report it,
the download may use the free space above the storage reserve, and stops when
the file is bigger. A file downloaded without a SHA256 shows **unverified** under
**Downloads** and **Unverified** in its file details. Add it like any local file.

## Import a local file

1. Open **Models → Discover** and select **Add file**.
2. Select **Upload from this computer…** to send files to Juiced, or
   **Pick from the server…** to use files the server can already read under
   `import_roots`. For Docker, that is a container path such as `/library`, not
   the path on your laptop.
3. For a file on the server, choose under **Keep the file**:
   **Where it is** uses the file in place, and **Copy to library** copies it into
   Juiced's storage and checks its digest.
4. Check the **Model name** and, for a vision model, the **Vision projector**.
5. Choose a **Loading policy** and select **Install**.

An uploaded or copied file that is left without a model for 30 seconds is
installed by Juiced as **Disabled**, like any other file on disk. A file used
in place is not.

A file used in place must stay at the same path. Moving or deleting it breaks
the model.

If Juiced says **This folder isn't one Juiced may import from.**, the file or a
link it follows is outside `import_roots`. Add the folder to `import_roots` in
the service config. **Juiced can't tell which engine runs this file.** means the
file is not a format Juiced reads. The (i) beside the message lists
the formats it reads.

A split GGUF keeps its parts as files named `Model-00001-of-00003.gguf`,
`Model-00002-of-00003.gguf` and so on. Keep those names, because llama.cpp finds
the other parts from the first one's name.

- To upload a split model, select every part in the file picker at once. Juiced
  checks that no part is missing before it uploads anything, then uploads the
  parts one at a time. If an upload fails partway, the parts that finished stay
  in the library. Pick the same files again to finish.
- On the server, the folder shows a split model once, as its first part with the
  part count and total size. **Copy to library** copies the parts one at a
  time. If a part is missing, Juiced names it and adds nothing.

A vision model needs its projector, usually a file named `mmproj-…gguf`.

- When uploading, select the projector together with the model file or parts.
- When picking from the server, Juiced offers the projectors in the model's
  folder under **Vision projector** and selects the first one. Choose
  **None (text only)** to add the model without image input. **Copy to library**
  copies the first projector with the model.

Uploading or picking only a projector is refused, because it cannot run alone.
The memory estimate counts every part and the projector.

## Load and check a model

1. Open the model under **Models → Installed**.
2. On the **Settings** tab, review the memory estimate and **Launch settings**.
   **Save** is unavailable while a changed setting would not fit the memory
   budget.
3. On the **Overview** tab, choose a [loading policy](loading-policy.md) and
   select **Load**. While it loads, the state shows the time so far, and the
   time left when the model loaded on the same engine before.
4. Under **Check**, select **Run check**, or **Load and check** for a model that
   is not loaded. Then [complete a service test](testing.md).

Keep the exact model ID when you configure clients. Each quant is a separate
model with its own settings and loading policy.

## Work with several models

Tick models in **Models → Installed** to **Load**, **Unload** or **Set policy…**
for all of them at once. Select the **Model**, **State** or **Memory** column
title to sort. The first chips filter by service. **Enabled** and **Disabled**
choose what the list shows; Juiced shows Enabled models when there are any, and
a search also lists Disabled models that match. A model whose name does not say
which quant it runs shows the quant beside its service.

With a model open, press Escape to close it. The arrow keys move between its
tabs.

Every model picker in the console works the same way. Open it and type part of
a name, a type such as `chat`, `image` or `speech`, or a state such as `loaded`.
Models are listed as **Loaded**, **Enabled** and **Disabled**, with type and
memory beside each. In a long list, Disabled models wait behind **Show N
disabled**; a search lists them without asking. Use the arrow keys and Enter to
choose, or Escape to keep the current choice.

**Check for updates** compares each downloaded Hugging Face model with the
current upstream file and marks changed ones **update available**. The check
itself downloads nothing. Scripts use `POST /v1/models/check-updates`.
`/v1/models` then reports `update_available` per model until the service
restarts.

Select **Update** beside **update available**, in the list or in the model's
details. Juiced downloads the new files and moves the model to them. Its
settings and loading policy stay. A loaded model reloads on the new files.

The update downloads the same projector, drafter and per-layer table the model
has, while the repository still publishes them. If one is gone, Juiced takes the
one a new download would and says so when the update starts. If the repository
no longer has any projector for a model that uses one, Juiced refuses the update
before downloading, because the model would lose image input. An attached
adapter stays attached if the new files have the same architecture. Otherwise
Juiced detaches it and says why when the update finishes.
Progress shows under **Downloads**. If the update fails, the model keeps its old
files. After a successful update Juiced deletes the files the model ran from
unless another model uses them; an adapter, and other files of the same
download that the model never used, stay. **Update** works for models whose files Juiced downloaded from Hugging
Face. For other models, download the new files from Discover.

When Juiced knows a model's repository, the model's details link to its model
card and README on Hugging Face.

## Give a model a second name

An alias is a name of your choice that points to a model. Apps keep using the
alias while you change the model behind it.

1. Open **Models**, then **Aliases**.
2. Enter a name and choose the model.
3. If the model has thinking levels, choose one to hold the alias to it. For
   example, **Always Low** makes every request through this alias think little,
   even when the app asks for more. **Never thinks** turns thinking off.
4. Select **Add alias**, then use the name as the model in your app.

Two aliases can share one model, such as a quick one for a voice assistant and one
without a level for coding. The model loads once.

## Remove a model

1. Open the model and open the **Manage** tab. It lists the model's files and
   where they are.
2. Select **Remove model**. The confirmation says how many files are deleted,
   the space that frees and which files stay. For a loaded model it also says
   that Juiced unloads it first.
3. Select **Remove model** (or **Unload and remove**) to confirm.

Removing a model deletes the files only it uses. Juiced first sets it to
**Disabled**, so no new request starts on it, and cancels a download that
belongs to it, such as an update. Then it waits up to 30 seconds for running
requests to finish, unloads the model, and removes it.

- A file another model uses stays until that model is removed too.
- A file you linked from your own folder stays where it is.
- If requests are still running after 30 seconds, the model stays, set to
  **Disabled**. The message says how many requests were running. Remove it
  again when they finish.
- **Remove model** is unavailable, with the reason beside it, when an alias
  targets the model, when another download still fetches one of its files, or
  when a file is in a read-only folder or in a Hugging Face cache outside
  Juiced's data folder. Juiced would find those files again and list the model
  again. Set the model to **Disabled** to keep its files and hide it from apps.

You can also remove models from these places:

- **Installed**: select models with their checkboxes, then select **Remove…**.
  One confirmation lists the models, the total space freed and each model that
  stays, with its reason. Files that only the selected models share are
  deleted with them. If a model can't be removed, the others are still removed,
  and the result lists each model.
- The **Quants** list in a model's details: **Remove** on a quant on disk
  removes the model that runs it. **Delete** on a quant that isn't a model, such
  as a split download that stopped part way, deletes its files.
- **Engines & hardware → Storage → Models on disk**: **Remove** on each row.

The **Disk** column under **Installed** shows the space each model's files take.
Select its heading to sort by it.

See [choose a published variant](variants.md) to add another quant while keeping
the original model.
