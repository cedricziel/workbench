# shellcheck shell=bash
# Sourced by the registry scripts; not run on its own.
#
# registry_curl sends a request with basic credentials. When the registry
# answers 401 with a Bearer challenge, as GHCR does, it trades those
# credentials for a token from the challenge realm, scoped to
# REGISTRY_SCOPE, and repeats the request with the token. Credentials and
# tokens reach curl on stdin, so they never appear on a command line.
#
# The caller sets REGISTRY, REGISTRY_USER, REGISTRY_TOKEN, REGISTRY_SCOPE (e.g.
# repository:<owner>/<repo>:pull) and defines die.

# Prints the value of one challenge parameter, e.g. realm.
_registry_challenge_param() {
    local pattern="[, ]$1=\"([^\"]*)\""
    [[ " $2" =~ $pattern ]] && printf '%s\n' "${BASH_REMATCH[1]}"
}

# Prints a bearer token for the Bearer challenge in $1.
_registry_bearer_token() {
    local realm service body status
    realm="$(_registry_challenge_param realm "$1")" ||
        die "registry sent a Bearer challenge without a realm"
    service="$(_registry_challenge_param service "$1")" || service=""
    body="$(mktemp)"
    status="$(
        printf 'user = "%s:%s"\n' "$REGISTRY_USER" "$REGISTRY_TOKEN" |
            curl --silent --show-error --max-time 30 --config - --get \
                --data-urlencode "service=$service" \
                --data-urlencode "scope=$REGISTRY_SCOPE" \
                --output "$body" --write-out '%{http_code}' "$realm"
    )" || {
        rm -f "$body"
        die "cannot reach the registry token endpoint"
    }
    if [ "$status" != 200 ]; then
        rm -f "$body"
        die "registry refused a token for $REGISTRY_SCOPE: HTTP $status"
    fi
    python3 -c '
import json, sys
data = json.load(open(sys.argv[1]))
token = data.get("token") or data.get("access_token") or ""
if not token or any(c in token for c in "\"\\\r\n"):
    sys.exit(1)
print(token)
' "$body" || {
        rm -f "$body"
        die "registry token endpoint returned no usable token"
    }
    rm -f "$body"
}

# registry_curl <headers-file> <curl args...>: prints the HTTP status, or
# dies when the registry cannot be reached or refuses a token.
registry_curl() {
    local headers="$1" status challenge token
    shift
    status="$(
        printf 'user = "%s:%s"\n' "$REGISTRY_USER" "$REGISTRY_TOKEN" |
            curl --silent --show-error --config - --dump-header "$headers" \
                --write-out '%{http_code}' "$@"
    )" || die "cannot reach $REGISTRY"
    if [ "$status" = 401 ]; then
        challenge="$(
            tr -d '\r' <"$headers" |
                awk 'tolower($1) == "www-authenticate:" {
                    sub(/^[^:]*: */, "")
                    print
                }' |
                tail -n 1
        )"
        if [[ "$challenge" =~ ^[Bb]earer[[:space:]] ]]; then
            token="$(_registry_bearer_token "$challenge")" || exit 1
            status="$(
                printf 'header = "Authorization: Bearer %s"\n' "$token" |
                    curl --silent --show-error --config - --dump-header "$headers" \
                        --write-out '%{http_code}' "$@"
            )" || die "cannot reach $REGISTRY"
        fi
    fi
    printf '%s\n' "$status"
}
