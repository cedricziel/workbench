#!/usr/bin/env python3
"""Exercise registry-retag.sh against a mock registry.

Run from the repository root: python3 scripts/test_registry_retag.py
"""

import base64
import hashlib
import json
import os
import subprocess
import threading
import unittest
from urllib.parse import parse_qs, urlsplit
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCRIPT = os.path.join(ROOT, "scripts", "registry-retag.sh")
USER = "ci-user"
TOKEN = "registry-secret"
REPOSITORY = "cedricziel/workbench"
SHA = "0123456789abcdef0123456789abcdef01234567"
RELEASE = "v0.1.0"
DOCKER_V2 = "application/vnd.docker.distribution.manifest.v2+json"
OCI_INDEX = "application/vnd.oci.image.index.v1+json"
SCHEMA1 = "application/vnd.docker.distribution.manifest.v1+prettyjws"
ISSUED = "issued-bearer-token"
BASIC = "Basic " + base64.b64encode(f"{USER}:{TOKEN}".encode()).decode()


def digest_of(body):
    return "sha256:" + hashlib.sha256(body).hexdigest()


def manifest(seed):
    return json.dumps({"schemaVersion": 2, "seed": seed}).encode()


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def _tag(self):
        prefix = f"/v2/{REPOSITORY}/manifests/"
        return self.path[len(prefix):] if self.path.startswith(prefix) else None

    def _authorized(self):
        expected = f"Bearer {ISSUED}" if self.server.state["bearer"] else BASIC
        return self.headers.get("Authorization") == expected

    def _deny(self, head=False):
        self.send_response(401)
        if self.server.state["bearer"]:
            port = self.server.server_port
            self.send_header(
                "WWW-Authenticate",
                f'Bearer realm="http://127.0.0.1:{port}/token",service="mock"',
            )
        self.send_header("Content-Length", "0")
        self.end_headers()

    def _token(self):
        self.server.state["token_requests"].append(
            {"path": self.path, "authorization": self.headers.get("Authorization")}
        )
        if self.headers.get("Authorization") != BASIC:
            return self._send(401)
        self._send(200, "application/json", body=json.dumps({"token": ISSUED}).encode())

    def _record(self, body=None):
        self.server.state["requests"].append(
            {
                "method": self.command,
                "path": self.path,
                "content_type": self.headers.get("Content-Type"),
                "accept": self.headers.get("Accept", ""),
                "authorization": self.headers.get("Authorization"),
                "body": body,
            }
        )

    def _send(self, code, content_type=None, digest=None, body=b"", head=False):
        self.send_response(code)
        if content_type:
            self.send_header("Content-Type", content_type)
        if digest:
            self.send_header("Docker-Content-Digest", digest)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if not head:
            self.wfile.write(body)

    def _read(self, head):
        self._record()
        if not self._authorized():
            return self._deny(head)
        tag = self._tag()
        entry = self.server.state["tags"].get(tag)
        if entry is None:
            return self._send(404, head=head)
        content_type, body, header_digest = entry
        self._send(200, content_type, header_digest or digest_of(body), body, head)

    def do_GET(self):
        if self.path.startswith("/token?"):
            return self._token()
        self._read(head=False)

    def do_HEAD(self):
        self._read(head=True)

    def do_PUT(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        self._record(body)
        if not self._authorized():
            return self._deny()
        state = self.server.state
        if state["put_status"] != 201:
            return self._send(state["put_status"])
        content_type = self.headers.get("Content-Type")
        state["tags"][self._tag()] = (content_type, body, None)
        self._send(201, digest=state["put_digest"] or digest_of(body))


def run(tags, to=RELEASE, token=TOKEN, put_status=201, put_digest=None, bearer=False):
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.state = {
        "tags": dict(tags),
        "requests": [],
        "token_requests": [],
        "bearer": bearer,
        "put_status": put_status,
        "put_digest": put_digest,
    }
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
            ["bash", SCRIPT, REPOSITORY, SHA, to],
            env=env,
            capture_output=True,
            text=True,
            timeout=60,
        )
    finally:
        server.shutdown()
        server.server_close()
    return result, server.state


def puts(state):
    return [r for r in state["requests"] if r["method"] == "PUT"]


