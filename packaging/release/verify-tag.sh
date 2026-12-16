#!/bin/bash
set -euo pipefail
if [[ $# -lt 2 || $# -gt 3 ]]; then
    echo "Usage: $0 TAG REPOSITORY [EXPECTED_COMMIT]" >&2
    exit 2
fi
tag=$1
cd "$(realpath "$2")"
fail() { echo "$*" >&2; exit 1; }
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "Expected vMAJOR.MINOR.PATCH; got $tag."
sha=$(git rev-parse --verify "refs/tags/$tag^{commit}") || fail "Tag $tag does not exist locally."
if [[ -n ${3:-} ]]; then
    [[ "$sha" == "$(git rev-parse --verify "$3^{commit}")" ]] || fail "Tag $tag does not identify the checked commit."
fi
git merge-base --is-ancestor "$sha" refs/remotes/origin/main || fail "Tag $tag must identify a commit in origin/main."
version=$(python3 - "$sha" <<'PY'
import subprocess
import sys
import tomllib

def read_toml(name: str) -> dict:
    return tomllib.loads(subprocess.check_output(["git", "show", f"{sys.argv[1]}:{name}"], text=True))

package = read_toml("Cargo.toml")["package"]
locked = next(p for p in read_toml("Cargo.lock")["package"] if p["name"] == package["name"])
if locked["version"] != package["version"]:
    raise SystemExit("Cargo.toml and Cargo.lock versions differ")
print(package["version"])
PY
)
[[ "$tag" == "v$version" ]] || fail "Tag $tag differs from Cargo version $version."
printf 'tag=%s\nsha=%s\nversion=%s\n' "$tag" "$sha" "$version"
