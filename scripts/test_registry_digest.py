#!/usr/bin/env python3
"""Exercise registry-digest.sh against a mock registry.

Run from the repository root: python3 scripts/test_registry_digest.py
"""

import base64
import os
import subprocess
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCRIPT = os.path.join(ROOT, "scripts", "registry-digest.sh")
USER = "ci-user"
TOKEN = "registry-secret"
REPOSITORY = "cedricziel/workbench"
SHA = "0123456789abcdef0123456789abcdef01234567"
DIGEST = "sha256:" + "c" * 64


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_HEAD(self):
        state = self.server.state
        state["requests"].append(
            {
                "path": self.path,
                "accept": self.headers.get("Accept", ""),
                "authorization": self.headers.get("Authorization"),
            }
        )
        expected = "Basic " + base64.b64encode(f"{USER}:{TOKEN}".encode()).decode()
        if self.headers.get("Authorization") != expected:
            return self._reply(401)
        if self.path != f"/v2/{REPOSITORY}/manifests/{SHA}":
            return self._reply(404)
        return self._reply(200, state["digest"])

    def _reply(self, code, digest=None):
        self.send_response(code)
        if digest is not None:
            self.send_header("Docker-Content-Digest", digest)
        self.send_header("Content-Length", "0")
        self.end_headers()


def run(tag, digest=DIGEST, token=TOKEN):
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.state = {"digest": digest, "requests": []}
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        env = dict(os.environ)
        env.update(
            {
                "REGISTRY": f"127.0.0.1:{server.server_port}",
                "REGISTRY_SCHEME": "http",
                "REGISTRY_USER": USER,
                "REGISTRY_TOKEN": token,
            }
        )
        result = subprocess.run(
            ["bash", SCRIPT, REPOSITORY, tag],
            env=env,
            capture_output=True,
            text=True,
            timeout=30,
        )
    finally:
        server.shutdown()
        server.server_close()
    return result, server.state["requests"]


class RegistryDigestTest(unittest.TestCase):
    def test_prints_digest_and_asks_for_every_manifest_type(self):
        result, requests = run(SHA)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), DIGEST)
        accept = requests[0]["accept"]
        for media_type in (
            "application/vnd.docker.distribution.manifest.v2+json",
            "application/vnd.oci.image.manifest.v1+json",
            "application/vnd.oci.image.index.v1+json",
        ):
            self.assertIn(media_type, accept)

    def test_missing_tag_fails(self):
        result, _ = run("f" * 40)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("not found", result.stderr)

    def test_bad_credentials_fail_without_echoing_them(self):
        result, _ = run(SHA, token="wrong-token")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("HTTP 401", result.stderr)
        self.assertNotIn("wrong-token", result.stdout + result.stderr)

    def test_malformed_digest_fails(self):
        for digest in ("sha256:abc", "md5:" + "c" * 32, "sha256:" + "G" * 64):
            result, _ = run(SHA, digest=digest)
            self.assertNotEqual(result.returncode, 0, digest)
            self.assertIn("no valid Docker-Content-Digest", result.stderr)

    def test_token_never_printed(self):
        result, _ = run(SHA)
        self.assertNotIn(TOKEN, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=2)
