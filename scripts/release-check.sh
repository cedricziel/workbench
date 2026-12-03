#!/usr/bin/env bash
# Checks that <tag> may be released and prints the 40-hex commit it names.
# Fails unless the tag is vX.Y.Z, equals [workspace.package] version in
# Cargo.toml at that commit, and that commit is an ancestor of <main-ref>.
#
# Usage: scripts/release-check.sh <tag> [main-ref]   (default: origin/main)
set -euo pipefail

die() {
    printf 'release-check: error: %s\n' "$*" >&2
    exit 1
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

printf '%s\n' "$commit"
