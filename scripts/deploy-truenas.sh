#!/usr/bin/env bash
# Creates or updates the workbench custom app on hive and waits until it is
# RUNNING. The TrueNAS control plane is the hive MCP server (JSON-RPC 2.0 over
# HTTPS), not the removed REST API.
#
# Required:
#   TRUENAS_API_KEY   TrueNAS API key with the APPS_WRITE role
#   IMAGE             e.g. code.58lab.org/cedricziel/workbench:<commit-sha>
#                     CI pins the commit SHA tag; never the mutable :latest.
#
# Optional:
#   EXPECTED_DIGEST       sha256:<64 hex> the registry serves for IMAGE. When
#                         set, the deploy fails unless the workbench container
#                         runs IMAGE and hive holds that image under exactly
#                         this digest. CI always sets it; leave it unset for a
#                         local deploy that does not need the proof.
#   EXPECTED_COMMIT       40-hex commit SHA the app must report. When set, the
#                         deploy fails unless <WORKBENCH_PUBLIC_URL>/api/health
#                         reports this commit within DEPLOY_TIMEOUT; it
#                         requires WORKBENCH_PUBLIC_URL. CI always sets it.
#   WORKBENCH_DEPLOY_URL  default: https://hive-mcp.58lab.org/mcp
#   APP_NAME              default: workbench
#   WORKBENCH_PORT        host port, default: 30087
#   WORKBENCH_PUBLIC_URL  health-checked at <url>/api/health after deploy; with
#                         EXPECTED_COMMIT, the commit it reports is checked
#   DEPLOY_TIMEOUT        seconds per wait phase, default: 300
#   WORKBENCH_FACTORY_REPOSITORY  optional owner/repo or URL of the repository
#                         workbench is built from; the app refuses to attach it.
#                         CI sets it to the workflow's repository
#   WORKBENCH_FORGEJO_HOST        Forgejo base URL, empty selects local repositories
#   WORKBENCH_FORGEJO_PUBLIC_HOST optional public Forgejo base URL shown to clients
#                                 instead of the internal host, e.g. https://code.58lab.org
#   WORKBENCH_FORGEJO_OWNER       organization that owns generated repositories
#   WORKBENCH_FORGEJO_REPO_PREFIX repository name prefix, default: workbench-
#   WORKBENCH_FORGEJO_TOKEN       Forgejo API/push token, never printed
#   WORKBENCH_MODEL_BASE_URL      OpenAI-compatible base URL, e.g. https://host/v1
#   WORKBENCH_MODEL               model id with tool calling
#   WORKBENCH_MODEL_API_KEY       model API key, never printed
#   WORKBENCH_MODEL_TIMEOUT       model timeout seconds, default: 60
#   WORKBENCH_AUTH                disabled (default) or oidc
#   WORKBENCH_AUTH_ISSUER         per-client OIDC issuer
#   WORKBENCH_AUTH_CLIENT_ID      OIDC client id
#   WORKBENCH_AUTH_CLIENT_SECRET  OIDC client secret, never printed
#   WORKBENCH_AUTH_REDIRECT_URL   registered callback URL
#   WORKBENCH_AUTH_POST_LOGOUT_REDIRECT_URL  optional registered post-logout URL
#   WORKBENCH_AUTH_SCOPES         default: openid profile email groups
#   WORKBENCH_AUTH_SESSION_TTL    session seconds, default: 28800
#   WORKBENCH_AUTH_COOKIE_SECURE  true (default) or false for plain HTTP
#   WORKBENCH_AUTH_API_TOKENS     comma-separated name=token pairs, never printed
#   WORKBENCH_DATABASE_PASSWORD   Postgres password, default: workbench
#   POSTGRES_IMAGE                Postgres image, default: postgres:17-alpine
set -euo pipefail

die() {
    printf 'deploy: error: %s\n' "$*" >&2
    exit 1
}

log() {
    printf 'deploy: %s\n' "$*" >&2
}

[ -n "${TRUENAS_API_KEY:-}" ] || die "set TRUENAS_API_KEY (TrueNAS API key with APPS_WRITE)"
[ -n "${IMAGE:-}" ] || die "set IMAGE, e.g. code.58lab.org/cedricziel/workbench:<commit-sha>"

