#!/bin/bash
# Tests the engine builds a plan from scripts/engine-pins.ts moved to, against the finished image:
#   JUICED_IMAGE=... engine-test.sh plan.json
# Every new archive must match its digest and need no library its predecessor did not. Every build a
# host without a GPU can use is then installed through Juiced and answers a real request.
set -euo pipefail

plan=$(realpath "$1")
image=${JUICED_IMAGE:-localhost/juiced-rewrite:dev}
engine=${CONTAINER_ENGINE:-podman}
port=${ENGINE_TEST_PORT:-13398}
name="juiced-engines-$$"
key="engine-test-$$"
base="http://127.0.0.1:$port/v1"
work=$(mktemp -d "${ENGINE_TEST_DIR:-${TMPDIR:-/tmp}}/juiced-engines.XXXXXX")

cleanup() {
    status=$?
    [ "$status" = 0 ] || "$engine" logs --tail 60 "$name" >&2 2>&1 || true
    "$engine" rm -f "$name" >/dev/null 2>&1 || true
    "$engine" volume rm -f "$name" >/dev/null 2>&1 || true
    rm -rf "$work"
    exit "$status"
}
trap cleanup EXIT INT TERM
step() { printf '== %s\n' "$*"; }
fail() { printf 'FAIL: %s\n' "$*" >&2; exit 1; }
api() { curl -fsS --max-time "${wait:-60}" -H "Authorization: Bearer $key" -H 'content-type: application/json' "$@"; }

# Prints what the loader cannot find for any binary in the archive at $1: libraries, and symbol
# versions such as GLIBC_2.43 that the image's own libraries are too old for.
missing() {
    "$engine" run --rm --network none --security-opt label=disable -v "$1:/archive:ro" --entrypoint /bin/bash "$image" -euo pipefail -c '
        mkdir /tmp/engine && tar -xf /archive -C /tmp/engine --no-same-owner
        find /tmp/engine -type f \( -perm /111 -o -name "*.so*" \) >/tmp/binaries && [ -s /tmp/binaries ]
        LD_LIBRARY_PATH=$(find /tmp/engine -name "*.so*" -printf "%h\n" | sort -u | paste -sd:) && export LD_LIBRARY_PATH
        while read -r file; do ldd "$file" 2>&1 || true; done </tmp/binaries \
            | sed -nE "s/^\s*(\S+) => not found.*/\1/p; s/.*version .([^ ]+). not found.*/\1/p" | sort -u'
}

archive() {
    dir="$work/$1"; mkdir "$dir"
    IFS=$'\t' read -r repository from to old new digest < <(jq -r --argjson i "$1" '[.changes[] | . as $c | .assets[] | [$c.repository, $c.from, $c.to, .old.name, .new.name, .new.digest]][$i] | @tsv' "$plan")
    url=https://github.com/$repository/releases/download
    curl -fsSL --retry 5 --retry-delay 10 --retry-all-errors -o "$dir/archive" "$url/$from/$old"
    missing "$dir/archive" >"$dir/before"
    curl -fsSL --retry 5 --retry-delay 10 --retry-all-errors -o "$dir/archive" "$url/$to/$new"
    echo "${digest#sha256:}  $dir/archive" | sha256sum --check --quiet
    missing "$dir/archive" >"$dir/after"
    rm "$dir/archive"
    added=$(comm -13 "$dir/before" "$dir/after" | paste -sd' ')
    [ -z "$added" ] || { echo "$new needs what is not there: $added" >&2; return 1; }
    echo "$new: digest matches; left to the host as before: $(paste -sd' ' "$dir/after")"
}

count=$(jq '[.changes[].assets[]] | length' "$plan")
step "check $count archives"
export -f archive missing; export work plan engine image
seq 0 $((count - 1)) | xargs -P "${ENGINE_TEST_JOBS:-3}" -I{} bash -euo pipefail -c 'archive {}' || fail "an archive check failed"

step "start $image"
"$engine" volume create "$name" >/dev/null
"$engine" run -d --name "$name" -p "127.0.0.1:$port:8080" -v "$name:/data" -e LEMONADE_ADMIN_API_KEY="$key" \
    -e JUICED_ENGINE_UPDATES=manual "$image" >/dev/null
for i in $(seq 60); do api -o /dev/null "$base/health" 2>/dev/null && break; [ "$i" -lt 60 ] || fail "health did not respond"; sleep 1; done

pull() { wait=900 api -X POST "$base/pull" -d "{\"model_name\":\"user.$1\",\"checkpoint\":\"$2\",\"recipe\":\"$3\"}" | jq -e '.status == "success"' >/dev/null || fail "$1 did not download"; }
listing=$(api "$base/juiced/engines")
rows=$(jq -r --slurpfile plan "$plan" '[$plan[0].changes[].to] as $tags | .installable[] | select(.availability == "available" and .unresolved == null) | select(.build.tag as $tag | $tags | index($tag)) | [.engine, .backend, .build.tag] | @tsv' <<<"$listing")
installed=""
while IFS=$'\t' read -r build backend tag; do
    [ -n "$build" ] || continue
    step "install $build $backend $tag"
    generation=$(api "$base/juiced/engines" | jq .generation)
    job=$(api -X POST "$base/juiced/engines/install" -d "{\"engine\":\"$build\",\"backend\":\"$backend\",\"expected_generation\":$generation}" | jq -r .job.id)
    for i in $(seq 300); do
        state=$(api "$base/juiced/engines" | jq -c --arg id "$job" '.jobs[] | select(.id == $id) | {state, error, tag}')
        case "$state" in *'"complete"'*) break ;; *'"failed"'*) fail "$state" ;; esac
        [ "$i" -lt 300 ] || fail "$build did not install in time"; sleep 1
    done
    [ "$(jq -r .tag <<<"$state")" = "$tag" ] || fail "installed $state, expected $tag"
    installed="$installed $build"
