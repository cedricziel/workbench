#!/usr/bin/env bash
# Checks that <tag> may be released and prints the 40-hex commit it names.
# Fails unless the tag is vX.Y.Z, equals [workspace.package] version in
# Cargo.toml at that commit, and that commit is an ancestor of <main-ref>.
# For tags at or after v0.3.0 it also fails unless that commit carries
# docs/releases/<tag>.md (the release log) and, if the previous release is also
# at or after v0.3.0, that previous release's entry has a '## Live verification'
# section.
#
# Usage: scripts/release-check.sh <tag> [main-ref]   (default: origin/main)
set -euo pipefail

die() {
    printf 'release-check: error: %s\n' "$*" >&2
    exit 1
}

# The release log is docs/releases/<tag>.md: the hand-written notes, reviewed
# with the bump pull request. The generated sections can only carry a breaking
# change whose own commit marks it, so a release without this file can ship a
# client-visible change silently. Records start at v0.3.0; earlier tags predate
# the convention and are re-released, not cut.
release_log_since="0.3.0"

# 0 when $1 is at or after $2, both X.Y.Z without the leading v.
version_at_least() {
    awk -v a="$1" -v b="$2" 'BEGIN {
        split(a, x, "."); split(b, y, ".")
        for (i = 1; i <= 3; i++) {
            if (x[i] + 0 > y[i] + 0) exit 0
            if (x[i] + 0 < y[i] + 0) exit 1
        }
        exit 0
    }'
}

[ "$#" -ge 1 ] && [ "$#" -le 2 ] || die "usage: release-check.sh <tag> [main-ref]"
tag="$1"
main="${2:-origin/main}"

[[ "$tag" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] ||
    die "tag must be vX.Y.Z, got '$tag'"
commit="$(git rev-parse --verify --quiet "refs/tags/$tag^{commit}")" ||
    die "tag $tag does not exist in this checkout"

# Read at the tagged commit, not the working tree: a dispatch checks out main.
version="$(
    git show "$commit:Cargo.toml" |
        awk '/^\[workspace.package\]/{s=1;next} /^\[/{s=0} s&&/^version *=/{gsub(/[" ]/,"",$0); sub(/version=/,""); print; exit}'
)"
[ -n "$version" ] || die "cannot read [workspace.package] version from Cargo.toml at ${commit:0:7}"
[ "v$version" = "$tag" ] ||
    die "tag $tag does not match the workspace version $version at ${commit:0:7}"

git rev-parse --verify --quiet "$main^{commit}" >/dev/null ||
    die "$main is not in this checkout; fetch full history"
git merge-base --is-ancestor "$commit" "$main" ||
    die "$tag (${commit:0:7}) is not on $main; tag only merged commits"

if version_at_least "${tag#v}" "$release_log_since"; then
    notes="docs/releases/$tag.md"
    git cat-file -e "$commit:$notes" 2>/dev/null ||
        die "no $notes at ${commit:0:7}; the release log is docs/releases/<tag>.md and is written in the bump pull request (see docs/releasing.md)"
    previous="$(git describe --tags --abbrev=0 --match 'v[0-9]*' "$commit^" 2>/dev/null || true)"
    if [ -n "$previous" ] && version_at_least "${previous#v}" "$release_log_since"; then
        previous_notes="docs/releases/$previous.md"
        git cat-file -e "$commit:$previous_notes" 2>/dev/null ||
            die "the release log entry for $previous is missing: no $previous_notes at ${commit:0:7}"
        git show "$commit:$previous_notes" | grep -qx '## Live verification' ||
            die "the release log entry for $previous is incomplete: $previous_notes has no '## Live verification' section; complete it on main before cutting $tag (see docs/releasing.md)"
    fi
fi

printf '%s\n' "$commit"