WORKBENCH_DEPLOY_URL="${WORKBENCH_DEPLOY_URL:-https://hive-mcp.58lab.org/mcp}"
APP_NAME="${APP_NAME:-workbench}"
WORKBENCH_PORT="${WORKBENCH_PORT:-30087}"
DEPLOY_TIMEOUT="${DEPLOY_TIMEOUT:-300}"

case "$WORKBENCH_PORT" in
    *[!0-9]* | '') die "WORKBENCH_PORT must be numeric, got '$WORKBENCH_PORT'" ;;
esac
case "$APP_NAME" in
    *[!a-z0-9-]* | '' | -* | *-) die "APP_NAME must be lowercase alphanumeric with hyphens, got '$APP_NAME'" ;;
esac
case "$DEPLOY_TIMEOUT" in
    *[!0-9]* | '' | 0) die "DEPLOY_TIMEOUT must be a positive number of seconds, got '$DEPLOY_TIMEOUT'" ;;
esac
if [[ -n "${EXPECTED_DIGEST:-}" && ! "$EXPECTED_DIGEST" =~ ^sha256:[0-9a-f]{64}$ ]]; then
    die "EXPECTED_DIGEST must be sha256:<64 hex>, got '${EXPECTED_DIGEST}'"
fi
if [[ -n "${EXPECTED_COMMIT:-}" && ! "$EXPECTED_COMMIT" =~ ^[0-9a-f]{40}$ ]]; then
    die "EXPECTED_COMMIT must be a 40-character lowercase hex commit SHA, got '${EXPECTED_COMMIT}'"
fi
if [[ -n "${EXPECTED_COMMIT:-}" && -z "${WORKBENCH_PUBLIC_URL:-}" ]]; then
    die "EXPECTED_COMMIT needs WORKBENCH_PUBLIC_URL to check <url>/api/health"
fi

# Values for the create payload. Exported so the Python client reads them from
# the environment; the API key and Forgejo token never appear on a command line
# and are never printed.
export WB_DEPLOY_URL="$WORKBENCH_DEPLOY_URL"
export WB_API_KEY="$TRUENAS_API_KEY"
export WB_APP="$APP_NAME"
export WB_PORT="$WORKBENCH_PORT"
export WB_IMAGE="$IMAGE"
export WB_EXPECTED_DIGEST="${EXPECTED_DIGEST:-}"
export WB_EXPECTED_COMMIT="${EXPECTED_COMMIT:-}"
export WB_TIMEOUT="$DEPLOY_TIMEOUT"
export WB_PUBLIC_URL="${WORKBENCH_PUBLIC_URL:-}"
export WORKBENCH_FACTORY_REPOSITORY="${WORKBENCH_FACTORY_REPOSITORY:-}"
export WORKBENCH_FORGEJO_HOST="${WORKBENCH_FORGEJO_HOST:-}"
export WORKBENCH_FORGEJO_PUBLIC_HOST="${WORKBENCH_FORGEJO_PUBLIC_HOST:-}"
export WORKBENCH_FORGEJO_OWNER="${WORKBENCH_FORGEJO_OWNER:-}"
export WORKBENCH_FORGEJO_REPO_PREFIX="${WORKBENCH_FORGEJO_REPO_PREFIX:-}"
export WORKBENCH_FORGEJO_TOKEN="${WORKBENCH_FORGEJO_TOKEN:-}"
export WORKBENCH_MODEL_BASE_URL="${WORKBENCH_MODEL_BASE_URL:-}"
export WORKBENCH_MODEL="${WORKBENCH_MODEL:-}"
export WORKBENCH_MODEL_API_KEY="${WORKBENCH_MODEL_API_KEY:-}"
export WORKBENCH_MODEL_TIMEOUT="${WORKBENCH_MODEL_TIMEOUT:-}"
export WORKBENCH_AUTH="${WORKBENCH_AUTH:-}"
export WORKBENCH_AUTH_ISSUER="${WORKBENCH_AUTH_ISSUER:-}"
export WORKBENCH_AUTH_CLIENT_ID="${WORKBENCH_AUTH_CLIENT_ID:-}"
export WORKBENCH_AUTH_CLIENT_SECRET="${WORKBENCH_AUTH_CLIENT_SECRET:-}"
export WORKBENCH_AUTH_REDIRECT_URL="${WORKBENCH_AUTH_REDIRECT_URL:-}"
export WORKBENCH_AUTH_POST_LOGOUT_REDIRECT_URL="${WORKBENCH_AUTH_POST_LOGOUT_REDIRECT_URL:-}"
export WORKBENCH_AUTH_SCOPES="${WORKBENCH_AUTH_SCOPES:-}"
export WORKBENCH_AUTH_SESSION_TTL="${WORKBENCH_AUTH_SESSION_TTL:-}"
export WORKBENCH_AUTH_COOKIE_SECURE="${WORKBENCH_AUTH_COOKIE_SECURE:-}"
export WORKBENCH_AUTH_API_TOKENS="${WORKBENCH_AUTH_API_TOKENS:-}"
export WORKBENCH_DATABASE_PASSWORD="${WORKBENCH_DATABASE_PASSWORD:-workbench}"
export POSTGRES_IMAGE="${POSTGRES_IMAGE:-postgres:17-alpine}"