class RegistryRetagTest(unittest.TestCase):
    def assert_copies(self, content_type):
        body = manifest("one")
        result, state = run({SHA: (content_type, body, None)})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), digest_of(body))
        (put,) = puts(state)
        self.assertEqual(put["path"], f"/v2/{REPOSITORY}/manifests/{RELEASE}")
        self.assertEqual(put["content_type"], content_type)
        self.assertEqual(put["body"], body)

    def test_single_docker_manifest_is_copied_byte_for_byte(self):
        self.assert_copies(DOCKER_V2)

    def test_oci_index_is_copied_byte_for_byte_without_touching_children(self):
        self.assert_copies(OCI_INDEX)

    def test_only_the_two_tags_are_addressed(self):
        _, state = run({SHA: (OCI_INDEX, manifest("one"), None)})
        base = f"/v2/{REPOSITORY}/manifests/"
        self.assertEqual(
            {r["path"] for r in state["requests"]}, {base + SHA, base + RELEASE}
        )

    def test_asks_for_every_manifest_type(self):
        _, state = run({SHA: (DOCKER_V2, manifest("one"), None)})
        self.assertEqual(state["requests"][0]["method"], "GET")
        for media_type in (
            "application/vnd.oci.image.index.v1+json",
            "application/vnd.oci.image.manifest.v1+json",
            "application/vnd.docker.distribution.manifest.list.v2+json",
            "application/vnd.docker.distribution.manifest.v2+json",
        ):
            self.assertIn(media_type, state["requests"][0]["accept"])

    def test_missing_source_fails_and_writes_nothing(self):
        result, state = run({})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("not found", result.stderr)
        self.assertEqual(puts(state), [])

    def test_existing_release_tag_with_same_digest_is_not_rewritten(self):
        body = manifest("one")
        result, state = run(
            {SHA: (DOCKER_V2, body, None), RELEASE: (DOCKER_V2, body, None)}
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), digest_of(body))
        self.assertIn("already names", result.stderr)
        self.assertEqual(puts(state), [])

    def test_existing_release_tag_with_another_digest_is_never_moved(self):
        result, state = run(
            {
                SHA: (DOCKER_V2, manifest("one"), None),
                RELEASE: (DOCKER_V2, manifest("two"), None),
            }
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("refusing to move it", result.stderr)
        self.assertEqual(puts(state), [])

    def test_body_that_does_not_hash_to_its_digest_fails(self):
        result, state = run(
            {SHA: (DOCKER_V2, manifest("one"), "sha256:" + "a" * 64)}
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("does not hash to", result.stderr)
        self.assertEqual(puts(state), [])

    def test_malformed_digest_header_fails(self):
        result, state = run({SHA: (DOCKER_V2, manifest("one"), "sha256:abc")})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("no valid Docker-Content-Digest", result.stderr)
        self.assertEqual(puts(state), [])

    def test_unsupported_content_type_fails(self):
        result, state = run({SHA: (SCHEMA1, manifest("one"), None)})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("cannot be retagged", result.stderr)
        self.assertEqual(puts(state), [])

    def test_rejected_put_fails_naming_the_status(self):
        result, _ = run({SHA: (DOCKER_V2, manifest("one"), None)}, put_status=400)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("HTTP 400", result.stderr)

    def test_put_that_stores_another_digest_fails(self):
        result, _ = run(
            {SHA: (DOCKER_V2, manifest("one"), None)}, put_digest="sha256:" + "b" * 64
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("expected", result.stderr)

    def test_bad_credentials_fail_without_echoing_them(self):
        result, _ = run({SHA: (DOCKER_V2, manifest("one"), None)}, token="wrong-token")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("HTTP 401", result.stderr)
        self.assertNotIn("wrong-token", result.stdout + result.stderr)

    def test_bearer_challenge_trades_credentials_for_a_push_token(self):
        body = manifest("one")
        result, state = run({SHA: (DOCKER_V2, body, None)}, bearer=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), digest_of(body))
        self.assertTrue(state["token_requests"])
        for token_request in state["token_requests"]:
            self.assertEqual(token_request["authorization"], BASIC)
            query = parse_qs(urlsplit(token_request["path"]).query)
            self.assertEqual(query["scope"], [f"repository:{REPOSITORY}:pull,push"])
        bearer = f"Bearer {ISSUED}"
        authorized = [p for p in puts(state) if p["authorization"] == bearer]
        self.assertEqual(len(authorized), 1)
        self.assertEqual(state["tags"][RELEASE][1], body)
        self.assertNotIn(ISSUED, result.stdout + result.stderr)

    def test_refused_token_fails_and_writes_nothing(self):
        result, state = run(
            {SHA: (DOCKER_V2, manifest("one"), None)}, token="wrong-token", bearer=True
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("refused a token", result.stderr)
        self.assertNotIn("wrong-token", result.stdout + result.stderr)
        self.assertEqual(puts(state), [])

    def test_token_never_printed(self):
        result, _ = run({SHA: (DOCKER_V2, manifest("one"), None)})
        self.assertNotIn(TOKEN, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=2)
