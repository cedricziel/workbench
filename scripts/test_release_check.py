#!/usr/bin/env python3
"""Exercise release-check.sh against temporary git repositories.

Run from the repository root: python3 scripts/test_release_check.py
"""

import os
import subprocess
import tempfile
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCRIPT = os.path.join(ROOT, "scripts", "release-check.sh")
GIT_ENV = {
    "GIT_AUTHOR_NAME": "t",
    "GIT_AUTHOR_EMAIL": "t@example.com",
    "GIT_COMMITTER_NAME": "t",
    "GIT_COMMITTER_EMAIL": "t@example.com",
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_CONFIG_SYSTEM": os.devnull,
}


def cargo(version, section="workspace.package"):
    return f'[workspace]\nmembers = []\n\n[{section}]\nversion = "{version}"\nedition = "2021"\n'


class Repo:
    def __init__(self, path):
        self.path = path
        self.git("init", "-q", "-b", "main")

    def git(self, *args):
        env = dict(os.environ)
        env.update(GIT_ENV)
        out = subprocess.run(
            ["git", *args], cwd=self.path, env=env, capture_output=True, text=True
        )
        assert out.returncode == 0, out.stderr
        return out.stdout.strip()

    def commit(self, version, section="workspace.package"):
        with open(os.path.join(self.path, "Cargo.toml"), "w") as f:
            f.write(cargo(version, section))
        self.git("add", "Cargo.toml")
        self.git("commit", "-q", "--allow-empty", "-m", f"version {version}")
        return self.git("rev-parse", "HEAD")

    def file(self, path, text):
        full = os.path.join(self.path, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w") as f:
            f.write(text)
        self.git("add", path)
        self.git("commit", "-q", "-m", f"add {path}")
        return self.git("rev-parse", "HEAD")

    def publish_main(self):
        self.git("update-ref", "refs/remotes/origin/main", "main")

    def check(self, tag, *extra):
        return subprocess.run(
            ["bash", SCRIPT, tag, *extra],
            cwd=self.path,
            capture_output=True,
            text=True,
            timeout=30,
        )


class ReleaseCheckTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = Repo(self.tmp.name)

    def test_matching_tag_on_main_prints_the_commit(self):
        sha = self.repo.commit("0.1.0")
        self.repo.publish_main()
        self.repo.git("tag", "v0.1.0")
        result = self.repo.check("v0.1.0")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), sha)

    def test_annotated_tag_prints_the_commit_not_the_tag_object(self):
        sha = self.repo.commit("0.1.0")
        self.repo.publish_main()
        self.repo.git("tag", "-a", "v0.1.0", "-m", "v0.1.0")
        result = self.repo.check("v0.1.0")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), sha)

    def test_version_mismatch_fails_naming_both(self):
        self.repo.commit("0.1.0")
        self.repo.publish_main()
        self.repo.git("tag", "v0.2.0")
        result = self.repo.check("v0.2.0")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("v0.2.0", result.stderr)
        self.assertIn("workspace version 0.1.0", result.stderr)

    def test_bad_tag_formats_fail(self):
        self.repo.commit("0.1.0")
        self.repo.publish_main()
        for tag in ("v1.2", "0.1.0", "v01.2.3", "v1.2.3-rc1", "v1.2.3;x", "v"):
            result = self.repo.check(tag)
            self.assertNotEqual(result.returncode, 0, tag)
            self.assertIn("must be vX.Y.Z", result.stderr, tag)

    def test_tag_not_on_main_fails(self):
        self.repo.commit("0.1.0")
        self.repo.publish_main()
        self.repo.git("checkout", "-q", "-b", "feature")
        self.repo.commit("0.1.0")
        self.repo.git("tag", "v0.1.0")
        result = self.repo.check("v0.1.0")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("is not on origin/main", result.stderr)

    def test_version_is_read_at_the_tagged_commit(self):
        self.repo.commit("0.1.0")
        self.repo.git("tag", "v0.1.0")
        self.repo.commit("0.2.0")
        self.repo.publish_main()
        result = self.repo.check("v0.1.0")
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_version_outside_workspace_package_is_ignored(self):
        self.repo.commit("0.1.0", section="package")
        self.repo.publish_main()
        self.repo.git("tag", "v0.1.0")
        result = self.repo.check("v0.1.0")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("cannot read [workspace.package] version", result.stderr)

    def test_missing_tag_fails(self):
        self.repo.commit("0.1.0")
        self.repo.publish_main()
        result = self.repo.check("v0.1.0")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("does not exist", result.stderr)

    def test_missing_main_ref_fails(self):
        self.repo.commit("0.1.0")
        self.repo.git("tag", "v0.1.0")
        result = self.repo.check("v0.1.0")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("fetch full history", result.stderr)

    def test_main_ref_can_be_named(self):
        sha = self.repo.commit("0.1.0")
        self.repo.git("tag", "v0.1.0")
        result = self.repo.check("v0.1.0", "main")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), sha)

    def test_release_log_is_required_from_v0_3_0(self):
        self.repo.commit("0.3.0")
        self.repo.publish_main()
        self.repo.git("tag", "v0.3.0")
        result = self.repo.check("v0.3.0")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("docs/releases/v0.3.0.md", result.stderr)

    def test_release_log_is_read_at_the_tagged_commit(self):
        self.repo.commit("0.3.0")
        self.repo.git("tag", "v0.3.0")
        self.repo.file("docs/releases/v0.3.0.md", "# v0.3.0\n")
        self.repo.publish_main()
        result = self.repo.check("v0.3.0")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("docs/releases/v0.3.0.md", result.stderr)

    def test_release_log_present_passes_and_prints_the_commit(self):
        self.repo.commit("0.3.0")
        sha = self.repo.file("docs/releases/v0.3.0.md", "# v0.3.0\n")
        self.repo.publish_main()
        self.repo.git("tag", "v0.3.0")
        result = self.repo.check("v0.3.0")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), sha)

    def release_v0_3_0_then_commit_0_4_0(self, notes):
        self.repo.commit("0.3.0")
        self.repo.file("docs/releases/v0.3.0.md", notes)
        self.repo.git("tag", "v0.3.0")
        self.repo.commit("0.4.0")
        self.repo.file("docs/releases/v0.4.0.md", "# v0.4.0\n")
        self.repo.publish_main()
        self.repo.git("tag", "v0.4.0")

    def test_previous_release_log_without_live_verification_fails(self):
        self.release_v0_3_0_then_commit_0_4_0("# v0.3.0\n")
        result = self.repo.check("v0.4.0")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("v0.3.0", result.stderr)
        self.assertIn("## Live verification", result.stderr)

    def test_previous_release_log_with_live_verification_passes(self):
        self.release_v0_3_0_then_commit_0_4_0(
            "# v0.3.0\n\n## Live verification\n\nverified\n"
        )
        result = self.repo.check("v0.4.0")
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_pre_convention_tag_needs_no_release_log(self):
        sha = self.repo.commit("0.2.0")
        self.repo.publish_main()
        self.repo.git("tag", "v0.2.0")
        result = self.repo.check("v0.2.0")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), sha)


if __name__ == "__main__":
    unittest.main(verbosity=2)