python3 - <<'PY'
import json
import os
import sys
import time
import urllib.error
import urllib.request

URL = os.environ["WB_DEPLOY_URL"]
API_KEY = os.environ["WB_API_KEY"]
APP = os.environ["WB_APP"]
PORT = os.environ["WB_PORT"]
IMAGE = os.environ["WB_IMAGE"]
EXPECTED_DIGEST = os.environ.get("WB_EXPECTED_DIGEST", "")
EXPECTED_COMMIT = os.environ.get("WB_EXPECTED_COMMIT", "")
STEP_SUMMARY = os.environ.get("GITHUB_STEP_SUMMARY", "")
SERVICE = "workbench"
TIMEOUT = int(os.environ["WB_TIMEOUT"])
PUBLIC_URL = os.environ.get("WB_PUBLIC_URL", "").rstrip("/")
FACTORY_REPOSITORY = os.environ.get("WORKBENCH_FACTORY_REPOSITORY", "")
FORGEJO_HOST = os.environ.get("WORKBENCH_FORGEJO_HOST", "")
FORGEJO_PUBLIC_HOST = os.environ.get("WORKBENCH_FORGEJO_PUBLIC_HOST", "")
FORGEJO_OWNER = os.environ.get("WORKBENCH_FORGEJO_OWNER", "")
FORGEJO_PREFIX = os.environ.get("WORKBENCH_FORGEJO_REPO_PREFIX", "")
FORGEJO_TOKEN = os.environ.get("WORKBENCH_FORGEJO_TOKEN", "")
MODEL_BASE_URL = os.environ.get("WORKBENCH_MODEL_BASE_URL", "")
MODEL = os.environ.get("WORKBENCH_MODEL", "")
MODEL_API_KEY = os.environ.get("WORKBENCH_MODEL_API_KEY", "")
MODEL_TIMEOUT = os.environ.get("WORKBENCH_MODEL_TIMEOUT", "")
AUTH_MODE = os.environ.get("WORKBENCH_AUTH", "")
AUTH_ISSUER = os.environ.get("WORKBENCH_AUTH_ISSUER", "")
AUTH_CLIENT_ID = os.environ.get("WORKBENCH_AUTH_CLIENT_ID", "")
AUTH_CLIENT_SECRET = os.environ.get("WORKBENCH_AUTH_CLIENT_SECRET", "")
AUTH_REDIRECT_URL = os.environ.get("WORKBENCH_AUTH_REDIRECT_URL", "")
AUTH_POST_LOGOUT_REDIRECT_URL = os.environ.get("WORKBENCH_AUTH_POST_LOGOUT_REDIRECT_URL", "")
AUTH_SCOPES = os.environ.get("WORKBENCH_AUTH_SCOPES", "")
AUTH_SESSION_TTL = os.environ.get("WORKBENCH_AUTH_SESSION_TTL", "")
AUTH_COOKIE_SECURE = os.environ.get("WORKBENCH_AUTH_COOKIE_SECURE", "")
AUTH_API_TOKENS = os.environ.get("WORKBENCH_AUTH_API_TOKENS", "")
DATABASE_PASSWORD = os.environ.get("WORKBENCH_DATABASE_PASSWORD", "workbench")
POSTGRES_IMAGE = os.environ.get("POSTGRES_IMAGE", "postgres:17-alpine")
DATABASE_URL = f"postgres://workbench:{DATABASE_PASSWORD}@postgres:5432/workbench"


