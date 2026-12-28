# Design: resolve any model repo, browse the catalog, manage models

Status: complete
Closing note (2026-12-28): implemented and released in v0.11.41. Status before: revision 3 (2026-12-10): table placement and unsloth table parts corrected from live Hub checks; phases 1-3 implemented on integrate/model-variants-discover
Ledger: [model-variants-discover.md](model-variants-discover.md)
References (session 31b172a5 scratchpad): `model-variants-reference.md` (variant and Hub API research, primary sources), `upstream-lemonade-review.md` (upstream Lemonade at 8f520ce4). Upstream still uses filename rules and curated suggestions; ideas taken from it are marked "upstream".

## Principle

Juiced decides what a file is and how to run it from evidence: repo layout and names first, file headers where names are ambiguous or a download is about to start. Every launch setting carries the source that set it. Juiced names no specific models; it ranks what exists, and its only defaults are host rules (what fits, at a sensible precision).

## 1. Repo resolver (service)

One module, `library/resolve.rs`, replaces the GGUF rules in `library/quant.rs` (`is_model_file`, `group`) and feeds `library/local.rs` role assignment. Hub listings, native `/pull/variants`, local intake and auto-registration call it, so a file has the same role everywhere. Non-GGUF path roles in `local.rs:203-229` (`vae`, `text_encoder`, `voices`, `tokenizer`, `config`) stay as they are.

### 1.1 Header reads

- **Cost model (measured):** `general.type` and `general.architecture` are in the first 100 bytes; `split.*`, `nextn_predict_layers` and `general.basename` come after the tokenizer, at about 10.9 MB in a 248k-vocab model. Companion headers (projector, n-gram part, imatrix) end within a few KB to 60 KB.
- **When:** on repo open, read headers only of small or ambiguous GGUF files: files outside any name series, candidates for a series' missing parts, and files whose name says projector, drafter or imatrix. Read a main model's full header only for the variant about to be pulled (or on explicit expand). Until read, show bits per weight and "includes MTP" as unknown.
- **How:** one open-ended ranged GET per file with a streaming parser that stops at the end of the needed section (the KV section for roles, the tensor table only when the histogram is needed). No fixed 1 MiB chunks.
- **Cache:** successful reads only, keyed by LFS sha256, stored in the artifact store. A 429 or network failure is not cached.
- **Auth and mirrors:** send the Hugging Face token to the Hub origin for `/resolve/` and strip it on the cross-host redirect (also fixes gated pulls; README.md:203 says they fail today). Token from `HF_TOKEN`, then `HF_TOKEN_PATH`, then `$HF_HOME/token` (upstream). `JUICED_HUGGINGFACE_URL` stays the endpoint override; if a mirror lacks Range, fall back to name rules.
- **Rate limits:** Range reads count in the Hub's resolver bucket. At most 4 concurrent reads per repo; back off by the `RateLimit` header's `t=` value on 429.

### 1.2 File roles

| Role | Evidence (header) | Fallback (name or layout) |
| --- | --- | --- |
| model | `general.type=model` or absent, with an architecture | `.gguf` in a name series or not matching below |
| split part | `split.count>1`, `split.no` 0-based | `-NNNNN-of-NNNNN.gguf`, 1-based |
| projector | `general.type=mmproj` or architecture `clip` | `mmproj` in name |
| MTP sidecar | same architecture as its model, no `token_embd.weight`, tensor count far below the model's | `mtp-` prefix, `MTP/` folder |
| DFlash drafter | architecture `dflash` | `dflash-` prefix |
| importance matrix | `general.type=imatrix` | `imatrix` in name |
| adapter | `general.type=adapter` | none |
| table part | `split.no>0`, no architecture, no name series of its own | none |
| byte split | none | `.gguf.partNofM` |

- A full model that carries an MTP head (`-mtp.gguf`, `nextn_predict_layers>0`, has `token_embd.weight`) is a model, not a sidecar.
- A GGUF without `context_length` is never a chat variant: it goes to the image path (diffusion GGUFs with `flux`, `qwen_image` or no architecture) or shows as not runnable.
- Byte splits (`.gguf.partNofM`) show as "needs joining; not supported" instead of disappearing.
- Importance matrices, adapters, patches, scripts, images and text are never variants.

### 1.3 Variants

A variant is a main model (one file or a complete name series), plus any table slot, plus optional companions.

