
> **Runtime support.** These files need llama.cpp with Qwen4 support ([ggml-org/llama.cpp#33626](https://github.com/ggml-org/llama.cpp/pull/33626)).

### Strata Engine

[Strata](https://github.com/Niko1221/Strata) supports these GGUFs. It runs them on a single NVIDIA GPU, with a one-click installer and an OpenAI-compatible endpoint on localhost.

### llama.cpp

```bash
# download one build and the n-gram table (requires: pip install -U "huggingface_hub[cli]")
hf download ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF \
  --include "*IQ3_XXS*.gguf" "ngram/*BF16*" --local-dir .

# the n-gram table is the build's second file: link (or copy) it under that name
ln -s ngram/Qwen4-35B-A3B-ngram-BF16.gguf Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00002-of-00002.gguf

llama-cli -m Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf \
  -p "Explain mixed-precision quantization." -ngl 99
```
Both n-gram files are stored as file 2 of 2 and fit every build, so one downloaded table serves every build: to try another build, download its file (`--include "*IQ2_S*.gguf"`) and link the same table as `Qwen4-35B-A3B-GSQ-RCO-IQ2_S-00002-of-00002.gguf`. llama.cpp builds with the `--ple` option can also load the table directly: `--ple ngram/Qwen4-35B-A3B-ngram-BF16.gguf`.

With any `-ngl` setting, the token embedding stays in system memory and the n-gram table on the SSD, so neither needs VRAM. See [Token embedding and n-gram table](#token-embedding-and-n-gram-table).

### LM Studio

LM Studio downloads only the model file. Download one n-gram table from `ngram/` (`Qwen4-35B-A3B-ngram-BF16.gguf`, or `Qwen4-35B-A3B-ngram-Q8_0.gguf` with less disk space), put it into the same folder as the model (by default `~/.lmstudio/models/ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF/`), and rename it to the build's second file, for example `Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00002-of-00002.gguf`. Then load the model as usual. One table serves every build: copy it once per build under that build's name.

### Smaller n-gram table

We recommend the BF16 table, the precision of the checkpoint: all results in this card were measured with it. If the 41 GB download or the disk space is a problem, download the Q8_0 table (21.76 GB) instead and link it the same way:

```bash
hf download ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF --include "*IQ3_XXS*.gguf" "ngram/*Q8_0*" --local-dir .
ln -s ngram/Qwen4-35B-A3B-ngram-Q8_0.gguf Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00002-of-00002.gguf
```
The table is read with one lookup per token from the SSD, so its type changes neither VRAM nor speed. We have not benchmarked the Q8_0 table.

### Images

Download the vision projector and pass it with `--mmproj`:

```bash
hf download ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF \
  --include "mmproj-*" --local-dir .

llama-server -m Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf \
  --mmproj mmproj-Qwen4-35B-A3B-BF16.gguf -ngl 99
```
With `llama-mtmd-cli`, also pass `--jinja` so that the chat template embedded in the GGUF is used.

### Speculative decoding

Every build includes the base model's multi-token-prediction (MTP) layer, from the updated MTP weights Qwen released on December 7, 2026, quantized with llama.cpp to Q4_K (its indexer projections stay BF16), 0.49 GB in the model file; it is not part of the GSQ-RCO search. llama.cpp uses it as the draft for speculative decoding:

```bash
llama-server -m Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf --ple Qwen4-35B-A3B-ngram-BF16.gguf -ngl 99 \
  --spec-type draft-mtp --spec-draft-n-max 3
```
Without these options the MTP layer is not loaded. In a short test with the IQ3_XXS build on one H200 (three prompts, greedy decoding), 42% to 76% of the drafted tokens were accepted, and generation ran at 0.9 to 1.5 times the speed without speculative decoding.

Model files downloaded before December 7, 2026 have the earlier MTP layer. Only that layer changed (0.49 GB), so you can update a file in place instead of downloading it again:

```bash
hf download ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF --include "mtp-patch/*" --local-dir .
python mtp-patch/patch_mtp.py Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf
```
The script checks the file's SHA-256 before and after; the result is identical to the current file on the Hub. It does not change files inside the Hugging Face cache; copy such a file out first (`cp -L`).

### Chat template and reasoning effort

The GGUFs embed the base model's chat template and its recommended sampling defaults for thinking mode (temperature 1.0, top-p 0.95, top-k 20). Reasoning effort accepts `xhigh`, `high`, `low` or `off`; the default is `high`.

```bash
llama-server -m Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf --ple Qwen4-35B-A3B-ngram-BF16.gguf -ngl 99 \
  --reasoning-effort xhigh
```
Effort `xhigh` is the setting all results in this card were measured with. Per request, set `"reasoning_effort": "xhigh"` in the chat completion body. According to the base model's card, the model may answer without thinking at any effort other than `off` when it judges a task simple enough.

---