def fail(message):
    print(f"deploy: error: {message}", file=sys.stderr)
    raise SystemExit(1)


def log(message):
    print(f"deploy: {message}", file=sys.stderr)


class ToolError(Exception):
    pass


def parse_response(body):
    body = body.strip()
    if not body:
        return None
    if body.startswith("{"):
        return json.loads(body)
    messages = []
    for line in body.splitlines():
        if not line.startswith("data:"):
            continue
        payload = line[len("data:") :].strip()
        if not payload:
            continue
        try:
            messages.append(json.loads(payload))
        except json.JSONDecodeError:
            continue
    return messages[-1] if messages else None


def decode_text(text):
    text = text.strip()
    if not text:
        return None
    try:
        return json.loads(text)
    except json.JSONDecodeError:
        return text


class McpClient:
    def __init__(self, url, api_key):
        self.url = url
        self.api_key = api_key
        self.session_id = None
        self.next_id = 0
        self.initialize()

    def _request(self, payload):
        headers = {
            "Authorization": f"Bearer {self.api_key}",
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
        }
        if self.session_id:
            headers["Mcp-Session-Id"] = self.session_id
        request = urllib.request.Request(
            self.url,
            data=json.dumps(payload).encode(),
            headers=headers,
            method="POST",
        )
        try:
            with urllib.request.urlopen(request, timeout=120) as response:
                body = response.read().decode(errors="replace")
                session_id = response.headers.get("Mcp-Session-Id")
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode(errors="replace")[:500]
            fail(f"deploy endpoint returned HTTP {exc.code}: {detail}")
        except urllib.error.URLError as exc:
            fail(f"cannot reach deploy endpoint {self.url}: {exc.reason}")
        if session_id and not self.session_id:
            self.session_id = session_id
        return parse_response(body)

    def _message(self, method, params):
        self.next_id += 1
        return {
            "jsonrpc": "2.0",
            "id": self.next_id,
            "method": method,
            "params": params,
        }

    def initialize(self):
        response = self._request(
            self._message(
                "initialize",
                {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": {"name": "workbench-ci", "version": "1"},
                },
            )
        )
        if isinstance(response, dict) and "error" in response:
            error = response["error"]
            message = error.get("message") if isinstance(error, dict) else error
            fail(f"initialize failed: {message}")
        if not isinstance(response, dict) or "result" not in response:
            fail("deploy endpoint did not answer the MCP initialize handshake")
        if not self.session_id:
            fail("deploy endpoint did not return an Mcp-Session-Id")

    def call(self, name, arguments):
        response = self._request(
            self._message("tools/call", {"name": name, "arguments": arguments})
        )
        if not isinstance(response, dict):
            fail(f"deploy endpoint returned no result for tool '{name}'")
        if "error" in response:
            error = response["error"]
            message = error.get("message") if isinstance(error, dict) else error
            raise ToolError(str(message))
        result = response.get("result") or {}
        text = "\n".join(
            item.get("text", "")
            for item in result.get("content", [])
            if isinstance(item, dict) and item.get("type") == "text"
        )
        if result.get("isError"):
            raise ToolError(text or f"tool '{name}' failed")
        return decode_text(text)


