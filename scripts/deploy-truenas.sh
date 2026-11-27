#!/usr/bin/env bash
# Creates or updates the workbench custom app on TrueNAS SCALE and waits until
# it is RUNNING. Requires TrueNAS 24.10+ (Docker-based apps).
#
# Required:
#   TRUENAS_URL       e.g. https://hive.lan.58lab.org:8443
#   TRUENAS_API_KEY   API key with the APPS_WRITE role
#   IMAGE             e.g. code.58lab.org/cedricziel/workbench:latest
#
# Optional:
#   APP_NAME            default: workbench
#   WORKBENCH_PORT      host port, default: 30087
#   WORKBENCH_PUBLIC_URL  health-checked at <url>/api/health after deploy
#   TRUENAS_INSECURE    1 to skip TLS verification
#   DEPLOY_TIMEOUT      seconds to wait for RUNNING, default: 300
set -euo pipefail

die() {
    printf 'deploy: error: %s\n' "$*" >&2
    exit 1
}

log() {
    printf 'deploy: %s\n' "$*" >&2
}

[ -n "${TRUENAS_URL:-}" ] || die "set TRUENAS_URL, e.g. https://hive.lan.58lab.org:8443"
[ -n "${TRUENAS_API_KEY:-}" ] || die "set TRUENAS_API_KEY (TrueNAS API key with APPS_WRITE)"
[ -n "${IMAGE:-}" ] || die "set IMAGE, e.g. code.58lab.org/cedricziel/workbench:latest"

APP_NAME="${APP_NAME:-workbench}"
WORKBENCH_PORT="${WORKBENCH_PORT:-30087}"
TRUENAS_INSECURE="${TRUENAS_INSECURE:-0}"
DEPLOY_TIMEOUT="${DEPLOY_TIMEOUT:-300}"
TRUENAS_URL="${TRUENAS_URL%/}"

case "$WORKBENCH_PORT" in
    *[!0-9]* | '') die "WORKBENCH_PORT must be numeric, got '$WORKBENCH_PORT'" ;;
esac
case "$APP_NAME" in
    *[!a-z0-9-]* | '' | -* | *-) die "APP_NAME must be lowercase alphanumeric with hyphens, got '$APP_NAME'" ;;
esac

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
TEMPLATE="${SCRIPT_DIR}/../deploy/truenas/compose.yaml"
[ -f "$TEMPLATE" ] || die "compose template not found: $TEMPLATE"

BODY_FILE="$(mktemp)"
trap 'rm -f "$BODY_FILE"' EXIT

CURL=(curl -sS -m 300)
if [ "$TRUENAS_INSECURE" = "1" ]; then
    CURL+=(-k)
fi

show_body() {
    if [ -s "$BODY_FILE" ]; then
        head -c 800 "$BODY_FILE" >&2
        printf '\n' >&2
    fi
}

request() {
    local method="$1" path="$2" body="${3:-}"
    local args=(
        "${CURL[@]}"
        -o "$BODY_FILE"
        -w '%{http_code}'
        -X "$method"
        "$TRUENAS_URL/api/v2.0$path"
        -H "Authorization: Bearer $TRUENAS_API_KEY"
    )
    if [ -n "$body" ]; then
        args+=(-H 'Content-Type: application/json' --data "$body")
    fi
    "${args[@]}"
}

auth_error() {
    die "TrueNAS rejected the API key (HTTP $1). Create an API key with the APPS_WRITE role."
}

compose_yaml="$(
    python3 - "$TEMPLATE" "$IMAGE" "$WORKBENCH_PORT" <<'PY'
import pathlib
import sys

template, image, port = sys.argv[1], sys.argv[2], sys.argv[3]
text = pathlib.Path(template).read_text()
for placeholder, value in (("__IMAGE__", image), ("__PORT__", str(port))):
    if placeholder not in text:
        raise SystemExit(f"missing {placeholder} in {template}")
    text = text.replace(placeholder, value)
sys.stdout.write(text)
PY
)" || die "failed to render $TEMPLATE"

status="$(request GET "/app/id/$APP_NAME")"
case "$status" in
    200)
        log "app '$APP_NAME' exists; pulling $IMAGE and redeploying"
        status="$(request POST "/app/id/$APP_NAME/redeploy")"
        case "$status" in
            200 | 201 | 202) ;;
            401 | 403) auth_error "$status" ;;
            404) die "this TrueNAS version has no app redeploy endpoint; requires 24.10+" ;;
            *) show_body; die "redeploy failed with HTTP $status" ;;
        esac
        ;;
    404)
        log "app '$APP_NAME' not found; creating it"
        create_body="$(
            python3 - "$APP_NAME" "$compose_yaml" <<'PY'
import json
import sys

print(json.dumps({
    "app_name": sys.argv[1],
    "custom_app": True,
    "custom_compose_config_string": sys.argv[2],
}))
PY
        )" || die "failed to build the create payload"
        status="$(request POST "/app" "$create_body")"
        case "$status" in
            200 | 201 | 202) ;;
            400 | 422) show_body; die "TrueNAS rejected the app definition (HTTP $status)" ;;
            401 | 403) auth_error "$status" ;;
            409) log "app was created concurrently; continuing" ;;
            *) show_body; die "app creation failed with HTTP $status" ;;
        esac
        ;;
    401 | 403) auth_error "$status" ;;
    *) show_body; die "cannot query app '$APP_NAME' (HTTP $status)" ;;
esac

log "waiting for '$APP_NAME' to become RUNNING (timeout ${DEPLOY_TIMEOUT}s)"
deadline=$((SECONDS + DEPLOY_TIMEOUT))
last_state=""
while [ "$SECONDS" -lt "$deadline" ]; do
    status="$(request GET "/app/id/$APP_NAME")"
    case "$status" in
        200)
            state="$(
                python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("state", ""))' "$BODY_FILE"
            )"
            if [ "$state" != "$last_state" ]; then
                log "state: ${state:-unknown}"
                last_state="$state"
            fi
            case "$state" in
                RUNNING)
                    log "app '$APP_NAME' is RUNNING"
                    break
                    ;;
                CRASHED)
                    show_body
                    die "app '$APP_NAME' crashed; check the TrueNAS app logs"
                    ;;
                STOPPED)
                    # Can be transient while compose recreates containers.
                    ;;
            esac
            ;;
        401 | 403) auth_error "$status" ;;
        404)
            log "app not visible yet"
            ;;
        *) show_body; die "cannot query app '$APP_NAME' (HTTP $status)" ;;
    esac
    sleep 3
done

if [ "$last_state" != "RUNNING" ]; then
    show_body
    die "timed out after ${DEPLOY_TIMEOUT}s waiting for '$APP_NAME' to become RUNNING"
fi

if [ -n "${WORKBENCH_PUBLIC_URL:-}" ]; then
    health_url="${WORKBENCH_PUBLIC_URL%/}/api/health"
    health=(curl -fsS -m 10 --retry 10 --retry-delay 3 --retry-connrefused)
    if [ "$TRUENAS_INSECURE" = "1" ]; then
        health+=(-k)
    fi
    "${health[@]}" "$health_url" >/dev/null || die "health check failed: $health_url"
    log "health check passed: $health_url"
fi
