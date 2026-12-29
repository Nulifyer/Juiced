# Should Juiced run its engines as Docker containers?

Explored 2026-12-28 at 2b0e350e, by reading code and documents. Nothing was run. `src/` means `juiced/rewrite/service/src/`. "Inference" marks a conclusion that I did not test.

## Recommendation

No. Do not mount the Docker socket, and keep engines as subprocesses. Engines already install and update without a Juiced release, and containers would have avoided none of the last 23 releases on their own.

To get fewer releases, publish the model recipes as signed data that Juiced fetches at runtime. Start with that one file, because the saving is small.

## What still forces a release

Since v0.11.32 (3de96557), Juiced finds new engine releases, installs them beside the old build and moves the models. I sorted the 23 tags from v0.11.33 to v0.11.55 by the commits in each one.

| Main reason | Tags | Count | Would a container avoid it? |
| --- | --- | --- | --- |
| New engine: ik_llama.cpp, SGLang, Strata | .33 to .35 | 3 | No. Each needed launch, settings and memory code. Packaging would be smaller. |
| Engine source or pin moved | .36, .37, .39, .42, .43 | 5 | Not by itself. The image name would be compiled in, as the pin is now. |
| Launch, memory, slot and engine-move fixes | .44, .47 to .50, .52 to .54 | 8 | No |
| New model type: Cohere Transcribe 2 | .55 | 1 | No. It needed speech code (79c84f8a). |
| Console and library | .40, .45, .46 | 3 | No |
| Reissue with only a test fix | .38, .41, .51 | 3 | No |

Only .36 and .39 were purely about where engines come from. Of the 12 releases after .43, only .55 touched a pin.

Runtime updates now cover releases like v0.11.22, which only moved llama.cpp to b13032. Three gaps remain:

- **Recipes are compiled in** (`src/engines/memory.rs:1032`). v0.11.23 shipped one recipe, and the Glimmer recipe (781acecf) is waiting for a release now.
- **The build table is compiled in** (`src/engines/catalog.rs:642`), so a new source or GPU target needs a release.
- **Strata and vLLM ROCm have no update check** (`docs/guide/runtimes.md:46`, `:68`).

## What containers would add

Engines with large Python stacks gain most, because an image brings its own Python, compiler and libraries. SGLang and vLLM on ROCm come first, but SGLang has no gfx1150 image, so a container would not bring it to mage today (`.agents/archive/new-engines-packaging-2026-12.md:269`). vLLM CUDA and ExLlamaV3 gain less, because they already install from hash-locked packages. The llama.cpp, whisper.cpp, sd.cpp and speech archives gain least.

An image-only engine may not need Docker either. Juiced already downloads the ik_llama.cpp image layers, checks each digest and runs the files as a subprocess (5a396941, `src/engines/catalog.rs:180`).

The official llama.cpp ROCm image matched our own build on mage in today's test, so speed does not decide this. Size and availability favor our build:

| llama.cpp ROCm | Download | Notes |
| --- | --- | --- |
| Our gfx1150 build | 0.19 GB (`src/engines/catalog/llm.rs:720`) | Follows upstream releases daily |
| `server-rocm-b13741` | 7.83 GB, about 23.5 GB unpacked | `server-rocm-b13729` does not exist |

