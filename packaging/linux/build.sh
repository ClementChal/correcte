#!/bin/sh
set -eu

if [ "$#" -ne 1 ]; then
    printf 'Usage: %s /path/to/llama.cpp\n' "$0" >&2
    exit 2
fi

engine_source=$(realpath "$1")
cd "$(dirname "$0")/../.."
project=$(pwd -P)
engine_revision=$(cat packaging/engine-revision.txt)
engine_path=/usr/lib/correcte/llama-server

if [ "$(uname -s):$(uname -m)" != Linux:x86_64 ]; then
    printf 'Build this distribution on Linux x86_64.\n' >&2
    exit 1
fi
if [ "$(git -C "$engine_source" rev-parse HEAD)" != "$engine_revision" ] ||
    [ -n "$(git -C "$engine_source" status --porcelain --untracked-files=no)" ]; then
    printf 'Use an unmodified llama.cpp checkout at %s.\n' "$engine_revision" >&2
    exit 1
fi

npm ci --prefix ui
npm run build --prefix ui

engine_build="$project/target/dist/linux-x86_64/llama"
cmake -S "$engine_source" -B "$engine_build" \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_BUILD_WITH_INSTALL_RPATH=ON \
    -DCMAKE_INSTALL_RPATH='$ORIGIN' -DBUILD_SHARED_LIBS=ON \
    -DGGML_NATIVE=OFF -DGGML_BACKEND_DL=ON -DGGML_CPU_ALL_VARIANTS=ON \
    -DGGML_VULKAN=ON -DGGML_CUDA=OFF -DGGML_HIP=OFF -DGGML_SYCL=OFF \
    -DLLAMA_OPENSSL=OFF -DLLAMA_BUILD_UI=OFF -DLLAMA_USE_PREBUILT_UI=OFF -DLLAMA_BUILD_APP=OFF \
    -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_EXAMPLES=OFF
cmake --build "$engine_build" --target llama-server
CORRECTE_PACKAGED_LLAMA_SERVER="$engine_path" cargo build --release --locked --target-dir "$project/target"
