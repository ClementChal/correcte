#!/bin/sh
set -eu
root=$(mktemp -d)
trap 'kill "${engine_pid:-}" 2>/dev/null || true; tail -12 "$root/engine.log"; rm -rf "$root"' EXIT
socket="$root/llama.sock"
"${ENGINE_PATH:-/usr/lib/correcte/llama-server}" --host "$socket" --model "${MODEL_PATH:-/test-model.gguf}" \
    --offline --device none --n-gpu-layers 0 --ctx-size 4096 --parallel 1 --no-webui > "$root/engine.log" 2>&1 &
engine_pid=$!
for attempt in $(seq 1 100); do
    if curl --silent --fail --unix-socket "$socket" http://localhost/health; then break; fi
    kill -0 "$engine_pid" || { cat "$root/engine.log"; exit 1; }
    sleep 0.3
done
if grep -q 'libggml-vulkan' "/proc/$engine_pid/maps"; then
    printf 'CPU qualification must not load the Vulkan backend.\n' >&2
    exit 1
fi
result=$(curl --silent --show-error --fail --max-time 120 --unix-socket "$socket" \
    http://localhost/v1/chat/completions -H 'Content-Type: application/json' --data-binary "@${REQUEST_JSON:-/request.json}")
printf '\n%s\n' "$result" | grep -F '"content":"She has a dog."'
