#!/bin/bash
# compare.sh <out dir> "<rounds>" "<efforts>": agent tasks, alternating models on mage; round 1 adds the tool suite
H=$(cd "$(dirname "$0")" && pwd); O=$1; mkdir -p "$O"
P="podman run --rm --network host --security-opt label=disable -v $H:/e:ro -v $O:/out -e JUICED=http://127.0.0.1:18400/v1 -e PYTHONDONTWRITEBYTECODE=1 docker.io/library/python:3.12-slim python3 /e/eval.py --model m --max-tokens 16384 --preamble 1000 --agent-turns 30"
INK='--mode raw --sampling {"temperature":1.0,"top_p":1.0,"top_k":0,"min_p":0.0}'
up() { case $1 in
 qwen) a="IMG=ghcr.io/ggml-org/llama.cpp:full-rocm-b13741 ~/bench/inkling/up.sh qwen -ub 1024 -c 131072"; X="--mode think";;
 inkling) a="IMG=ghcr.io/ggml-org/llama.cpp:full-vulkan-b13741 ~/bench/inkling/up.sh unsloth-UD-Q4_K_XL -c 131072 -ub 2048 -b 2048 -md /m/dspark-unsloth-Q8_0.gguf --spec-type draft-dspark -ngld 99 --spec-draft-n-max 2"; X="$INK";; esac
 ssh -n ubuntu@mage.homelab.nulteck.com "$a" | tail -n 16; }
for r in $2; do for m in qwen inkling; do up $m
  [ $r = 1 ] && $P $X --effort low --suites tools --out /out/$m-tools.json </dev/null
  for e in $3; do $P $X --effort $e --suites agent --out /out/$m-$e-$r.json </dev/null; done
done; done
echo ALL-ROUNDS-DONE
