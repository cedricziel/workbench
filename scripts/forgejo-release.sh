#!/usr/bin/env bash
# Creates the Forgejo release for an existing tag. An existing release is left
# unchanged, so a re-run succeeds.
#
# Usage: scripts/forgejo-release.sh <tag> <notes-file>
#
# Required:
#   FORGEJO_API         API base, e.g. http://192.168.178.6:30142/api/v1
#   FORGEJO_REPOSITORY  owner/repo
#   FORGEJO_TOKEN       token with write access to the repository, never printed
set -euo pipefail

die() {
    printf 'forgejo-release: error: %s\n' "$*" >&2
    exit 1
}

[ "$#" -eq 2 ] || die "usage: forgejo-release.sh <tag> <notes-file>"
tag="$1"
notes="$2"
[ -n "${FORGEJO_API:-}" ] || die "set FORGEJO_API"
[ -n "${FORGEJO_REPOSITORY:-}" ] || die "set FORGEJO_REPOSITORY"
[ -n "${FORGEJO_TOKEN:-}" ] || die "set FORGEJO_TOKEN"
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "tag must be vX.Y.Z, got '$tag'"
[ -f "$notes" ] || die "notes file $notes does not exist"
api="${FORGEJO_API%/}/repos/$FORGEJO_REPOSITORY"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# The token goes to curl on stdin, so it never reaches a command line.
forgejo() {
    printf 'header = "Authorization: token %s"\n' "$FORGEJO_TOKEN" |
        curl --silent --show-error --max-time 30 --config - \
            --output "$work/response" --write-out '%{http_code}' "$@"
}

status="$(forgejo "$api/releases/tags/$tag")" || die "cannot reach $FORGEJO_API"
case "$status" in
    200)
        printf 'forgejo-release: release %s already exists; leaving it unchanged\n' "$tag" >&2
        exit 0
        ;;
    404) ;;
    *) die "Forgejo answered HTTP $status looking up release $tag" ;;
esac

python3 -I -c '
import json, sys
print(json.dumps({"tag_name": sys.argv[1], "name": sys.argv[1],
                  "body": open(sys.argv[2]).read(), "draft": False, "prerelease": False}))
' "$tag" "$notes" >"$work/request"

status="$(forgejo --request POST --header 'Content-Type: application/json' \
    --data-binary "@$work/request" "$api/releases")" || die "cannot reach $FORGEJO_API"
[ "$status" = 201 ] ||
    die "Forgejo answered HTTP $status creating release $tag: $(head -c 300 "$work/response")"
printf 'forgejo-release: created release %s\n' "$tag" >&2