def compose_config():
    return {
        "services": {
            "postgres": {
                "image": POSTGRES_IMAGE,
                "restart": "unless-stopped",
                "environment": {
                    "POSTGRES_USER": "workbench",
                    "POSTGRES_PASSWORD": DATABASE_PASSWORD,
                    "POSTGRES_DB": "workbench",
                },
                "volumes": ["workbench-db:/var/lib/postgresql/data"],
                "healthcheck": {
                    "test": [
                        "CMD",
                        "pg_isready",
                        "-U",
                        "workbench",
                        "-d",
                        "workbench",
                    ],
                    "interval": "10s",
                    "timeout": "5s",
                    "retries": 5,
                    "start_period": "10s",
                },
            },
            "workbench": {
                "image": IMAGE,
                "restart": "unless-stopped",
                "depends_on": {"postgres": {"condition": "service_healthy"}},
                "ports": [f"{PORT}:8787"],
                "environment": {
                    "WORKBENCH_ADDR": "0.0.0.0:8787",
                    "WORKBENCH_DATA_DIR": "/data",
                    "WORKBENCH_DATABASE_URL": DATABASE_URL,
                    "RUST_LOG": "info",
                    "WORKBENCH_FACTORY_REPOSITORY": FACTORY_REPOSITORY,
                    "WORKBENCH_FORGEJO_HOST": FORGEJO_HOST,
                    "WORKBENCH_FORGEJO_PUBLIC_HOST": FORGEJO_PUBLIC_HOST,
                    "WORKBENCH_FORGEJO_OWNER": FORGEJO_OWNER,
                    "WORKBENCH_FORGEJO_REPO_PREFIX": FORGEJO_PREFIX,
                    "WORKBENCH_FORGEJO_TOKEN": FORGEJO_TOKEN,
                    "WORKBENCH_MODEL_BASE_URL": MODEL_BASE_URL,
                    "WORKBENCH_MODEL": MODEL,
                    "WORKBENCH_MODEL_API_KEY": MODEL_API_KEY,
                    "WORKBENCH_MODEL_TIMEOUT": MODEL_TIMEOUT,
                    "WORKBENCH_AUTH": AUTH_MODE,
                    "WORKBENCH_AUTH_ISSUER": AUTH_ISSUER,
                    "WORKBENCH_AUTH_CLIENT_ID": AUTH_CLIENT_ID,
                    "WORKBENCH_AUTH_CLIENT_SECRET": AUTH_CLIENT_SECRET,
                    "WORKBENCH_AUTH_REDIRECT_URL": AUTH_REDIRECT_URL,
                    "WORKBENCH_AUTH_POST_LOGOUT_REDIRECT_URL": AUTH_POST_LOGOUT_REDIRECT_URL,
                    "WORKBENCH_AUTH_SCOPES": AUTH_SCOPES,
                    "WORKBENCH_AUTH_SESSION_TTL": AUTH_SESSION_TTL,
                    "WORKBENCH_AUTH_COOKIE_SECURE": AUTH_COOKIE_SECURE,
                    "WORKBENCH_AUTH_API_TOKENS": AUTH_API_TOKENS,
                },
                "volumes": ["workbench-data:/data"],
                "healthcheck": {
                    "test": ["CMD", "curl", "-fsS", "http://127.0.0.1:8787/api/health"],
                    "interval": "30s",
                    "timeout": "5s",
                    "retries": 3,
                    "start_period": "10s",
                },
            },
        },
        "volumes": {"workbench-data": {}, "workbench-db": {}},
    }


def apply_config(client):
    """Merge the current environment into an existing app's stored config.

    `app_pull_images` keeps the installed config, so without this step a model
    or Forgejo value changed in CI never reaches an existing deployment.
    """
    log("applying environment configuration")
    result = client.call(
        "call_method",
        {
            "method": "app.update",
            "params": [
                APP,
                {
                    "custom_compose_config": compose_config(),
                    "custom_compose_config_string": "",
                    "values": {},
                },
            ],
        },
    )
    job_id = job_id_of(result)
    if job_id is None:
        fail("app_update_config did not return a job id")
    wait_for_job(client, job_id)


def job_id_of(result):
    if isinstance(result, dict):
        value = result.get("job_id")
        if isinstance(value, int) and not isinstance(value, bool):
            return value
        if isinstance(value, str) and value.isdigit():
            return int(value)
    return None