- **Labels:** the quant token plus every name token after it (`IQ3_S`, `IQ3_S-mtp`). No two variants share a label. Native label lookup matches the full label first.
- **Table slot:** a name series missing parts (`…-00001-of-00002.gguf` with no `00002`) is listed when the repo has candidate files whose header has the same `split.count`, the missing `split.no`, no architecture, and all candidates are the same kind (one tensor set at different precisions). Candidates become a choice (ISTA Qwen4: `ngram/…-BF16.gguf` 41 GB or `ngram/…-Q8_0.gguf` 22 GB, BF16 first as the source precision, Q8_0 when disk is short). After part 1 is downloaded, `split.tensors.count` must match (`engines/split.rs:55` verifies locally); a mismatch fails the pull with a clear error.
  - In the Juiced store, the chosen file is a set member named `…-00002-of-00002.gguf` (set members already carry their own names, `library.rs:1751-1785`; artifacts are sha256-keyed, `artifacts.rs:2107`). One stored copy serves every quant that uses it.
  - In locations Juiced does not own (external Hugging Face cache, read-only folders), the launch passes `--ple <file>` instead. `--ple` joins the allow-list as a Juiced-set flag.
  - The table needs disk space only. llama.cpp keeps it on the SSD, memory-mapped, and reads only the rows a token needs, with any `-ngl` (ISTA model card, checked 2026-12-10). It is not reserved against GPU memory or RAM, and Juiced adds no placement flag.
  - Complete series can carry the table too: every unsloth/Qwen4-35B-A3B-GGUF quant is a two-part series whose part 2 is a one-tensor `per_layer_token_embd.weight` table (UD-IQ2_M: 15.09 GB model, 11.52 GB table). On repo open, read the header of every non-first split part (a few hundred bytes) and treat a part whose only tensor is `per_layer_token_embd*` as a table part, excluded from model bytes, fit and the default.
- **Projectors** are optional companions, listed and pullable. Matching follows llama.cpp's `-hf` rule: same folder or an ancestor, deepest wins, then precision (F16/BF16 first). `general.basename` only separates models in multi-model repos (the ISTA projector has none). Text-only use stays possible.
- **Drafters:** separate MTP sidecars and DFlash drafters are optional companions in phase 3, with `-md` and `--spec-type draft-dflash` binding. Whether unsloth's sibling `MTP/` folder pairs with its quants is decided in phase 3 (the `-hf` rule does not pair it).

### 1.4 Default variant (host rule)

- Delete the preferred-quant lists: `rank()` in `library/native.rs:92`, `common` in `ui/src/libraryData.ts:58,196`, `COMMON` in `barista/tools/acquire.rs`.
- Default: the highest-precision variant at or below about 8.5 bits per weight whose GPU bytes (model files only, not table parts or projector) plus a context reserve fit the GPU (system memory without one). Table parts need only disk space. Before the header is read the reserve is 15%; after, it is computed from KV dimensions at the default context.
- If nothing fits, the smallest variant, marked as not fitting. Ties go to the variant without extra components; `-mtp` builds are preferred when the engine supports MTP.
- The native default pull changes from Q4_K_M to this rule; document it in docs/api.

## 2. Run plan (service)

`launch_plan.rs` already layers saved arguments, Tune, recipe, model-file defaults, Juiced defaults and family defaults (`engines/memory.rs:875-974`).

- **Provenance (phase 4):** each appended flag records its source (`header`, `repo`, `engine`, `tune`, `operator`, `family`); `GET /juiced/models/{id}/launch` returns them and the inspector shows them.
- **MoE placement (phase 4):** take explicit `-ngl`, `--n-cpu-moe` and `-ot` from `llama-fit-params` (already used for reservations, `engines/memory.rs:553-664`), so admission and launch agree. Never pass bare `--fit on`.
- **MTP:** keep `--spec-type draft-mtp` from the header. `--spec-draft-n-max` only from Tune; the publisher measured 0.9x to 1.5x.
- **Engine support (phase 4):** no pre-download architecture list (engines update at runtime, so a compiled list goes stale). Detect the engine's load error for an unknown architecture or tensor type and offer Update in place; optionally probe each installed engine version once and cache the result.
- **Model-card hints (phase 4):** extract `llama-server`/`llama-cli` lines from README code blocks, keep only allow-listed flag names, render as text in the inspector, never apply.

## 3. Discover

### 3.1 What opens

Live Hugging Face results Juiced can run, sorted by Trending, with the filter bar. No suggestions, no "Recommended" badge, no example model names in the placeholder.

### 3.2 Service search