done <<<"$rows"
# These engines have a CPU build, so a plan that moves one must have installed it.
while read -r mirror build; do
    if jq -e --arg mirror "$mirror" 'any(.changes[]; .engine == $mirror)' "$plan" >/dev/null; then
        [[ " $installed " == *" $build "* ]] || fail "$mirror moved but its CPU build was not installed"
    fi
done <<'ENGINES'
llama.cpp llama.cpp
ik_llama.cpp ik_llama.cpp
whisper.cpp whisper.cpp
stable-diffusion.cpp sd.cpp
mistral.rs mistralrs
ort-server onnxruntime
kokoros kokoros
parakeet.cpp parakeet.cpp
moonshine-server moonshine
ENGINES

answered=""
ask() {
    reply=$(wait=300 api "$base/chat/completions" -d "{\"model\":\"$1\",\"temperature\":0,\"max_tokens\":32,\"messages\":[{\"role\":\"user\",\"content\":\"What is the capital of France?\"}]}" | jq -r '.choices[0].message.content')
    echo "$reply"; grep -qi paris <<<"$reply" || fail "wrong answer"
}
chat_model=bartowski/SmolLM2-135M-Instruct-GGUF:Q4_K_M
for build in $installed; do
    case "$build" in
    llama.cpp)
        step "chat with llama.cpp"
        pull chat "$chat_model" llamacpp
        ask chat ;;
    ik_llama.cpp)
        step "chat with ik_llama.cpp"
        # Without llama.cpp installed the pull only fetches the weights and reports an error.
        api -X POST "$base/pull" -o /dev/null -d "{\"model_name\":\"user.chat\",\"checkpoint\":\"$chat_model\",\"recipe\":\"llamacpp\"}" || true
        artifact=$(api "$base/juiced/artifacts" | jq -r '[.jobs[] | select(.state == "complete" and (.source_url | contains("SmolLM2-135M")))][0].artifact // empty')
        [ -n "$artifact" ] || fail "the ik_llama.cpp test model did not download"
        api -X POST "$base/juiced/models/add" -o /dev/null -d "{\"artifact\":\"$artifact\",\"id\":\"chat-ik\",\"engine\":\"ik_llama.cpp\",\"policy\":\"on-demand\"}" || fail "ik_llama.cpp did not take the model"
        ask chat-ik ;;
    whisper.cpp)
        step "transcribe with whisper.cpp"
        pull speech ggerganov/whisper.cpp:ggml-tiny.bin whispercpp
        curl -fsSL --retry 5 --retry-delay 10 --retry-all-errors -o "$work/speech.wav" https://github.com/ggml-org/whisper.cpp/raw/v1.9.6/samples/jfk.wav
        reply=$(curl -fsS --max-time 300 -H "Authorization: Bearer $key" "$base/audio/transcriptions" -F model=speech -F "file=@$work/speech.wav" | jq -r .text)
        echo "$reply"; grep -qi 'your country' <<<"$reply" || fail "wrong transcript" ;;
    sd.cpp)
        step "draw with stable-diffusion.cpp"
        pull image Green-Sky/SD-Turbo-GGUF:sd_turbo-f16-q8_0.gguf sd-cpp
        wait=900 api "$base/images/generations" -d '{"model":"image","prompt":"a red apple on a table","size":"256x256","steps":1,"cfg_scale":1,"response_format":"b64_json"}' | jq -r '.data[0].b64_json' | base64 -d >"$work/image.png"
        kind=$(file -b "$work/image.png")
        echo "$kind"; [[ "$kind" == "PNG image data, 256 x 256"* ]] || fail "no image"
        [ "$(stat -c %s "$work/image.png")" -gt 20000 ] || fail "the image is blank" ;;
    *) echo "$build installed; no request test for it"; continue ;;
    esac
    answered="$answered $build"
done
{
    echo "Tested before this release:"
    echo
    [ "$count" = 0 ] || echo "- $count updated archives: digest, and no library or symbol version newly missing."
    locked=$(jq -r '[.changes[] | select(.repository == "") | .engine] | join(", ")' "$plan")
    [ -z "$locked" ] || echo "- Python packages resolve and are pinned by hash, but were not installed: $locked."
    echo "- Installed through Juiced on a CPU:${installed:- none}."
    echo "- Answered a real request on a CPU:${answered:- none}."
    echo "- No GPU or NPU build ran on its device."
} | tee "${ENGINE_TEST_REPORT:-/dev/null}"
echo PASS
