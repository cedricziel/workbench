#!/usr/bin/env bash
# Prints the manifest digest a registry serves for <repository>:<tag>, as
# sha256:<64 hex>. Fails if the tag does not exist or the answer is malformed.
#
# Usage: scripts/registry-digest.sh <owner>/<repo> <tag>
#
# Required:
#   REGISTRY        registry host, e.g. code.58lab.org
#   REGISTRY_USER   registry user
#   REGISTRY_TOKEN  registry token, never printed; sent as basic auth, or
#                   traded for a bearer token when the registry asks for one
#
# Optional:
#   REGISTRY_SCHEME  default: https
set -euo pipefail

die() {
    printf 'registry-digest: error: %s\n' "$*" >&2
    exit 1
}

[ "$#" -eq 2 ] || die "usage: registry-digest.sh <repository> <tag>"
repository="$1"
tag="$2"
[ -n "${REGISTRY:-}" ] || die "set REGISTRY"
[ -n "${REGISTRY_USER:-}" ] || die "set REGISTRY_USER"
[ -n "${REGISTRY_TOKEN:-}" ] || die "set REGISTRY_TOKEN"

url="${REGISTRY_SCHEME:-https}://$REGISTRY/v2/$repository/manifests/$tag"
accept="application/vnd.docker.distribution.manifest.v2+json,"
accept+="application/vnd.oci.image.manifest.v1+json,"
accept+="application/vnd.oci.image.index.v1+json"

headers="$(mktemp)"
trap 'rm -f "$headers"' EXIT

# shellcheck source=scripts/registry-auth.sh
. "$(dirname "$0")/registry-auth.sh"
REGISTRY_SCOPE="repository:$repository:pull"
status="$(
    registry_curl "$headers" --head --max-time 30 \
        --header "Accept: $accept" --output /dev/null "$url"
)" || exit 1

case "$status" in
    200) ;;
    404) die "$repository:$tag not found in $REGISTRY" ;;
    *) die "registry answered HTTP $status for $repository:$tag" ;;
esac

digest="$(
    tr -d '\r' <"$headers" |
        awk 'tolower($1) == "docker-content-digest:" { print $2 }' |
        tail -n 1
)"
[[ "$digest" =~ ^sha256:[0-9a-f]{64}$ ]] ||
    die "registry returned no valid Docker-Content-Digest for $repository:$tag"
printf '%s\n' "$digest"
