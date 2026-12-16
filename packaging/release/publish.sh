#!/bin/bash
set -euo pipefail
if [[ $# != 3 ]]; then
    echo "Usage: $0 PACKAGE_DIRECTORY TAG SOURCE_SHA" >&2
    exit 2
fi
cd "$(realpath "$1")"
tag=$2 source_sha=$3
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Expected vMAJOR.MINOR.PATCH." >&2; exit 1; }
version=${tag#v}
deb="correcte_${version}-1_amd64.deb"
installer="Correcte-Setup-${version}-x86_64.exe"
grep -Fx "version=$version" build-info.txt
grep -Fx "commit=$source_sha" build-info.txt
grep -Fx qualified=true build-info.txt
sha256sum -- "$deb" "$installer" | cmp - SHA256SUMS
: "${GH_REPO:?Set GH_REPO to owner/repository}"
: "${GH_TOKEN:?Set GH_TOKEN to the release token}"
# Create once: no update, overwrite, tag creation, or draft lifecycle to maintain.
gh release create "$tag" "$deb" "$installer" SHA256SUMS build-info.txt \
    --verify-tag --title "Correcte $version" --generate-notes
