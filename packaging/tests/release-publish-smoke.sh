#!/bin/bash
set -euo pipefail
project=$(cd "$(dirname "$0")/../.." && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/Correcte publish test.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
export GH_REPO=fixture/repository GH_TOKEN=fixture-token
export PUBLISH_TEST_WORK="$work"
sha=1111111111111111111111111111111111111111
deb=correcte_1.2.3-1_amd64.deb
installer=Correcte-Setup-1.2.3-x86_64.exe
mkdir -p "$work/debian/DEBIAN" "$work/packages"
printf 'Package: correcte\nVersion: 1.2.3-1\nArchitecture: amd64\nMaintainer: Fixture <fixture@example.invalid>\nDescription: Fixture\n' > "$work/debian/DEBIAN/control"
dpkg-deb --root-owner-group --build "$work/debian" "$work/fixture.deb" >/dev/null
# Only the external command is simulated. Validation and metadata use production scripts.
gh() {
    printf '%s\n' "$*" >> "$PUBLISH_TEST_WORK/calls"
    [[ "$*" == 'release create v1.2.3 correcte_1.2.3-1_amd64.deb Correcte-Setup-1.2.3-x86_64.exe SHA256SUMS build-info.txt --verify-tag --title Correcte 1.2.3 --generate-notes' ]] || return 2
    case "$PUBLISH_TEST_CASE" in existing|api-failure) return 1 ;; esac
}
export -f gh
cd "$work"
for scenario in fresh corrupt missing unqualified wrong-version wrong-commit existing api-failure; do
    export PUBLISH_TEST_CASE="$scenario"
    : > "$work/calls"
    cp "$work/fixture.deb" "$work/packages/$deb"
    printf 'installer fixture\n' > "$work/packages/$installer"
    bash "$project/packaging/release/record-packages.sh" "$work/packages" "$sha" "$sha" true
    case "$scenario" in
        corrupt) printf 'changed' >> "$work/packages/$installer" ;;
        missing) rm "$work/packages/$deb" ;;
        unqualified) sed -i 's/qualified=true/qualified=false/' "$work/packages/build-info.txt" ;;
        wrong-version) sed -i 's/version=1.2.3/version=1.2.4/' "$work/packages/build-info.txt" ;;
        wrong-commit) sed -i "s/commit=$sha/commit=different/" "$work/packages/build-info.txt" ;;
    esac
    if bash "$project/packaging/release/publish.sh" "$work/packages" v1.2.3 "$sha" > "$work/output" 2>&1; then
        [[ "$scenario" == fresh ]] || { cat "$work/output"; exit 1; }
    else
        [[ "$scenario" != fresh ]] || { cat "$work/output"; exit 1; }
    fi
    case "$scenario" in
        fresh|existing|api-failure) test "$(wc -l < "$work/calls")" -eq 1 ;;
        *) test ! -s "$work/calls" ;;
    esac
    printf 'Passed publication: %s\n' "$scenario"
done
