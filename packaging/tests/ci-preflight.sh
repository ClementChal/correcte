#!/bin/bash
set -euo pipefail
project=$(cd "$(dirname "$0")/../.." && pwd -P)
cd "$project"
tag=${1:-}

# Actionlint validates workflow structure; behavioral tests call scripts directly.
for tool in git python3 dpkg-deb sha256sum; do
    command -v "$tool" >/dev/null || { echo "Missing required tool: $tool" >&2; exit 1; }
done
lint=${ACTIONLINT:-actionlint}
command -v "$lint" >/dev/null || { echo "Actionlint is required; set ACTIONLINT or add it to PATH." >&2; exit 1; }
"$lint" .github/workflows/*.yml
if [[ -n "$tag" ]]; then
    bash packaging/release/verify-tag.sh "$tag" "$project" HEAD
fi

python3 - <<'PY'
import pathlib
import tomllib

root = pathlib.Path.cwd()
manifest = tomllib.loads((root / "Cargo.toml").read_text())
lock = tomllib.loads((root / "Cargo.lock").read_text())
package = manifest["package"]
locked = next(p for p in lock["package"] if p["name"] == package["name"])
if package["version"] != locked["version"]:
    raise SystemExit("Cargo.toml and Cargo.lock versions differ")
print(f"Cargo versions consistent: {package['version']}")
PY

find packaging -name '*.sh' -print0 | while IFS= read -r -d '' script; do bash -n "$script"; done
bash packaging/tests/release-scripts-smoke.sh
bash packaging/tests/release-publish-smoke.sh
printf 'CI preflight passed. No application built and no GitHub write performed.\n'
