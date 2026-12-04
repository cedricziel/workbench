#!/usr/bin/env python3
"""Exercise deploy-truenas.sh against a mock hive MCP server.

Run from the repository root: python3 scripts/test_deploy_truenas.py
"""

import json
import os
import subprocess
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCRIPT = os.path.join(ROOT, "scripts", "deploy-truenas.sh")
REPO = "registry.example/cedricziel/workbench"
IMAGE = f"{REPO}:0123456789abcdef0123456789abcdef01234567"
PREVIOUS_IMAGE = "code.58lab.org/cedricziel/workbench:latest"
COMMIT = "0123456789abcdef0123456789abcdef01234567"
OTHER_COMMIT = "fedcba9876543210fedcba9876543210fedcba98"
DIGEST = "sha256:" + "a" * 64
OTHER_DIGEST = "sha256:" + "b" * 64
API_KEY = "test-key"
FORGEJO_TOKEN = "secret-token"
MODEL_API_KEY = "model-secret"


# `apps(op="containers")` as hive really answers it (captured 2026-12-03): an
# object keyed by container ID, not a list.
REAL_CONTAINERS_ANSWER = {
    "op": "containers",
    "result": {
        "0468f354...": {
            "id": "0468f354...",
            "image": "code.58lab.org/cedricziel/workbench:latest",
            "service_name": "workbench",
            "state": "running",
        },
        "1ea3e013...": {
            "id": "1ea3e013...",
            "image": "postgres:17-alpine",
            "service_name": "postgres",
            "state": "running",
        },
    },
}


def containers_answer(*containers):
    return {
        "op": "containers",
        "result": {
            f"id{n}": {"id": f"id{n}", **container}
            for n, container in enumerate(containers)
        },
    }


