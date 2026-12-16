#!/bin/bash
set -euo pipefail
if [[ $# != 4 ]]; then
    echo "Usage: $0 PACKAGE_DIRECTORY TAG VERSION TESTED_SHA" >&2
    exit 2
fi
cd "$(realpath "$1")"
TAG=$2 VERSION=$3 TESTED_SHA=$4
: "${GH_REPO:?Set GH_REPO}"
: "${GH_TOKEN:?Set GH_TOKEN}"
setup="Correcte-Setup-$VERSION-x86_64.exe"
deb="correcte_${VERSION}-1_amd64.deb"
grep -Fx "version=$VERSION" build-info.txt
grep -Fx "commit=$TESTED_SHA" build-info.txt
grep -Fx qualified=true build-info.txt
sha256sum -- "$deb" "$setup" | cmp - SHA256SUMS
ref=$(gh api "repos/$GH_REPO/git/ref/tags/$TAG")
type=$(jq -er .object.type <<< "$ref")
sha=$(jq -er .object.sha <<< "$ref")
while [[ "$type" == tag ]]; do
  ref=$(gh api "repos/$GH_REPO/git/tags/$sha")
  type=$(jq -er .object.type <<< "$ref")
  sha=$(jq -er .object.sha <<< "$ref")
done
[[ "$type" == commit && "$sha" == "$TESTED_SHA" ]]

releases() {
  gh api --paginate "repos/$GH_REPO/releases?per_page=100" |
    jq -sc --arg tag "$TAG" '[.[][] | select(.tag_name == $tag)]'
}
matches=$(releases)
if [[ "$(jq length <<< "$matches")" == 0 ]]; then
  # Use the creation response; a fresh draft may not appear in the list yet.
  created=$(gh api --method POST "repos/$GH_REPO/releases" \
    --raw-field "tag_name=$TAG" \
    --raw-field "name=Correcte $VERSION" --field draft=true --field body=@build-info.txt)
  matches=$(jq -c '[.]' <<< "$created")
fi
if [[ "$(jq length <<< "$matches")" != 1 ]]; then
  echo "Expected exactly one release for $TAG; found $(jq length <<< "$matches")." >&2
  exit 1
fi
if ! jq -e --arg tag "$TAG" '.[0] | .draft == true and .tag_name == $tag' <<< "$matches" >/dev/null; then
  echo "Refusing to modify $TAG: the release is published or its tag differs." >&2
  exit 1
fi
release_id=$(jq -er '.[0].id' <<< "$matches")
for asset in "$deb" "$setup" SHA256SUMS build-info.txt; do
  status=$(gh api "repos/$GH_REPO/releases/$release_id")
  jq -e --arg tag "$TAG" '.draft == true and .tag_name == $tag' <<< "$status" >/dev/null
  gh release upload "$TAG" "$asset" --clobber
done
