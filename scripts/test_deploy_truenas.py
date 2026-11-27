#!/usr/bin/env python3
"""Exercise deploy-truenas.sh against a mock TrueNAS API.

Run from the repository root: python3 scripts/test_deploy_truenas.py
"""

import json
import os
import subprocess
import sys
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCRIPT = os.path.join(ROOT, "scripts", "deploy-truenas.sh")
IMAGE = "registry.example/cedricziel/workbench:latest"


class MockState:
    def __init__(self, mode):
        self.mode = mode
        self.exists = mode == "existing"
        self.requests = []


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def _send(self, code, payload=None):
        body = b"" if payload is None else json.dumps(payload).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _record(self, body):
        self.server.state.requests.append(
            {
                "method": self.command,
                "path": self.path,
                "authorization": self.headers.get("Authorization"),
                "body": json.loads(body) if body else None,
            }
        )

    def do_GET(self):
        state = self.server.state
        if state.mode == "unauthorized":
            return self._send(401, {"message": "unauthorized"})
        if self.path == "/api/v2.0/app/id/workbench":
            if not state.exists:
                return self._send(404, {"message": "not found"})
            return self._send(
                200,
                {"id": "workbench", "name": "workbench", "state": "RUNNING"},
            )
        return self._send(404, {"message": "not found"})

    def do_POST(self):
        state = self.server.state
        length = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(length) if length else b""
        self._record(body)

        if self.path == "/api/v2.0/app":
            state.exists = True
            return self._send(200, {"id": "workbench"})
        if self.path == "/api/v2.0/app/id/workbench/redeploy":
            return self._send(200, None)
        return self._send(404, {"message": "not found"})


def run_script(mode):
    state = MockState(mode)
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.state = state
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        env = dict(os.environ)
        env.update(
            {
                "TRUENAS_URL": f"http://127.0.0.1:{server.server_port}",
                "TRUENAS_API_KEY": "test-key",
                "IMAGE": IMAGE,
                "APP_NAME": "workbench",
                "WORKBENCH_PORT": "30087",
                "DEPLOY_TIMEOUT": "10",
            }
        )
        env.pop("WORKBENCH_PUBLIC_URL", None)
        result = subprocess.run(
            ["bash", SCRIPT],
            env=env,
            capture_output=True,
            text=True,
            timeout=30,
        )
    finally:
        server.shutdown()
        server.server_close()
    return result, state


class DeployScriptTest(unittest.TestCase):
    def test_creates_missing_app(self):
        result, state = run_script("missing")
        self.assertEqual(result.returncode, 0, result.stderr)

        create = next(
            request for request in state.requests if request["path"] == "/api/v2.0/app"
        )
        self.assertEqual(create["authorization"], "Bearer test-key")
        payload = create["body"]
        self.assertTrue(payload["custom_app"])
        self.assertEqual(payload["app_name"], "workbench")
        compose = payload["custom_compose_config_string"]
        self.assertIn(f"image: {IMAGE}", compose)
        self.assertIn('"30087:8787"', compose)
        self.assertIn("workbench-data:/data", compose)

    def test_redeploys_existing_app(self):
        result, state = run_script("existing")
        self.assertEqual(result.returncode, 0, result.stderr)

        paths = [request["path"] for request in state.requests]
        self.assertNotIn("/api/v2.0/app", paths)
        self.assertIn("/api/v2.0/app/id/workbench/redeploy", paths)
        redeploy = next(
            request
            for request in state.requests
            if request["path"].endswith("/redeploy")
        )
        self.assertIsNone(redeploy["body"])

    def test_rejects_bad_api_key(self):
        result, _ = run_script("unauthorized")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("rejected the API key", result.stderr)

    def test_requires_image(self):
        env = dict(os.environ)
        env.update(
            {
                "TRUENAS_URL": "http://127.0.0.1:1",
                "TRUENAS_API_KEY": "test-key",
            }
        )
        env.pop("IMAGE", None)
        result = subprocess.run(
            ["bash", SCRIPT], env=env, capture_output=True, text=True, timeout=10
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("set IMAGE", result.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=2)
