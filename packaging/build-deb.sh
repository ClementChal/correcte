#!/bin/sh
set -eu

if [ "$#" -ne 1 ]; then
    printf 'Usage: %s /path/to/llama.cpp\n' "$0" >&2
    exit 2
fi
engine_source=$(realpath "$1")
cd "$(dirname "$0")/.."
if [ "$(dpkg --print-architecture)" != amd64 ] ||
    ! ( . /etc/os-release && test "$ID:$VERSION_ID" = debian:13 ); then
    printf 'Build this package on Debian 13 amd64.\n' >&2
    exit 1
fi
packaging/linux/build.sh "$engine_source"
packaging/linux/stage.sh "$engine_source"
packaging/linux/debian/package.sh target/dist/linux-x86_64/stage target/debian
