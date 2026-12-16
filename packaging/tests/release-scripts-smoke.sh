#!/bin/bash
set -euo pipefail
project=$(cd "$(dirname "$0")/../.." && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/Correcte scripts test.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
verify="$project/packaging/release/verify-tag.sh"
record="$project/packaging/release/record-packages.sh"
expect_failure() {
    if "$@" > "$work/failure.log" 2>&1; then
        printf 'Unexpected success: %s\n' "$*" >&2
        exit 1
    fi
}
commit_fixture() {
    git -C "$work/source" add Cargo.toml Cargo.lock
    git -C "$work/source" -c user.name=Fixture -c user.email=fixture@example.invalid \
        -c commit.gpgsign=false -c core.hooksPath=/dev/null commit -qm fixture
}

git init -qb main "$work/source"
git -C "$work/source" config tag.gpgsign false
printf '[package]\nname = "correcte"\nversion = "1.2.3"\n' > "$work/source/Cargo.toml"
printf 'version = 4\n[[package]]\nname = "correcte"\nversion = "1.2.3"\n' > "$work/source/Cargo.lock"
commit_fixture
sha=$(git -C "$work/source" rev-parse HEAD)
git -C "$work/source" update-ref refs/remotes/origin/main "$sha"
git -C "$work/source" -c user.name=Fixture -c user.email=fixture@example.invalid \
    -c tag.gpgsign=false tag -a v1.2.3 -m fixture
git -C "$work/source" tag v1.2.4

# Manifest verification must not depend on other application files or tooling.
test ! -e "$work/source/packaging/release/verify-tag.sh"
cd "$work"
bash "$verify" v1.2.3 "$work/source" "$sha" > outputs
grep -Fx "sha=$sha" outputs
grep -Fx 'version=1.2.3' outputs
expect_failure bash "$verify" v9.9.9 "$work/source"
expect_failure bash "$verify" v1.2.3-beta.1 "$work/source"
expect_failure bash "$verify" v1.2.4 "$work/source"
expect_failure bash "$verify" v1.2.3 "$work/source" 1111111111111111111111111111111111111111
git -C "$work/source" tag -d v1.2.3 >/dev/null
git -C "$work/source" tag v1.2.3
bash "$verify" v1.2.3 "$work/source" > outputs

sed -i 's/1.2.3/1.2.5/' "$work/source/Cargo.lock"
commit_fixture
git -C "$work/source" update-ref refs/remotes/origin/main HEAD
git -C "$work/source" tag v1.2.5
expect_failure bash "$verify" v1.2.5 "$work/source"
grep -q 'Cargo.toml and Cargo.lock versions differ' "$work/failure.log"
git -C "$work/source" checkout -q --orphan outside
sed -i 's/1.2.3/2.0.0/;s/1.2.5/2.0.0/' "$work/source/Cargo.toml" "$work/source/Cargo.lock"
commit_fixture
git -C "$work/source" tag v2.0.0
expect_failure bash "$verify" v2.0.0 "$work/source"
printf 'Passed: annotated/lightweight/invalid/mismatched/outside-main tags and manifest-only source\n'

mkdir -p "$work/debian/DEBIAN" "$work/packages"
printf 'Package: correcte\nVersion: 1.2.3-1\nArchitecture: amd64\nMaintainer: Fixture <fixture@example.invalid>\nDescription: Fixture\n' > "$work/debian/DEBIAN/control"
dpkg-deb --root-owner-group --build "$work/debian" "$work/packages/correcte_1.2.3-1_amd64.deb" >/dev/null
printf 'installer\n' > "$work/packages/Correcte-Setup-1.2.3-x86_64.exe"
bash "$record" "$work/packages" "$sha" "$sha" true
grep -Fx "commit=$sha" "$work/packages/build-info.txt"
(cd "$work/packages" && sha256sum --check SHA256SUMS)
bash "$record" "$work/packages" "$sha" "$sha" false
grep -Fx 'qualified=false' "$work/packages/build-info.txt"
expect_failure bash "$record" "$work/packages" "$sha" "$sha" yes
expect_failure bash "$record" "$work/packages" invalid "$sha" true
mv "$work/packages/Correcte-Setup-1.2.3-x86_64.exe" "$work/packages/Correcte-Setup-1.2.4-x86_64.exe"
expect_failure bash "$record" "$work/packages" "$sha" "$sha" true
cp "$work/packages/Correcte-Setup-1.2.4-x86_64.exe" "$work/packages/extra.exe"
expect_failure bash "$record" "$work/packages" "$sha" "$sha" true
rm "$work/packages/extra.exe" "$work/packages/Correcte-Setup-1.2.4-x86_64.exe"
expect_failure bash "$record" "$work/packages" "$sha" "$sha" true
printf 'Passed: real Debian metadata, explicit app SHA, checksums, qualification and invalid package sets\n'
