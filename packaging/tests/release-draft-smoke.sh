#!/bin/bash
set -euo pipefail
project=$(cd "$(dirname "$0")/../.." && pwd -P)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
# Exercise the actual workflow block with a controlled GitHub API, without publishing.
awk '
    /^          releases\(\)/ { capture = 1 }
    capture && NF && $0 !~ /^          / { exit }
    capture { sub(/^          /, ""); print }
' "$project/.github/workflows/release.yml" > "$work/run.sh"
test -s "$work/run.sh"
export TAG=v0.1.2 VERSION=0.1.2 TESTED_SHA=fixture GH_REPO=fixture/repository
export DRAFT_TEST_WORK="$work"
function release_json() {
    jq -nc --arg tag "$1" --argjson draft "$2" '{id:42, tag_name:$tag, draft:$draft}'
}
function gh() {
    printf '%s\n' "$*" >> "$DRAFT_TEST_WORK/calls"
    if [[ "$*" == "api --paginate "* ]]; then
        case "$DRAFT_TEST_CASE" in
            existing|published) release_json "$TAG" "$([[ $DRAFT_TEST_CASE == existing ]] && echo true || echo false)" | jq -sc '.' ;;
            ambiguous) release_json "$TAG" true | jq -sc '.[0] | [., .]' ;;
            *) printf '[]\n' ;;
        esac
    elif [[ "$*" == "api --method POST repos/$GH_REPO/releases "* ]]; then
        [[ "$*" == *'--field draft=true --field body=@build-info.txt'* ]]
        if [[ $DRAFT_TEST_CASE == wrong-tag ]]; then release_json other-tag true
        else release_json "$TAG" true; fi
    elif [[ "$*" == "api repos/$GH_REPO/releases/42" ]]; then
        release_json "$TAG" "$([[ $DRAFT_TEST_CASE == published-during-upload ]] && echo false || echo true)"
    elif [[ "$*" == "release upload $TAG "* ]]; then
        :
    elif [[ "$*" == "release create "* ]]; then
        # Former implementation: creation succeeds, but a second list stays stale.
        printf 'https://github.com/fixture/repository/releases/tag/untagged-fixture\n'
    else
        printf 'Unexpected gh invocation: %s\n' "$*" >&2
        return 1
    fi
}
export -f gh release_json
for scenario in fresh existing published ambiguous wrong-tag published-during-upload; do
    export DRAFT_TEST_CASE="$scenario"
    : > "$work/calls"
    if bash -e -o pipefail "$work/run.sh" > "$work/output" 2>&1; then
        [[ $scenario == fresh || $scenario == existing ]]
        test "$(grep -c '^release upload ' "$work/calls")" = 4
        test "$(grep -c '^api --paginate ' "$work/calls")" = 1
    else
        if [[ $scenario == fresh || $scenario == existing ]]; then cat "$work/output"; exit 1; fi
        if grep -q '^release upload ' "$work/calls"; then cat "$work/calls"; exit 1; fi
    fi
    printf 'Passed: %s\n' "$scenario"
done
