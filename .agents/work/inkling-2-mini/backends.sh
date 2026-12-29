#!/bin/bash
# lines on stdin: <rocm|vulkan> <gguf name> <llama-server args>; prints speed.py and depth.py rows for each
while read -r b m a; do [ -z "$m" ] && continue
  ssh -n ubuntu@mage.homelab.nulteck.com "IMG=ghcr.io/ggml-org/llama.cpp:full-$b-b13741 ~/bench/inkling/up.sh $m $a" | tail -n 16
  [ "${PIPESTATUS[0]}" = 0 ] || continue
  python3 speed.py "$b $m $a" "$([ $m = qwen ] && echo qwen || echo inkling)" "$CODE"; python3 depth.py "$b $m $a" "$LONG"
done
