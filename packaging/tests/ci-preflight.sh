#!/bin/bash
set -euo pipefail
project=$(cd "$(dirname "$0")/../.." && pwd -P)
cd "$project"
source_ref=${1:-HEAD}
source_sha=$(git rev-parse --verify --end-of-options "$source_ref^{commit}")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
git archive "$source_sha" | tar -x -C "$work"

# Actionlint validates workflow structure; behavioral tests call scripts directly.
for tool in git jq python3 dpkg-deb sha256sum; do
    command -v "$tool" >/dev/null || { echo "Missing required tool: $tool" >&2; exit 1; }
done
lint=${ACTIONLINT:-actionlint}
command -v "$lint" >/dev/null || { echo "Actionlint is required; set ACTIONLINT or add it to PATH." >&2; exit 1; }
"$lint" .github/workflows/*.yml
if [[ "$source_ref" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    bash packaging/release/verify-tag.sh "$source_ref" "$project"
fi

python3 - "$work" "$source_ref" <<'PY'
import pathlib
import re
import sys
import tomllib

root = pathlib.Path(sys.argv[1])
manifest = tomllib.loads((root / "Cargo.toml").read_text())
lock = tomllib.loads((root / "Cargo.lock").read_text())
package = manifest["package"]
locked = next(p for p in lock["package"] if p["name"] == package["name"])
if package["version"] != locked["version"]:
    raise SystemExit("Cargo.toml and Cargo.lock versions differ")
tag = re.fullmatch(r"(?:refs/tags/)?v(\d+\.\d+\.\d+)", sys.argv[2])
if tag and tag.group(1) != package["version"]:
    raise SystemExit("Tag and Cargo version differ")
print(f"Cargo versions consistent: {package['version']}")
PY

find packaging -name '*.sh' -print0 | while IFS= read -r -d '' script; do bash -n "$script"; done
bash packaging/tests/release-scripts-smoke.sh
bash packaging/tests/release-draft-smoke.sh
printf 'CI preflight passed. No application built and no GitHub write performed.\n'