class MockState:
    def __init__(self, mode):
        self.mode = mode
        self.session_id = "mock-session"
        self.created = False
        self.job_polls = {}
        self.requests = []
        self.container_image = IMAGE
        self.previous_containers = REAL_CONTAINERS_ANSWER
        self.containers = None
        self.deployed = False
        self.image_tags = [IMAGE]
        self.repo_digests = [f"{REPO}@{DIGEST}"]
        self.unrelated_images = 3
        # Answers to GET /api/health, in order; the last one repeats.
        self.health = [(200, {"status": "ok", "commit": COMMIT})]
        self.health_requests = 0


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def _send_sse(self, payload, session=None):
        body = ("event: message\ndata: " + json.dumps(payload) + "\n\n").encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(body)))
        if session:
            self.send_header("Mcp-Session-Id", session)
        self.end_headers()
        self.wfile.write(body)

    def _send_json(self, code, payload):
        body = json.dumps(payload).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _text_result(self, request_id, value, is_error=False):
        text = value if isinstance(value, str) else json.dumps(value)
        return {
            "jsonrpc": "2.0",
            "id": request_id,
            "result": {
                "content": [{"type": "text", "text": text}],
                "isError": is_error,
            },
        }

    def do_GET(self):
        state = self.server.state
        if self.path != "/api/health":
            return self._send_json(404, {"message": "not found"})
        index = min(state.health_requests, len(state.health) - 1)
        state.health_requests += 1
        code, body = state.health[index]
        if isinstance(body, str):
            raw = body.encode()
            self.send_response(code)
            self.send_header("Content-Type", "text/html")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)
            return
        return self._send_json(code, body)

    def do_POST(self):
        state = self.server.state
        if self.path != "/mcp":
            return self._send_json(404, {"message": "not found"})

        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length) if length else b"{}"
        try:
            body = json.loads(raw)
        except json.JSONDecodeError:
            return self._send_json(400, {"message": "invalid JSON"})

        state.requests.append(
            {
                "authorization": self.headers.get("Authorization"),
                "accept": self.headers.get("Accept"),
                "session": self.headers.get("Mcp-Session-Id"),
                "body": body,
            }
        )

        if state.mode == "unauthorized":
            return self._send_json(401, {"message": "unauthorized"})
        if self.headers.get("Authorization") != f"Bearer {API_KEY}":
            return self._send_json(401, {"message": "unauthorized"})

        if body.get("method") == "initialize":
            return self._send_sse(
                {
                    "jsonrpc": "2.0",
                    "id": body.get("id"),
                    "result": {
                        "protocolVersion": "2025-06-18",
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "mock", "version": "1"},
                    },
                },
                session=state.session_id,
            )

        if body.get("method") != "tools/call":
            return self._send_json(400, {"message": "unsupported method"})
        if self.headers.get("Mcp-Session-Id") != state.session_id:
            return self._send_json(400, {"message": "missing session"})

        params = body.get("params") or {}
        name = params.get("name")
        arguments = params.get("arguments") or {}
        request_id = body.get("id")

        if name == "apps":
            if state.mode == "denied":
                return self._send_sse(
                    self._text_result(request_id, "permission denied", is_error=True)
                )
            if state.mode == "missing" and not state.created:
                return self._send_sse(
                    self._text_result(
                        request_id,
                        f"ENOENT: app '{arguments.get('name')}' not found",
                        is_error=True,
                    )
                )
            if arguments.get("op") == "containers":
                if not state.deployed:
                    answer = state.previous_containers
                elif state.containers is not None:
                    answer = state.containers
                else:
                    answer = containers_answer(
                        {
                            "service_name": "postgres",
                            "state": "running",
                            "image": "postgres:17-alpine",
                        },
                        {
                            "service_name": "workbench",
                            "state": "running",
                            "image": state.container_image,
                        },
                    )
                return self._send_sse(self._text_result(request_id, answer))
            return self._send_sse(
                self._text_result(
                    request_id,
                    {
                        "op": "show",
                        "result": {"name": "workbench", "state": "RUNNING"},
                    },
                )
            )

        if name == "app_update_config":
            return self._send_sse(
                self._text_result(
                    request_id,
                    {"job_id": 300, "method": "app.update_config", "target": "workbench"},
                )
            )

        if name == "app_pull_images":
            return self._send_sse(
                self._text_result(
                    request_id,
                    {"job_id": 100, "method": "app.pull_images", "target": "workbench"},
                )
            )

        if name == "call_method" and arguments.get("method") == "app.image.query":
            images = [
                {"repo_tags": [f"{REPO}:other{n}"], "repo_digests": []}
                for n in range(state.unrelated_images)
            ]
            if state.image_tags:
                images.append(
                    {
                        "repo_tags": state.image_tags,
                        "repo_digests": state.repo_digests,
                    }
                )
            return self._send_sse(self._text_result(request_id, images))

        if name == "call_method":
            state.deployed = True
            state.created = True
            return self._send_sse(
                self._text_result(request_id, {"job_id": 200, "method": "app.create"})
            )

        if name == "jobs":
            job_id = arguments.get("job_id")
            state.job_polls[job_id] = state.job_polls.get(job_id, 0) + 1
            if state.mode == "job_failed" and job_id == 100:
                job = {"id": 100, "state": "FAILED", "error": "pull failed"}
            elif state.job_polls[job_id] == 1:
                job = {"id": job_id, "state": "RUNNING"}
            else:
                job = {"id": job_id, "state": "SUCCESS"}
            return self._send_sse(
                self._text_result(request_id, {"op": "show", "job": job})
            )

        return self._send_json(400, {"message": f"unknown tool {name}"})


