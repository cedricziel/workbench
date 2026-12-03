#!/usr/bin/env bash
# Prints Markdown release notes for <tag> from the conventional commit
# subjects since the previous v* tag, or since the first commit when there is
# none. Merge commits are skipped; the commits they merge carry the subjects.
# If docs/releases/<tag>.md exists in the working tree, its text is printed
# between the first line and the generated sections.
#
# Usage: scripts/release-notes.sh <tag>
set -euo pipefail

die() {
    printf 'release-notes: error: %s\n' "$*" >&2
    exit 1
}

[ "$#" -eq 1 ] || die "usage: release-notes.sh <tag>"
tag="$1"
commit="$(git rev-parse --verify --quiet "refs/tags/$tag^{commit}")" ||
    die "tag $tag does not exist"

previous="$(git describe --tags --abbrev=0 --match 'v[0-9]*' "$commit^" 2>/dev/null || true)"
if [ -n "$previous" ]; then
    range="$previous..$commit"
    intro="Changes since $previous."
else
    range="$commit"
    intro="First release: every change up to ${commit:0:7}."
fi

breaking_shas="$(git log --no-merges -E --grep='^BREAKING[ -]CHANGE:' --format=%H "$range")"

breaking=()
features=()
fixes=()
performance=()
reverts=()
other=()
maintenance=0
re='^([a-z]+)(\(([^)]+)\))?(!)?: (.+)$'
while IFS=$'\t' read -r sha subject; do
    if [[ "$subject" =~ $re ]]; then
        type="${BASH_REMATCH[1]}"
        scope="${BASH_REMATCH[3]}"
        bang="${BASH_REMATCH[4]}"
        text="${BASH_REMATCH[5]}"
    else
        type="" scope="" bang="" text="$subject"
    fi
    line="- ${scope:+**$scope:** }$text (${sha:0:7})"
    if [ -n "$bang" ] || printf '%s\n' "$breaking_shas" | grep -qxF "$sha"; then
        breaking+=("$line")
        continue
    fi
    case "$type" in
        feat) features+=("$line") ;;
        fix) fixes+=("$line") ;;
        perf) performance+=("$line") ;;
        revert) reverts+=("$line") ;;
        build | chore | ci | docs | refactor | style | test) maintenance=$((maintenance + 1)) ;;
        *) other+=("$line") ;;
    esac
done < <(git log --no-merges --format='%H%x09%s' "$range")

section() {
    local title="$1"
    shift
    [ "$#" -gt 0 ] || return 0
    printf '\n### %s\n\n' "$title"
    printf '%s\n' "$@"
}

printf '%s\n' "$intro"
hand_written="docs/releases/$tag.md"
if [ -f "$hand_written" ]; then
    printf '\n%s\n' "$(cat "$hand_written")"
fi
section "Breaking changes" ${breaking[@]+"${breaking[@]}"}
section "Features" ${features[@]+"${features[@]}"}
section "Fixes" ${fixes[@]+"${fixes[@]}"}
section "Performance" ${performance[@]+"${performance[@]}"}
section "Reverts" ${reverts[@]+"${reverts[@]}"}
section "Other changes" ${other[@]+"${other[@]}"}
if [ "$maintenance" -gt 0 ]; then
    printf '\n%d maintenance commits (build, chore, ci, docs, refactor, style, test) are not listed.\n' "$maintenance"
fi