def job_state(job):
    if isinstance(job, dict):
        record = job.get("job")
        if not isinstance(record, dict):
            record = job.get("result")
        if not isinstance(record, dict):
            record = job
        return str(record.get("state", "")), record.get("error")
    return "", None


def wait_for_job(client, job_id):
    log(f"waiting for job {job_id} (timeout {TIMEOUT}s)")
    deadline = time.monotonic() + TIMEOUT
    while True:
        state, error = job_state(client.call("jobs", {"op": "show", "job_id": job_id}))
        if state == "SUCCESS":
            log(f"job {job_id} succeeded")
            return
        if state in ("FAILED", "ABORTED"):
            fail(f"job {job_id} ended {state}: {error or 'no error reported'}")
        if time.monotonic() >= deadline:
            fail(f"timed out after {TIMEOUT}s waiting for job {job_id}")
        time.sleep(2)


def app_state(info):
    if isinstance(info, dict):
        if "state" in info:
            return str(info["state"])
        result = info.get("result")
        if isinstance(result, dict) and "state" in result:
            return str(result["state"])
    return ""


def app_exists(client):
    try:
        client.call("apps", {"op": "show", "name": APP})
    except ToolError as exc:
        if "ENOENT" in str(exc).upper():
            return False
        fail(str(exc))
    return True


def wait_for_running(client):
    log(f"waiting for '{APP}' to become RUNNING (timeout {TIMEOUT}s)")
    deadline = time.monotonic() + TIMEOUT
    last_state = None
    while time.monotonic() < deadline:
        state = app_state(client.call("apps", {"op": "show", "name": APP}))
        if state != last_state:
            log(f"state: {state or 'unknown'}")
            last_state = state
        if state == "RUNNING":
            log(f"app '{APP}' is RUNNING")
            return
        if state == "CRASHED":
            fail(f"app '{APP}' crashed; check the TrueNAS app logs")
        time.sleep(3)
    fail(f"timed out after {TIMEOUT}s waiting for '{APP}' to become RUNNING")


def observe_health(url):
    """What the health URL says: (commit or None, description of what was seen)."""
    try:
        with urllib.request.urlopen(url, timeout=10) as response:
            body = response.read().decode(errors="replace")
    except urllib.error.HTTPError as exc:
        return None, f"HTTP {exc.code}"
    except (urllib.error.URLError, OSError) as exc:
        return None, f"no response ({getattr(exc, 'reason', exc)})"
    try:
        document = json.loads(body)
    except ValueError:
        return None, "a non-JSON body"
    commit = document.get("commit") if isinstance(document, dict) else None
    if not isinstance(commit, str) or not commit:
        return None, "no commit field"
    return commit, f"commit {commit}"


def health_check(previous):
    if not PUBLIC_URL:
        return
    url = f"{PUBLIC_URL}/api/health"
    deadline = time.monotonic() + TIMEOUT
    seen = "no response"
    while True:
        if EXPECTED_COMMIT:
            commit, seen = observe_health(url)
            if commit == EXPECTED_COMMIT:
                log(f"health check passed: {url} reports commit {commit}")
                return
        else:
            try:
                with urllib.request.urlopen(url, timeout=10) as response:
                    if response.status == 200:
                        log(f"health check passed: {url}")
                        return
            except (urllib.error.HTTPError, urllib.error.URLError, OSError):
                pass
        if time.monotonic() >= deadline:
            break
        time.sleep(3)
    if EXPECTED_COMMIT:
        fail(
            f"health check failed: {url} reported {seen} after {TIMEOUT}s, "
            f"expected commit {EXPECTED_COMMIT}; previous image was {previous}"
        )
    fail(f"health check failed: {url}")


def records(value, key):
    """The record dicts inside a tool answer.

    Hive answers `apps(containers)` with `{"op": ..., "result": {<id>: {...}}}`,
    an object keyed by container ID. A bare list, or a list under `key`, is
    accepted too.
    """
    if isinstance(value, list):
        return [item for item in value if isinstance(item, dict)]
    if isinstance(value, dict):
        for name in ("result", key):
            inner = value.get(name)
            if isinstance(inner, (list, dict)):
                found = records(inner, key)
                if found:
                    return found
        return [item for item in value.values() if isinstance(item, dict)]
    return []


