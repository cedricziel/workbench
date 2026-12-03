#!/usr/bin/env bash
# Points <repository>:<to-tag> at the exact manifest <repository>:<from-tag>
# serves, without pulling or rebuilding, and prints its digest. The manifest
# bytes are copied unchanged, so both tags share one digest, for a single
# image manifest and for an index alike.
#
# Fails if <from-tag> is missing, or if <to-tag> already names another
# digest: a release tag never moves. If <to-tag> already names this digest,
# it succeeds without writing.
#
# Usage: scripts/registry-retag.sh <owner>/<repo> <from-tag> <to-tag>
#
# Required:
#   REGISTRY        registry host, e.g. code.58lab.org
#   REGISTRY_USER   registry user (basic auth)
#   REGISTRY_TOKEN  token with write:package (basic auth), never printed
#
# Optional:
#   REGISTRY_SCHEME  default: https
set -euo pipefail

die() {
    printf 'registry-retag: error: %s\n' "$*" >&2
    exit 1
}

[ "$#" -eq 3 ] || die "usage: registry-retag.sh <repository> <from-tag> <to-tag>"
repository="$1"
from="$2"
to="$3"
[ -n "${REGISTRY:-}" ] || die "set REGISTRY"
[ -n "${REGISTRY_USER:-}" ] || die "set REGISTRY_USER"
[ -n "${REGISTRY_TOKEN:-}" ] || die "set REGISTRY_TOKEN"

manifests="${REGISTRY_SCHEME:-https}://$REGISTRY/v2/$repository/manifests"
media_types="application/vnd.oci.image.index.v1+json
application/vnd.oci.image.manifest.v1+json
application/vnd.docker.distribution.manifest.list.v2+json
application/vnd.docker.distribution.manifest.v2+json"
accept="$(printf '%s' "$media_types" | tr '\n' ',')"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# The credentials go to curl on stdin, so they never reach a command line.
registry() {
    printf 'user = "%s:%s"\n' "$REGISTRY_USER" "$REGISTRY_TOKEN" |
        curl --silent --show-error --max-time 60 --config - \
            --dump-header "$work/headers" --write-out '%{http_code}' "$@"
}

header() {
    tr -d '\r' <"$work/headers" |
        awk -v name="$1:" 'tolower($1) == name { v = $2; sub(/;.*/, "", v); print v }' |
        tail -n 1
}

sha256_of() {
    if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi |
        awk '{ print "sha256:" $1 }'
}

# 1. Read the source manifest exactly as stored.
status="$(registry --header "Accept: $accept" --output "$work/manifest" "$manifests/$from")" ||
    die "cannot reach $REGISTRY"
case "$status" in
    200) ;;
    404) die "$repository:$from not found in $REGISTRY" ;;
    *) die "registry answered HTTP $status for $repository:$from" ;;
esac
content_type="$(header content-type)"
digest="$(header docker-content-digest)"
printf '%s\n' "$media_types" | grep -qxF -- "$content_type" ||
    die "$repository:$from is a '$content_type' manifest, which cannot be retagged"
[[ "$digest" =~ ^sha256:[0-9a-f]{64}$ ]] ||
    die "registry returned no valid Docker-Content-Digest for $repository:$from"
[ "$(sha256_of "$work/manifest")" = "$digest" ] ||
    die "the manifest served for $repository:$from does not hash to $digest"

# 2. A release tag never moves; a matching one means this already ran.
status="$(registry --head --header "Accept: $accept" --output /dev/null "$manifests/$to")" ||
    die "cannot reach $REGISTRY"
case "$status" in
    200)
        existing="$(header docker-content-digest)"
        [ "$existing" = "$digest" ] ||
            die "$repository:$to already names $existing, not $digest; refusing to move it"
        printf 'registry-retag: %s:%s already names %s\n' "$repository" "$to" "$digest" >&2
        printf '%s\n' "$digest"
        exit 0
        ;;
    404) ;;
    *) die "registry answered HTTP $status for $repository:$to" ;;
esac

# 3. Store the same bytes, with their own media type, under the new tag.
status="$(registry --request PUT --header "Content-Type: $content_type" \
    --data-binary "@$work/manifest" --output /dev/null "$manifests/$to")" ||
    die "cannot reach $REGISTRY"
[ "$status" = 201 ] || die "registry answered HTTP $status storing $repository:$to"
stored="$(header docker-content-digest)"
[ "$stored" = "$digest" ] || die "registry stored $repository:$to as '$stored', expected $digest"
printf '%s\n' "$digest"
