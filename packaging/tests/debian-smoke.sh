#!/bin/sh
set -eu

archive=$(realpath "${1:?Usage: debian-smoke.sh ARCHIVE [MODEL]}")
cd "$(dirname "$0")/../.."
mkdir -p target
work=$(mktemp -d "$PWD/target/debian-smoke.XXXXXX")
image="correcte-smoke:$(basename "$work" | tr '[:upper:]' '[:lower:]')"
trap 'docker image rm "$image" >/dev/null 2>&1 || true; rm -rf -- "$work"' EXIT
cp "$archive" "$work/correcte.deb"

docker build --tag "$image" "$work" -f - <<'DOCKERFILE'
FROM debian:13-slim
COPY correcte.deb /tmp/correcte.deb
RUN apt-get update && apt-get install -y --no-install-recommends \
    /tmp/correcte.deb xvfb xauth openbox x11-utils xdotool xclip procps \
    iproute2 fonts-dejavu-core \
    && useradd --create-home tester \
    && rm -rf /var/lib/apt/lists/* /tmp/correcte.deb
USER tester
DOCKERFILE

docker run --rm --network none "$image" sh -ec '
    version=$(dpkg-query -W -f="\${Version}" correcte)
    test "$(correcte --version)" = "correcte ${version%-1}"
    /usr/lib/correcte/llama-server --version
    dpkg-query -S /usr/lib/correcte/llama-server
'

if [ "$#" -gt 1 ]; then
    model=$(realpath "$2")
    . packaging/tests/model.env
    test "$(stat -c '%s' "$model")" = "$MODEL_BYTES"
    printf '%s  %s\n' "$MODEL_SHA256" "$model" | sha256sum --check
    python3 - <<'PY' > "$work/request.json"
import json
from pathlib import Path

print(json.dumps({
    "messages": [
        {"role": "system", "content": Path("src/correction/prompts/strict.en.md").read_text(encoding="utf-8")},
        {"role": "user", "content": "She have a dog."},
    ],
    "stream": False,
    "temperature": 0,
}))
PY
    docker run --rm --network none \
      --mount "type=bind,source=$model,target=/test-model.gguf,readonly" \
      --mount "type=bind,source=$PWD/packaging/tests,target=/tests,readonly" \
      --mount "type=bind,source=$work/request.json,target=/request.json,readonly" \
      "$image" /tests/engine-smoke.sh
    docker run --rm --init --network none \
      --mount "type=bind,source=$model,target=/test-model.gguf,readonly" \
      --mount "type=bind,source=$PWD/packaging/tests,target=/tests,readonly" \
      "$image" xvfb-run -a /tests/container-smoke.sh
fi