def run_script(
    mode,
    expected_digest=None,
    configure=None,
    summary_path=None,
    expected_commit=None,
    public_url=False,
    timeout="10",
    factory_repository="cedricziel/workbench",
):
    state = MockState(mode)
    if configure:
        configure(state)
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.state = state
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        env = dict(os.environ)
        env.update(
            {
                "TRUENAS_API_KEY": API_KEY,
                "WORKBENCH_DEPLOY_URL": f"http://127.0.0.1:{server.server_port}/mcp",
                "IMAGE": IMAGE,
                "APP_NAME": "workbench",
                "WORKBENCH_PORT": "30087",
                "DEPLOY_TIMEOUT": timeout,
                "WORKBENCH_FORGEJO_HOST": "https://code.example",
                "WORKBENCH_FORGEJO_OWNER": "cedric",
                "WORKBENCH_FORGEJO_REPO_PREFIX": "workbench-",
                "WORKBENCH_FORGEJO_TOKEN": FORGEJO_TOKEN,
                "WORKBENCH_MODEL_BASE_URL": "https://ai.example/v1",
                "WORKBENCH_MODEL": "test-model",
                "WORKBENCH_MODEL_API_KEY": MODEL_API_KEY,
                "WORKBENCH_MODEL_TIMEOUT": "45",
            }
        )
        env.pop("WORKBENCH_FACTORY_REPOSITORY", None)
        if factory_repository is not None:
            env["WORKBENCH_FACTORY_REPOSITORY"] = factory_repository
        env.pop("WORKBENCH_PUBLIC_URL", None)
        env.pop("EXPECTED_DIGEST", None)
        env.pop("EXPECTED_COMMIT", None)
        env.pop("GITHUB_STEP_SUMMARY", None)
        if public_url:
            env["WORKBENCH_PUBLIC_URL"] = f"http://127.0.0.1:{server.server_port}"
        if expected_commit:
            env["EXPECTED_COMMIT"] = expected_commit
        if expected_digest:
            env["EXPECTED_DIGEST"] = expected_digest
        if summary_path:
            env["GITHUB_STEP_SUMMARY"] = summary_path
        result = subprocess.run(
            ["bash", SCRIPT],
            env=env,
            capture_output=True,
            text=True,
            timeout=60,
        )
    finally:
        server.shutdown()
        server.server_close()
    return result, state


def tool_calls(state, name):
    return [
        request["body"]["params"]["arguments"]
        for request in state.requests
        if request["body"].get("params", {}).get("name") == name
    ]


