#!/bin/bash
set -euo pipefail
project=$(cd "$(dirname "$0")/../.." && pwd -P)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
# Exercise the actual workflow block with a controlled GitHub API, without publishing.
awk '
    /name: Verify packages and update the draft/ { step = 1 }
    step && /^        run: \|/ { capture = 1; next }
    capture && NF && $0 !~ /^          / { exit }
    capture { sub(/^          /, ""); print }
' "$project/.github/workflows/release.yml" > "$work/run.sh"
test -s "$work/run.sh"
export TAG=v0.1.2 VERSION=0.1.2 TESTED_SHA=fixture GH_REPO=fixture/repository
export setup=Correcte-Setup-0.1.2-x86_64.exe deb=correcte_0.1.2-1_amd64.deb
export DRAFT_TEST_WORK="$work"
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
    printf 'debian fixture\n' > "$work/$deb"
    printf 'version=%s\ncommit=%s\nqualified=true\n' "$VERSION" "$TESTED_SHA" > "$work/build-info.txt"
    (cd "$work" && sha256sum -- "$deb" "$setup" > SHA256SUMS)
    case "$scenario" in
        corrupt) printf 'changed' >> "$work/$setup" ;;
        unqualified) sed -i 's/qualified=true/qualified=false/' "$work/build-info.txt" ;;
        wrong-version) sed -i 's/version=0.1.2/version=0.1.0/' "$work/build-info.txt" ;;
        wrong-commit) sed -i 's/commit=fixture/commit=different/' "$work/build-info.txt" ;;
        missing-file) rm "$work/$deb" ;;
    esac
    if (cd "$work" && bash -e -o pipefail run.sh) > "$work/output" 2>&1; then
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
