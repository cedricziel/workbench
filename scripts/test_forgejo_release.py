#!/usr/bin/env python3
"""Exercise forgejo-release.sh against a mock Forgejo API.

Run from the repository root: python3 scripts/test_forgejo_release.py
"""

import json
import os
import subprocess
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCRIPT = os.path.join(ROOT, "scripts", "forgejo-release.sh")
TOKEN = "forgejo-secret"
REPOSITORY = "cedricziel/workbench"
NOTES = "First release.\n\n### Features\n\n- **ui:** a thing (abc1234)\n\"quoted\" \\ é\n"


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def _reply(self, code, body=b"{}"):
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _record(self, body=None):
        self.server.state["requests"].append(
            {
                "method": self.command,
                "path": self.path,
                "authorization": self.headers.get("Authorization"),
                "content_type": self.headers.get("Content-Type"),
                "body": body,
            }
        )

    def do_GET(self):
        state = self.server.state
        self._record()
        if self.headers.get("Authorization") != f"token {TOKEN}":
            return self._reply(401)
        self._reply(state["lookup_status"])

    def do_POST(self):
        state = self.server.state
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        self._record(body)
        if self.headers.get("Authorization") != f"token {TOKEN}":
            return self._reply(401)
        self._reply(state["create_status"], b'{"message":"nope"}')


def run(tag="v0.1.0", lookup_status=404, create_status=201, token=TOKEN, notes=NOTES):
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.state = {
        "requests": [],
        "lookup_status": lookup_status,
        "create_status": create_status,
    }
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory() as tmp:
        path = os.path.join(tmp, "notes.md")
        with open(path, "w") as f:
            f.write(notes)
        try:
            env = dict(os.environ)
            env.update(
                {
                    "FORGEJO_API": f"http://127.0.0.1:{server.server_port}/api/v1",
                    "FORGEJO_REPOSITORY": REPOSITORY,
                    "FORGEJO_TOKEN": token,
                }
            )
            result = subprocess.run(
                ["bash", SCRIPT, tag, path],
                env=env,
                capture_output=True,
                text=True,
                timeout=30,
            )
        finally:
            server.shutdown()
            server.server_close()
    return result, server.state["requests"]


def posts(requests):
    return [r for r in requests if r["method"] == "POST"]


class ForgejoReleaseTest(unittest.TestCase):
    def test_creates_the_release_with_the_notes(self):
        result, requests = run()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("created release v0.1.0", result.stderr)
        self.assertEqual(
            requests[0]["path"], f"/api/v1/repos/{REPOSITORY}/releases/tags/v0.1.0"
        )
        (post,) = posts(requests)
        self.assertEqual(post["path"], f"/api/v1/repos/{REPOSITORY}/releases")
        self.assertEqual(post["authorization"], f"token {TOKEN}")
        self.assertEqual(post["content_type"], "application/json")
        self.assertEqual(
            json.loads(post["body"]),
            {
                "tag_name": "v0.1.0",
                "name": "v0.1.0",
                "body": NOTES,
                "draft": False,
                "prerelease": False,
            },
        )

    def test_existing_release_is_left_unchanged(self):
        result, requests = run(lookup_status=200)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("already exists", result.stderr)
        self.assertEqual(posts(requests), [])

    def test_rejected_create_fails_naming_the_status(self):
        for code in (403, 422):
            result, _ = run(create_status=code)
            self.assertNotEqual(result.returncode, 0, code)
            self.assertIn(f"HTTP {code}", result.stderr)

    def test_failed_lookup_fails_without_creating(self):
        result, requests = run(lookup_status=500)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("HTTP 500", result.stderr)
        self.assertEqual(posts(requests), [])

    def test_bad_token_fails_without_echoing_it(self):
        result, _ = run(token="wrong-token")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("HTTP 401", result.stderr)
        self.assertNotIn("wrong-token", result.stdout + result.stderr)

    def test_bad_tag_is_rejected_before_any_request(self):
        result, requests = run(tag="v1.2")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("must be vX.Y.Z", result.stderr)
        self.assertEqual(requests, [])

    def test_token_never_printed(self):
        result, _ = run()
        self.assertNotIn(TOKEN, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=2)