class DeployScriptTest(unittest.TestCase):
    def test_creates_missing_app(self):
        result, state = run_script("missing")
        self.assertEqual(result.returncode, 0, result.stderr)

        methods = [request["body"].get("method") for request in state.requests]
        self.assertEqual(methods[0], "initialize")
        for request in state.requests:
            self.assertEqual(request["authorization"], f"Bearer {API_KEY}")
            self.assertIn("application/json", request["accept"])
            self.assertIn("text/event-stream", request["accept"])
        for request in state.requests[1:]:
            self.assertEqual(request["session"], "mock-session")

        self.assertFalse(tool_calls(state, "app_pull_images"))
        self.assertFalse(tool_calls(state, "app_update_config"))
        calls = tool_calls(state, "call_method")
        self.assertEqual(len(calls), 1)
        self.assertEqual(calls[0]["method"], "app.create")
        payload = calls[0]["params"][0]
        self.assertEqual(payload["app_name"], "workbench")
        self.assertTrue(payload["custom_app"])

        config = payload["custom_compose_config"]
        service = config["services"]["workbench"]
        self.assertEqual(service["image"], IMAGE)
        self.assertEqual(service["ports"], ["30087:8787"])
        self.assertEqual(service["volumes"], ["workbench-data:/data"])
        self.assertEqual(service["environment"]["WORKBENCH_DATA_DIR"], "/data")
        self.assertEqual(
            service["environment"]["WORKBENCH_FORGEJO_HOST"], "https://code.example"
        )
        self.assertEqual(
            service["environment"]["WORKBENCH_FORGEJO_OWNER"], "cedric"
        )
        self.assertEqual(
            service["environment"]["WORKBENCH_FORGEJO_REPO_PREFIX"], "workbench-"
        )
        self.assertEqual(
            service["environment"]["WORKBENCH_FORGEJO_TOKEN"], FORGEJO_TOKEN
        )
        self.assertEqual(
            service["environment"]["WORKBENCH_MODEL_BASE_URL"],
            "https://ai.example/v1",
        )
        self.assertEqual(service["environment"]["WORKBENCH_MODEL"], "test-model")
        self.assertEqual(
            service["environment"]["WORKBENCH_MODEL_API_KEY"], MODEL_API_KEY
        )
        self.assertEqual(service["environment"]["WORKBENCH_MODEL_TIMEOUT"], "45")
        self.assertEqual(
            service["environment"]["WORKBENCH_FACTORY_REPOSITORY"],
            "cedricziel/workbench",
        )
        self.assertIn("/api/health", " ".join(service["healthcheck"]["test"]))
        self.assertIn("workbench-data", config["volumes"])
        self.assertIn("workbench-db", config["volumes"])

        database = config["services"]["postgres"]
        self.assertEqual(database["image"], "postgres:17-alpine")
        self.assertEqual(database["environment"]["POSTGRES_DB"], "workbench")
        self.assertEqual(
            service["environment"]["WORKBENCH_DATABASE_URL"],
            "postgres://workbench:workbench@postgres:5432/workbench",
        )
        self.assertEqual(
            service["depends_on"]["postgres"]["condition"], "service_healthy"
        )
        self.assertNotIn("postgres://workbench:workbench@postgres", result.stdout)
        self.assertNotIn("postgres://workbench:workbench@postgres", result.stderr)

        self.assertTrue(tool_calls(state, "jobs"))
        self.assertNotIn(API_KEY, result.stdout + result.stderr)
        self.assertNotIn(FORGEJO_TOKEN, result.stdout + result.stderr)
        self.assertNotIn(MODEL_API_KEY, result.stdout + result.stderr)

    def test_factory_repository_is_empty_when_unset(self):
        result, state = run_script("missing", factory_repository=None)
        self.assertEqual(result.returncode, 0, result.stderr)
        payload = tool_calls(state, "call_method")[0]["params"][0]
        environment = payload["custom_compose_config"]["services"]["workbench"][
            "environment"
        ]
        self.assertEqual(environment["WORKBENCH_FACTORY_REPOSITORY"], "")

    def test_redeploys_existing_app(self):
        result, state = run_script("existing")
        self.assertEqual(result.returncode, 0, result.stderr)

        calls = tool_calls(state, "app_pull_images")
        self.assertEqual(calls, [{"target": "workbench", "redeploy": True}])
        updates = [
            call
            for call in tool_calls(state, "call_method")
            if call.get("method") == "app.update"
        ]
        self.assertEqual(len(updates), 1)
        app_name, update = updates[0]["params"]
        self.assertEqual(app_name, "workbench")
        self.assertEqual(update["values"], {})
        environment = update["custom_compose_config"]["services"]["workbench"]["environment"]
        self.assertEqual(environment["WORKBENCH_MODEL"], "test-model")
        self.assertEqual(environment["WORKBENCH_MODEL_API_KEY"], MODEL_API_KEY)
        self.assertFalse(tool_calls(state, "app_update_config"))
        self.assertTrue(tool_calls(state, "jobs"))

    def test_failed_job_aborts(self):
        result, _ = run_script("job_failed")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("ended FAILED", result.stderr)
        self.assertIn("pull failed", result.stderr)

    def test_tool_error_other_than_enoent_aborts(self):
        result, _ = run_script("denied")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("permission denied", result.stderr)

    def test_rejects_bad_api_key(self):
        result, _ = run_script("unauthorized")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("HTTP 401", result.stderr)

    def test_requires_api_key(self):
        env = self._base_env()
        env.pop("TRUENAS_API_KEY")
        result = self._run_direct(env)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("set TRUENAS_API_KEY", result.stderr)

    def test_requires_image(self):
        env = self._base_env()
        env.pop("IMAGE")
        result = self._run_direct(env)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("set IMAGE", result.stderr)

    def test_rejects_bad_port(self):
        env = self._base_env()
        env["WORKBENCH_PORT"] = "not-a-port"
        result = self._run_direct(env)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("WORKBENCH_PORT must be numeric", result.stderr)

    def test_rejects_bad_app_name(self):
        env = self._base_env()
        env["APP_NAME"] = "Workbench App"
        result = self._run_direct(env)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("APP_NAME must be lowercase", result.stderr)

    def test_logs_previous_image(self):
        result, _ = run_script("existing")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"previous image: {PREVIOUS_IMAGE}", result.stderr)

    def test_previous_image_comes_from_the_running_container(self):
        def configure(state):
            state.previous_containers = containers_answer(
                {"service_name": "postgres", "state": "running", "image": "pg"},
                {
                    "service_name": "workbench",
                    "state": "running",
                    "image": f"{REPO}:feedface",
                },
            )

        result, _ = run_script("existing", DIGEST, configure)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"previous image: {REPO}:feedface", result.stderr)

    def test_previous_image_unknown_without_running_container(self):
        def configure(state):
            state.previous_containers = containers_answer()

        result, _ = run_script("existing", configure=configure)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("previous image: unknown", result.stderr)

    def test_real_containers_answer_yields_previous_image(self):
        result, state = run_script("existing", DIGEST)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(state.previous_containers, REAL_CONTAINERS_ANSWER)
        self.assertIn(
            "previous image: code.58lab.org/cedricziel/workbench:latest",
            result.stderr,
        )

    def test_previous_image_read_before_update(self):
        _, state = run_script("existing")
        order = [
            (request["body"]["params"]["name"], request["body"]["params"]["arguments"])
            for request in state.requests
            if request["body"].get("method") == "tools/call"
        ]
        config = next(
            i
            for i, (n, a) in enumerate(order)
            if n == "apps" and a.get("op") == "containers"
        )
        update = next(
            i
            for i, (n, a) in enumerate(order)
            if n == "call_method" and a.get("method") == "app.update"
        )
        self.assertLess(config, update)

    def test_first_install_has_no_previous_image(self):
        result, _ = run_script("missing")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("previous image: none (first install)", result.stderr)

    def test_unset_digest_skips_verification(self):
        result, state = run_script("existing")
        self.assertEqual(result.returncode, 0, result.stderr)
        # Only the pre-deploy read of the previous image, no verification read.
        self.assertEqual(
            len([c for c in tool_calls(state, "apps") if c.get("op") == "containers"]),
            1,
        )
        self.assertFalse(
            [
                c
                for c in tool_calls(state, "call_method")
                if c.get("method") == "app.image.query"
            ]
        )
        self.assertIn("skipping digest verification", result.stderr)

    def test_matching_digest_passes(self):
        with tempfile.TemporaryDirectory() as tmp:
            summary = os.path.join(tmp, "summary.md")
            result, _ = run_script("existing", DIGEST, summary_path=summary)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn(
                f"deploy: verified {IMAGE} running with digest {DIGEST}", result.stderr
            )
            with open(summary) as handle:
                text = handle.read()
        self.assertIn(IMAGE, text)
        self.assertIn(DIGEST, text)
        self.assertIn(PREVIOUS_IMAGE, text)

    def test_matching_digest_passes_on_first_install(self):
        result, _ = run_script("missing", DIGEST)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("verified", result.stderr)

    def test_digest_mismatch_fails(self):
        result, _ = run_script("existing", OTHER_DIGEST)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("digest mismatch", result.stderr)
        self.assertIn(f"expected {OTHER_DIGEST}", result.stderr)
        self.assertIn(DIGEST, result.stderr)
        self.assertIn(f"previous image was {PREVIOUS_IMAGE}", result.stderr)
        self.assertNotIn("verified", result.stderr)

    def test_digest_of_another_repository_fails(self):
        def configure(state):
            state.repo_digests = [f"registry.example/other/image@{DIGEST}"]

        result, _ = run_script("existing", DIGEST, configure)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("digest mismatch", result.stderr)

    def test_container_image_mismatch_fails(self):
        def configure(state):
            state.container_image = f"{REPO}:latest"

        result, _ = run_script("existing", DIGEST, configure)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(f"expected {IMAGE!r}", result.stderr)
        self.assertIn(f"previous image was {PREVIOUS_IMAGE}", result.stderr)

    def test_missing_workbench_container_fails(self):
        def configure(state):
            state.containers = containers_answer(
                {"service_name": "postgres", "state": "running", "image": "pg"}
            )

        result, _ = run_script("existing", DIGEST, configure)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("exactly one running 'workbench' container", result.stderr)

    def test_stopped_workbench_container_fails(self):
        def configure(state):
            state.containers = containers_answer(
                {"service_name": "workbench", "state": "exited", "image": IMAGE}
            )

        result, _ = run_script("existing", DIGEST, configure)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("exactly one running 'workbench' container", result.stderr)

    def test_duplicate_workbench_containers_fail(self):
        def configure(state):
            state.containers = containers_answer(
                {"service_name": "workbench", "state": "running", "image": IMAGE},
                {"service_name": "workbench", "state": "running", "image": IMAGE},
            )

        result, _ = run_script("existing", DIGEST, configure)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("exactly one running 'workbench' container", result.stderr)

    def test_image_missing_on_hive_fails_closed(self):
        def configure(state):
            state.image_tags = []

        result, _ = run_script("existing", DIGEST, configure)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("no local image tagged", result.stderr)
        self.assertIn(f"previous image was {PREVIOUS_IMAGE}", result.stderr)

    def test_image_without_digests_fails_closed(self):
        def configure(state):
            state.repo_digests = []

        result, _ = run_script("existing", DIGEST, configure)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("none reported", result.stderr)

    def test_secrets_never_printed_when_verifying(self):
        for digest in (DIGEST, OTHER_DIGEST):
            result, _ = run_script("existing", digest)
            output = result.stdout + result.stderr
            for secret in (API_KEY, FORGEJO_TOKEN, MODEL_API_KEY):
                self.assertNotIn(secret, output)

    def test_rejects_malformed_expected_digest(self):
        for value in ("latest", "sha256:abc", "sha256:" + "G" * 64, DIGEST + "0"):
            env = self._base_env()
            env["EXPECTED_DIGEST"] = value
            result = self._run_direct(env)
            self.assertNotEqual(result.returncode, 0, value)
            self.assertIn("EXPECTED_DIGEST must be sha256:<64 hex>", result.stderr)

    def test_matching_commit_passes(self):
        with tempfile.TemporaryDirectory() as tmp:
            summary = os.path.join(tmp, "summary.md")
            result, state = run_script(
                "existing",
                DIGEST,
                summary_path=summary,
                expected_commit=COMMIT,
                public_url=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            with open(summary) as handle:
                text = handle.read()
        self.assertIn(f"reports commit {COMMIT}", result.stderr)
        self.assertEqual(state.health_requests, 1)
        self.assertIn(f"- commit: `{COMMIT}`", text)

    def test_health_converges_to_the_new_commit(self):
        def old_then_new(state):
            state.health = [
                (200, {"status": "ok", "commit": OTHER_COMMIT}),
                (200, {"status": "ok", "commit": COMMIT}),
            ]

        result, state = run_script(
            "existing",
            DIGEST,
            configure=old_then_new,
            expected_commit=COMMIT,
            public_url=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(state.health_requests, 2)

    def test_commit_mismatch_fails(self):
        def old_only(state):
            state.health = [(200, {"status": "ok", "commit": OTHER_COMMIT})]

        result, _ = run_script(
            "existing",
            DIGEST,
            configure=old_only,
            expected_commit=COMMIT,
            public_url=True,
            timeout="1",
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(f"reported commit {OTHER_COMMIT} after 1s", result.stderr)
        self.assertIn(f"expected commit {COMMIT}", result.stderr)
        self.assertIn(f"previous image was {PREVIOUS_IMAGE}", result.stderr)

    def test_health_without_commit_fails(self):
        def legacy(state):
            state.health = [(200, {"status": "ok", "projects": 1, "attempts": 0})]

        result, _ = run_script(
            "existing",
            DIGEST,
            configure=legacy,
            expected_commit=COMMIT,
            public_url=True,
            timeout="1",
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("reported no commit field", result.stderr)

    def test_non_json_health_fails(self):
        def login_page(state):
            state.health = [(200, "<html>sign in</html>")]

        result, _ = run_script(
            "existing",
            DIGEST,
            configure=login_page,
            expected_commit=COMMIT,
            public_url=True,
            timeout="1",
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("reported a non-JSON body", result.stderr)

    def test_unhealthy_health_fails(self):
        def down(state):
            state.health = [(502, {"error": "bad gateway"})]

        result, _ = run_script(
            "existing",
            DIGEST,
            configure=down,
            expected_commit=COMMIT,
            public_url=True,
            timeout="1",
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("reported HTTP 502", result.stderr)

    def test_digest_is_checked_before_health(self):
        result, state = run_script(
            "existing",
            OTHER_DIGEST,
            expected_commit=COMMIT,
            public_url=True,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("digest mismatch", result.stderr)
        self.assertEqual(state.health_requests, 0)

    def test_expected_commit_requires_public_url(self):
        env = self._base_env()
        env["EXPECTED_COMMIT"] = COMMIT
        result = self._run_direct(env)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("EXPECTED_COMMIT needs WORKBENCH_PUBLIC_URL", result.stderr)

    def test_rejects_malformed_expected_commit(self):
        for value in ("main", COMMIT[:7], COMMIT + "0", COMMIT.upper()):
            env = self._base_env()
            env["EXPECTED_COMMIT"] = value
            env["WORKBENCH_PUBLIC_URL"] = "http://127.0.0.1:1"
            result = self._run_direct(env)
            self.assertNotEqual(result.returncode, 0, value)
            self.assertIn("EXPECTED_COMMIT must be a 40-character", result.stderr)

    def test_plain_health_check_without_expected_commit(self):
        def any_body(state):
            state.health = [(200, "not json")]

        result, state = run_script(
            "existing", DIGEST, configure=any_body, public_url=True
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("health check passed", result.stderr)
        self.assertEqual(state.health_requests, 1)

    def test_secrets_never_printed_when_checking_commit(self):
        result, _ = run_script(
            "existing", DIGEST, expected_commit=COMMIT, public_url=True
        )
        output = result.stdout + result.stderr
        for secret in (API_KEY, FORGEJO_TOKEN, MODEL_API_KEY):
            self.assertNotIn(secret, output)

    def _base_env(self):
        env = dict(os.environ)
        for variable in (
            "TRUENAS_API_KEY",
            "IMAGE",
            "WORKBENCH_PORT",
            "APP_NAME",
            "WORKBENCH_DEPLOY_URL",
            "WORKBENCH_PUBLIC_URL",
            "EXPECTED_DIGEST",
            "EXPECTED_COMMIT",
        ):
            env.pop(variable, None)
        env["TRUENAS_API_KEY"] = API_KEY
        env["IMAGE"] = IMAGE
        return env

    def _run_direct(self, env):
        return subprocess.run(
            ["bash", SCRIPT], env=env, capture_output=True, text=True, timeout=10
        )


if __name__ == "__main__":
    unittest.main(verbosity=2)