I read the download size and tags from the GHCR registry. One ROCm layer is 7.37 GB, and tags share it only while upstream leaves it unchanged. Upstream says its GPU images [are not tested beyond being built](https://github.com/ggml-org/llama.cpp/blob/master/docs/docker.md).

## Options

- **a. Status quo.** Subprocesses with runtime installs. Everything in the table keeps working.
- **b. All engines as sibling containers** through the Docker API.
- **c. Hybrid.** Containers for chosen engines. Installs without Docker need subprocesses, and Linux containers cannot use Metal, so b becomes c in practice. Juiced would maintain two launch paths.
- **d. Attach only.** Juiced proxies a server that someone else runs. No such feature exists. The `ExternalHttp` adapter still launches a command.
- **e. Podman Quadlet.** [Quadlet](https://docs.podman.io/en/latest/markdown/podman-systemd.unit.5.html) turns files into systemd units. It suits fixed services rather than on-demand models, and mage runs Docker.

| Today's behavior | Container worker (b, c) | Attach (d) |
| --- | --- | --- |
| Stop kills the process group. Linux kills workers if `lemond` dies (`src/process.rs:80`, `src/supervisor.rs:4455`). | Rewrite. A container outlives `lemond`, so startup must find and remove labelled leftovers. | Lost |
| Runtime identity hashes the libraries the worker loaded. | Refused today: another mount or network namespace fails the check, and on Linux that stops the launch (`src/runtime_identity.rs:531`, `:1137`, `src/supervisor.rs:327`). An image digest could replace it but proves less. | Lost |
| KV snapshots restore only for the same execution fingerprint (`src/cache.rs:37`). | Work with a shared volume and a new fingerprint. Existing snapshots stop matching. | Lost |
| Memory fit runs the build's own `llama-fit-params` (`src/supervisor/fit.rs:455`). | Needs a container per probe. The server image adds only `llama` and `llama-server`, so expect the rougher estimate (inference). | Lost |
| Residency and admission | Survive | Limit requests, but cannot free memory |
| Model files are shared and checked before launch. | Survive, with path mapping | Lost |
| Logs come from worker pipes and explain failed loads. | Need the Docker log stream | Lost |
| Health, request metrics, cancellation | Survive over HTTP | Mostly survive |

## Security

Whoever controls the Docker daemon can [mount the host's root directory and change it](https://docs.docker.com/engine/security/#docker-daemon-attack-surface). Docker asks for extra care when a web server creates containers, which is what Juiced would do. Without API keys, anyone who can reach the port has operator rights (`juiced/rewrite/container/README.md:21`). The entrypoint drops to uid 10001 with no capabilities (`juiced/rewrite/container/entrypoint.sh:103`). The socket would undo that.

| Mitigation | Helps with | Does not protect against |
| --- | --- | --- |
| [Path-filter proxy](https://github.com/Tecnativa/docker-socket-proxy) | Blocks whole API sections | Container create, which Juiced needs and which can ask for privileged mode or any mount |
| [Proxy that checks bind mounts](https://github.com/wollomatic/socket-proxy) | Limits host paths | Privileged mode, host namespaces, capabilities and devices, as its README says |
| Separate broker with fixed templates | Juiced can ask only for "start template X with model Y" | Bugs in the broker, which holds root. New flags, mounts or images need a broker update, so the release problem moves there. |
| [Rootless Docker](https://docs.docker.com/engine/security/rootless/) or Podman | A takeover gets one user, not root | Loss of that user's models and keys. It adds a second daemon, and ROCm through it is untested. |

Only the broker is acceptable for a network-facing Juiced.

## Practical costs

- **Paths.** The daemon resolves bind mounts on the host, not inside Juiced. Named volumes avoid this, and [`volume-subpath`](https://docs.docker.com/engine/storage/volumes/) exposes one folder.
- **Devices.** ROCm needs [`/dev/kfd` and `/dev/dri`](https://rocm.docs.amd.com/en/latest/install/docker-containers.html) plus the host's group IDs. Vulkan needs `/dev/dri`, CUDA needs the NVIDIA toolkit, and the NPU needs `/dev/accel` and unlimited memlock.
- **Network.** Workers listen on loopback. [`--network container:`](https://docs.docker.com/engine/network/#container-networks) keeps that, but recreating Juiced breaks its workers (inference). A shared network exposes each engine to its neighbors.
- **Versions.** An image digest is as strong as today's SHA-256, and a tag is weaker. Rollback and offline use work until an image prune deletes the old copy.
- **Portainer.** Workers would appear outside the Juiced stack, and a stack redeploy would not remove them (inference).

## How others do it

| Project | Approach | Lesson |
| --- | --- | --- |
| [LocalAI](https://github.com/mudler/LocalAI/blob/master/docs/content/models/backends.md) | Backends ship as OCI images, chosen from a gallery fetched at runtime with optional signature checks. They run as processes. | Closest to Juiced, and it needs no socket. |
| [Docker Model Runner](https://docs.docker.com/ai/model-runner/) | On Linux, the runner and its engines share one container. On macOS and Windows, engines are sandboxed processes. | Docker itself does not use a container per engine. |
| [GPUStack](https://github.com/gpustack/gpustack) | Pulls engine images. Its worker example uses `--privileged`, host networking and the socket, and workers are Linux only. | Closest to this idea, built for dedicated GPU nodes. [Custom images](https://github.com/gpustack/gpustack/blob/main/docs/user-guide/inference-backend-management.md) must still match engine flags and checks. |
| [llama-swap](https://github.com/mostlygeek/llama-swap) | Can wrap `docker run` and `docker stop`. Its recommended image bundles the engines. | Containers are easy when nothing inspects the worker. |
| [Ollama](https://github.com/ollama/ollama/blob/main/docs/docker.mdx) | One image per GPU family, no socket | Simple, but engines update with the product. |
| [Harbor](https://github.com/av/harbor) | A CLI over Compose files | A host tool needs no socket in a network service. |

## Smallest experiment: recipes as data

This touches the recipe loader in `src/engines/memory.rs`, the existing update checker in `src/supervisor/engine_updates.rs`, a new signature check, and a publish step in `Nulifyer/engine-builds`.

1. Publish `model_recipes.json` with a revision number and a signature.
2. Fetch it with the engine update check, and keep the compiled copy as the fallback. That check runs only while the Engines list is open (`docs/guide/runtimes.md:31`), so it also needs a daily trigger.
3. Pass fetched arguments through the same checks as operator arguments, and show the revision in the launch view.

**Pass:** a changed recipe reaches a running service without a redeploy. A bad signature, older revision, unknown schema, refused flag or offline host leaves the last good recipes in use.

**Kill:** it avoids fewer than two of the next ten releases. If so, do not extend it to the build table.

The saving is modest. Recipes and the build table together would have avoided v0.11.23 and at most two of the 23 releases above. The upkeep is a signing key, a schema that older installs can read, and the fallback copy.

Signing should cover the engine index next. Update digests come from the same unsigned index that names the files (`src/engines/upstream.rs:218`), so they catch corruption but not a compromised repository.

## When to reopen containers

Reopen this if a wanted engine runs on mage only as an image and its layers cannot be installed as files. Try attach first: start the container in Portainer and proxy it. Build the broker only if that engine also has to load and unload on demand.

Containers would overturn the subprocess invariant (`AGENTS.md:94`), the engines-from-upstream and one-engine-mirror decisions, the rule that Docker permissions stay with the host (`juiced/PLATFORM-PLAN.md:219`) and the Barista socket exclusion (`juiced/BARISTA.md:113`). Recipes as data overturn nothing.

## Unknowns

- Container cold start, ROCm under rootless Docker, and fit probes in the official image are untested.
- The mage speed result and the unpacked image size come from the task brief. I did not repeat them.
- I counted tags, and some tags may never have been deployed.
