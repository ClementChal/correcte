#!/bin/bash
set -euo pipefail
if [[ $# -lt 2 || $# -gt 3 ]]; then
    echo "Usage: $0 TAG REPOSITORY [PUSH_EVENT_SHA]" >&2
    exit 2
fi
tag=$1
cd "$(realpath "$2")"
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]
sha=$(git rev-parse --verify "refs/tags/$tag^{commit}")
if [[ -n ${3:-} ]]; then
    [[ "$sha" == "$(git rev-parse --verify "$3^{commit}")" ]]
fi
git merge-base --is-ancestor "$sha" refs/remotes/origin/main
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
[[ "$tag" == "v$version" ]]
printf 'tag=%s\nsha=%s\nversion=%s\n' "$tag" "$sha" "$version"
