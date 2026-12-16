#!/bin/bash
set -euo pipefail
project=$(cd "$(dirname "$0")/../.." && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/Correcte release test.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
# Exercise the production script with a controlled GitHub API, without publishing.
export TAG=v0.1.2 VERSION=0.1.2 TESTED_SHA=1111111111111111111111111111111111111111 GH_REPO=fixture/repository GH_TOKEN=fixture-token
export setup=Correcte-Setup-0.1.2-x86_64.exe deb=correcte_0.1.2-1_amd64.deb
export DRAFT_TEST_WORK="$work"
mkdir -p "$work/debian/DEBIAN"
printf 'Package: correcte\nVersion: 0.1.2-1\nArchitecture: amd64\nMaintainer: Fixture <fixture@example.invalid>\nDescription: Release test fixture\n' > "$work/debian/DEBIAN/control"
dpkg-deb --root-owner-group --build "$work/debian" "$work/fixture.deb" >/dev/null
function release_json() {
    jq -nc --arg tag "$1" --argjson draft "$2" '{id:42, tag_name:$tag, draft:$draft}'
}
function gh() {
    printf '%s\n' "$*" >> "$DRAFT_TEST_WORK/calls"
    if [[ "$*" == "api repos/$GH_REPO/git/ref/tags/$TAG" ]]; then
        if [[ $DRAFT_TEST_CASE == lightweight ]]; then
            jq -nc --arg sha "$TESTED_SHA" '{object:{type:"commit",sha:$sha}}'
        else printf '{"object":{"type":"tag","sha":"annotation"}}\n'; fi
    elif [[ "$*" == "api repos/$GH_REPO/git/tags/annotation" ]]; then
        if [[ $DRAFT_TEST_CASE == moved-tag ]]; then
            printf '{"object":{"type":"commit","sha":"different"}}\n'
        else jq -nc --arg sha "$TESTED_SHA" '{object:{type:"commit",sha:$sha}}'; fi
    elif [[ "$*" == "api --paginate "* ]]; then
        if [[ $DRAFT_TEST_CASE == api-failure ]]; then return 1; fi
        case "$DRAFT_TEST_CASE" in
            existing|published) release_json "$TAG" "$([[ $DRAFT_TEST_CASE == existing ]] && echo true || echo false)" | jq -sc '.' ;;
            ambiguous) release_json "$TAG" true | jq -sc '.[0] | [., .]' ;;
            paginated) printf '[]\n'; release_json "$TAG" true | jq -sc '.' ;;
            *) printf '[]\n' ;;
        esac
    elif [[ "$*" == "api --method POST repos/$GH_REPO/releases "* ]]; then
        [[ "$*" == *'--field draft=true --field body=@build-info.txt'* ]]
        if [[ $DRAFT_TEST_CASE == wrong-tag ]]; then release_json other-tag true
        else release_json "$TAG" true; fi
    elif [[ "$*" == "api repos/$GH_REPO/releases/42" ]]; then
        release_json "$TAG" "$([[ $DRAFT_TEST_CASE == published-during-upload ]] && echo false || echo true)"
    elif [[ "$*" == "release upload $TAG "* ]]; then
        test -f "$4"
        if [[ $DRAFT_TEST_CASE == upload-failure ]]; then return 1; fi
    elif [[ "$*" == "release create "* ]]; then
        # Former implementation: creation succeeds, but a second list stays stale.
        printf 'https://github.com/fixture/repository/releases/tag/untagged-fixture\n'
    else
        printf 'Unexpected gh invocation: %s\n' "$*" >&2
        return 1
    fi
}
export -f gh release_json
for scenario in fresh existing lightweight paginated published ambiguous wrong-tag published-during-upload moved-tag corrupt unqualified wrong-version wrong-commit missing-file api-failure upload-failure; do
    export DRAFT_TEST_CASE="$scenario"
    : > "$work/calls"
    printf 'installer fixture\n' > "$work/$setup"
    cp "$work/fixture.deb" "$work/$deb"
    # Keep fixtures outside the package directory consumed by production scripts.
    mkdir -p "$work/packages"
    mv "$work/$deb" "$work/$setup" "$work/packages/"
    bash "$project/packaging/release/record-packages.sh" "$work/packages" "$TESTED_SHA" 2222222222222222222222222222222222222222 true
    case "$scenario" in
        corrupt) printf 'changed' >> "$work/packages/$setup" ;;
        unqualified) sed -i 's/qualified=true/qualified=false/' "$work/packages/build-info.txt" ;;
        wrong-version) sed -i 's/version=0.1.2/version=0.1.0/' "$work/packages/build-info.txt" ;;
        wrong-commit) sed -i "s/commit=$TESTED_SHA/commit=different/" "$work/packages/build-info.txt" ;;
        missing-file) rm "$work/packages/$deb" ;;
    esac
    if bash "$project/packaging/release/prepare-draft.sh" "$work/packages" "$TAG" "$VERSION" "$TESTED_SHA" > "$work/output" 2>&1; then
        [[ $scenario == fresh || $scenario == existing || $scenario == lightweight || $scenario == paginated ]]
        test "$(grep -c '^release upload ' "$work/calls")" = 4
        test "$(grep -c '^api --paginate ' "$work/calls")" = 1
    else
        if [[ $scenario == fresh || $scenario == existing || $scenario == lightweight || $scenario == paginated ]]; then cat "$work/output"; exit 1; fi
        if [[ $scenario == upload-failure ]]; then
            test "$(grep -c '^release upload ' "$work/calls")" = 1
        elif grep -q '^release upload ' "$work/calls"; then cat "$work/calls"; exit 1; fi
        case "$scenario" in
            corrupt|unqualified|wrong-version|wrong-commit|missing-file|moved-tag|published|ambiguous|api-failure)
                if grep -q '^api --method POST ' "$work/calls"; then cat "$work/calls"; exit 1; fi ;;
        esac
    fi
    printf 'Passed: %s\n' "$scenario"
done