def workbench_containers(client):
    return [
        container
        for container in records(
            client.call("apps", {"op": "containers", "name": APP}), "containers"
        )
        if container.get("service_name") == SERVICE
    ]


def is_running(container):
    state = str(container.get("state", "")).lower()
    if state:
        return state == "running"
    return str(container.get("status", "")).lower().startswith(("up", "running"))


def image_repository(image):
    name, _, tag = image.rpartition(":")
    if name and "/" not in tag:
        return name
    return image


def mismatch(message, previous):
    fail(f"{message}; previous image was {previous}")


def verify_release(client, previous):
    """Prove which build runs: the container's image and the digest behind it."""
    containers = workbench_containers(client)
    running = [container for container in containers if is_running(container)]
    if len(running) != 1 or len(containers) != 1:
        mismatch(
            f"expected exactly one running '{SERVICE}' container, found "
            f"{len(running)} running of {len(containers)}",
            previous,
        )
    actual_image = running[0].get("image")
    if actual_image != IMAGE:
        mismatch(
            f"container runs image {actual_image!r}, expected {IMAGE!r}", previous
        )

    candidates = records(
        client.call(
            "call_method",
            {
                "method": "app.image.query",
                "params": [[["repo_tags", "rin", IMAGE]]],
            },
        ),
        "images",
    )
    images = [
        image
        for image in candidates
        if isinstance(image.get("repo_tags"), list) and IMAGE in image["repo_tags"]
    ]
    if not images:
        mismatch(f"hive has no local image tagged {IMAGE}", previous)
    wanted = f"{image_repository(IMAGE)}@{EXPECTED_DIGEST}"
    present = sorted(
        {
            digest
            for image in images
            for digest in image.get("repo_digests") or []
            if isinstance(digest, str)
        }
    )
    if wanted not in present:
        actual = ", ".join(present) or "none reported"
        mismatch(
            f"digest mismatch for {IMAGE}: expected {EXPECTED_DIGEST}, "
            f"hive holds {actual}",
            previous,
        )


def record_release(previous, digest):
    log(f"verified {IMAGE} running with digest {digest}")
    if not STEP_SUMMARY:
        return
    with open(STEP_SUMMARY, "a") as handle:
        handle.write(
            "### Deploy\n\n"
            f"- image: `{IMAGE}`\n"
            f"- digest: `{digest}`\n"
            f"- commit: `{EXPECTED_COMMIT or 'not checked'}`\n"
            f"- previous image: `{previous}`\n"
        )


def main():
    client = McpClient(URL, API_KEY)
    if app_exists(client):
        previous = ", ".join(
            str(container.get("image"))
            for container in workbench_containers(client)
            if is_running(container)
        ) or "unknown"
        log(f"previous image: {previous}")
        apply_config(client)
        log(f"app '{APP}' exists; pulling {IMAGE} and redeploying")
        result = client.call("app_pull_images", {"target": APP, "redeploy": True})
        job_id = job_id_of(result)
        if job_id is None:
            fail("app_pull_images did not return a job id")
        wait_for_job(client, job_id)
    else:
        previous = "none (first install)"
        log(f"previous image: {previous}")
        log(f"app '{APP}' not found; creating it")
        payload = {
            "app_name": APP,
            "custom_app": True,
            "custom_compose_config": compose_config(),
        }
        result = client.call(
            "call_method",
            {"method": "app.create", "params": [payload]},
        )
        if isinstance(result, dict) and "error" in result:
            fail(f"app.create failed: {result['error']}")
        job_id = job_id_of(result)
        if job_id is not None:
            wait_for_job(client, job_id)
    wait_for_running(client)
    # The digest names the hive-side cause, so it is checked before the public
    # URL, which can only say that the wrong build answers.
    if EXPECTED_DIGEST:
        verify_release(client, previous)
    else:
        log("EXPECTED_DIGEST not set; skipping digest verification")
    health_check(previous)
    if EXPECTED_DIGEST:
        record_release(previous, EXPECTED_DIGEST)


try:
    main()
except ToolError as exc:
    fail(str(exc))
PY
