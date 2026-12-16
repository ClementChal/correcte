#!/bin/bash
set -euo pipefail
project=$(cd "$(dirname "$0")/../.." && pwd -P)
cd "$project"
source_ref=${1:-HEAD}
source_sha=$(git rev-parse --verify --end-of-options "$source_ref^{commit}")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
git archive "$source_sha" | tar -x -C "$work"

# These workflow checks belong to the workflow revision, not the tagged app revision.
workflow_job=$(awk '/^  workflow-checks:/ { active=1; next } active && /^  [a-z]/ { exit } active { print }' .github/workflows/ci.yml)
if ! grep -Fq 'ref: ${{ github.workflow_sha }}' <<< "$workflow_job"; then
    printf 'workflow-checks must check out github.workflow_sha, independently of source_sha.\n' >&2
    exit 1
fi
if [[ -n ${ACTIONLINT:-} ]]; then
    "$ACTIONLINT" .github/workflows/*.yml
elif command -v actionlint >/dev/null; then
    actionlint .github/workflows/*.yml
else
    printf 'Actionlint unavailable: YAML validation not run. Set ACTIONLINT or install it in PATH.\n'
fi

# Check the actual entry-point scripts referenced by the app jobs against the older source tree.
{
    awk '
        /^  [a-z][a-z-]*:/ { job=$1 }
        job == "debian:" || job == "windows:" { print }
    ' .github/workflows/ci.yml
    cat .github/workflows/packages.yml
} | grep -oE 'packaging/[[:alnum:]_./-]+\.(sh|ps1)' | sort -u > "$work/entrypoints"
while IFS= read -r script; do
    if [[ ! -f "$work/$script" ]]; then
        printf 'Workflow references %s, absent from source commit %s\n' "$script" "$source_sha" >&2
        exit 1
    fi
done < "$work/entrypoints"
printf 'Source entry points verified at %s\n' "$source_sha"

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
bash packaging/tests/release-draft-smoke.sh
printf 'CI preflight passed. No application built and no GitHub write performed.\n'