- **GGUF stream:** one `GET /api/models?filter=gguf` with `sort` (`trendingScore` default; `downloads`, `likes`, `lastModified`, `createdAt`), `search` when text is given (the Hub matches multi-word text itself), `num_parameters=min:…,max:…` for size, `limit` up to 20 (README cap), and `expand[]` = `downloads`, `likes`, `trendingScore`, `lastModified`, `pipeline_tag`, `tags`, `gguf`, `baseModels`, `gated`, `siblings` (names only, about 16 KB per repo).
- **Task** is classified in the service from `gguf.context_length`, `gguf.architecture`, `pipeline_tag` and tags; a missing tag with `context_length` present is chat (9 of the top 100 trending GGUF repos have no tag, including unsloth and lmstudio-community Qwen repos). `pipeline_tag` is sent upstream only for non-GGUF streams.
- **Fit estimate** from `gguf.total` and the smallest quant in `siblings`, labelled "estimate" (it undercounts split and table repos). Exact sizes come when a repo opens.
- **Filling filtered pages:** filters the API can't apply (fit, task for GGUF) are applied while following the cursor, up to 3 upstream pages per request. At the cap, return what matched with `next_cursor`; the console says "N matches so far" and offers Show more.
- **Best match** sort with search text re-ranks each page by name match (exact, prefix, word, substring), then the upstream key (upstream).
- `source=catalog` and catalog-first ranking are removed. `repo=` exact lookup stays.

### 3.3 Grouping

Rows are repositories. The detail panel lists variants (1.3) and, when the repo declares a base model, "Other quantizations" from `filter=base_model:quantized:<base>`, paged (popular bases have thousands).

### 3.4 The compiled catalog

`library/catalog.json` stops being a suggestion source and becomes `library/known_layouts.json`: engine pins and companion file sets for non-GGUF repos (kokoro, moonshine, trellis, ACE-Step and others), and native name-to-repo aliases used by `native_api.rs:481` so existing API clients keep resolving names. No recommended quant. The schema check against `src/cpp/resources/server_models.json` is replaced by a schema test on `known_layouts.json` itself.

## 4. Model management

- **Remove from anywhere:** Installed rows (single and bulk), the inspector, the Quants list (per quant), Discover's detail for any quant on disk, Storage's "Models on disk". Deleting an unregistered file set is an artifact operation, not `remove_model`.
- **Unload and remove:** one confirmation. Order: disable (blocks new loads), cancel pulls and "then load" follow-ups for the same files, unload and drain in-flight requests, re-check, unregister, delete. Removal of a file another pull is fetching is refused with the reason.
- **Shared files** (table parts, projectors) are deleted with the last model that uses them; the confirmation lists what stays and why. This ships in phase 1 with shared table parts.
- **Downloads:** Discover's detail shows Cancel for a download in progress.
- **Disk size per row** in Installed, sortable.
- **Orphans:** Storage lists files no model uses with Delete (existing `POST /juiced/library/local/delete`).
- Fix stale text: `ui/src/ModelUpdate.tsx` (old files are deleted), `README.md:244`.

## 5. Phases

1. **Resolver:** roles (1.2), table slot with store link and `--ple` fallback and RAM budgeting, projector listing/pull/binding, distinct labels, host-rule default and deletion of preferred-quant lists, lazy header reads with sha256 cache, token on `/resolve/`, shared-file removal text. Local intake and auto-registration use roles.
2. **Discover:** single GGUF stream with service-side task classification, trending default, filtered-page filling, catalog retirement to `known_layouts.json`, docs (README lines 15, 203; docs/guide/models.md; docs/api/juiced.md).
3. **Management and drafters:** remove everywhere, unload-and-remove ordering, Cancel in Discover, disk sizes, orphans; MTP sidecar and DFlash companions. Drafter ranking: shared folder depth, exact quant, nearest bits, path (upstream `hf_variants.cpp:141-175`); a repo with both MTP and DFlash drafters stays unresolved until the user picks. The drafter's kind sets `--spec-type` (source: repo) unless the operator overrides it. Then LoRA adapters as a typed companion (`--lora` is manager-owned today, `runtime_arguments.rs:1098-1116`) and `--no-mmproj` for text-only use of a vision model.
4. **Run plan:** provenance, MoE placement from `llama-fit-params`, engine-support detection with Update, tensor histogram and bits per weight, unknown tensor types, model-card hints. Per-response context numbers (slot, prompt, evaluated, cached, capacity tokens; upstream PR #4403) to show the cache at work. Fit fixtures from upstream's real-hardware failures: cgroup v2 limits (#4303), AMD iGPU dedicated plus shared memory (#4273), UMA budgets with CPU offload (#3988), disagreeing memory readings (#4182). Check that an operator can override a reservation refusal when the estimate is wrong (upstream #3986 stopped refusing loads over estimates). Upstream's pinned, CI-tested engine builds can mark a known-good version for the Update offer.

Fixtures: synthetic GGUF headers built by a test writer (no multi-MB files; `check-added-large-files`), plus recorded tree JSON for ISTA Qwen3.8-27B, ISTA Qwen4-35B-A3B, an unsloth repo with per-quant folders and `MTP/`, bartowski, a vision repo with several projector precisions, and a mradermacher byte-split repo.

Each phase ends with the full gate and a Fable review of that phase's diff and design before release.
