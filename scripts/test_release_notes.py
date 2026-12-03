#!/usr/bin/env python3
"""Exercise release-notes.sh against temporary git repositories.

Run from the repository root: python3 scripts/test_release_notes.py
"""

import os
import subprocess
import tempfile
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCRIPT = os.path.join(ROOT, "scripts", "release-notes.sh")
GIT_ENV = {
    "GIT_AUTHOR_NAME": "t",
    "GIT_AUTHOR_EMAIL": "t@example.com",
    "GIT_COMMITTER_NAME": "t",
    "GIT_COMMITTER_EMAIL": "t@example.com",
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_CONFIG_SYSTEM": os.devnull,
}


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

    def commit(self, message):
        self.git("commit", "-q", "--allow-empty", "-m", message)
        return self.git("rev-parse", "--short=7", "HEAD")

    def notes(self, tag):
        return subprocess.run(
            ["bash", SCRIPT, tag],
            cwd=self.path,
            capture_output=True,
            text=True,
            timeout=30,
        )


class ReleaseNotesTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = Repo(self.tmp.name)

    def release(self, tag="v0.1.0"):
        self.repo.git("tag", tag)
        result = self.repo.notes(tag)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def test_no_previous_tag_covers_all_history(self):
        root = self.repo.commit("feat: first thing")
        head = self.repo.commit("fix: second thing")
        out = self.release()
        self.assertTrue(
            out.startswith(f"First release: every change up to {head}."), out
        )
        self.assertIn(f"- first thing ({root})", out)

    def test_previous_tag_limits_the_range(self):
        self.repo.commit("feat: old thing")
        self.repo.git("tag", "v0.1.0")
        new = self.repo.commit("feat: new thing")
        out = self.release("v0.2.0")
        self.assertTrue(out.startswith("Changes since v0.1.0."), out)
        self.assertIn(f"- new thing ({new})", out)
        self.assertNotIn("old thing", out)

    def test_types_map_to_sections_in_order_with_scopes(self):
        self.repo.commit("feat(api): add route")
        self.repo.commit("fix: close leak")
        self.repo.commit("perf(core): faster scan")
        self.repo.commit("revert: undo change")
        self.repo.commit("whatever happened here")
        out = self.release()
        headings = [l for l in out.splitlines() if l.startswith("### ")]
        self.assertEqual(
            headings,
            [
                "### Features",
                "### Fixes",
                "### Performance",
                "### Reverts",
                "### Other changes",
            ],
        )
        self.assertIn("- **api:** add route (", out)
        self.assertIn("- **core:** faster scan (", out)
        self.assertIn("- whatever happened here (", out)

    def test_breaking_changes_appear_only_under_breaking(self):
        self.repo.commit("feat(mcp)!: rename a tool")
        self.repo.commit("fix: change the shape\n\nBREAKING CHANGE: field gone")
        self.repo.commit("feat: plain feature")
        out = self.release()
        breaking, _, rest = out.partition("### Features")
        self.assertTrue(breaking.count("### Breaking changes") == 1, out)
        self.assertIn("rename a tool", breaking)
        self.assertIn("change the shape", breaking)
        self.assertNotIn("rename a tool", rest)
        self.assertNotIn("change the shape", rest)
        self.assertIn("plain feature", rest)
        self.assertNotIn("### Fixes", out)

    def test_merge_commits_are_skipped(self):
        self.repo.commit("feat: base")
        self.repo.git("checkout", "-q", "-b", "side")
        self.repo.commit("fix: on the side")
        self.repo.git("checkout", "-q", "main")
        self.repo.commit("feat: on main")
        self.repo.git("merge", "-q", "--no-ff", "-m", "Merge pull request 'x' (#1)", "side")
        out = self.release()
        self.assertNotIn("Merge pull request", out)
        self.assertIn("on the side", out)
        self.assertIn("on main", out)

    def test_maintenance_commits_are_counted_not_listed(self):
        for kind in ("build", "chore", "ci", "docs", "refactor", "style", "test"):
            self.repo.commit(f"{kind}: housekeeping {kind}")
        self.repo.commit("feat: visible")
        out = self.release()
        self.assertNotIn("housekeeping", out)
        self.assertIn(
            "7 maintenance commits (build, chore, ci, docs, refactor, style, test) are not listed.",
            out,
        )

    def test_no_maintenance_line_when_there_is_none(self):
        self.repo.commit("feat: only this")
        out = self.release()
        self.assertNotIn("maintenance", out)

    def test_empty_sections_are_left_out(self):
        self.repo.commit("feat: only this")
        out = self.release()
        self.assertEqual(
            [l for l in out.splitlines() if l.startswith("### ")], ["### Features"]
        )

    def commit_file(self, relative, text):
        path = os.path.join(self.repo.path, relative)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as f:
            f.write(text)
        self.repo.git("add", relative)
        self.repo.git("commit", "-q", "-m", f"docs: add {relative}")

    def test_hand_written_notes_follow_the_intro_line(self):
        self.repo.commit("feat: old thing")
        self.repo.git("tag", "v0.1.0")
        self.repo.commit("feat: new thing")
        self.commit_file("docs/releases/v0.2.0.md", "### Breaking (MCP)\n\nMigrate.\n")
        out = self.release("v0.2.0")
        self.assertTrue(
            out.startswith("Changes since v0.1.0.\n\n### Breaking (MCP)\n\nMigrate.\n\n### Features\n"),
            out,
        )

    def test_notes_are_unchanged_without_a_hand_written_file(self):
        self.repo.commit("feat: old thing")
        self.repo.git("tag", "v0.1.0")
        new = self.repo.commit("feat: new thing")
        self.commit_file("docs/releases/v0.9.9.md", "Belongs to another tag.\n")
        out = self.release("v0.2.0")
        self.assertEqual(
            out,
            "Changes since v0.1.0.\n"
            "\n### Features\n\n"
            f"- new thing ({new})\n"
            "\n1 maintenance commits (build, chore, ci, docs, refactor, style, test) are not listed.\n",
        )

    def test_missing_tag_fails(self):
        self.repo.commit("feat: x")
        result = self.repo.notes("v9.9.9")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("does not exist", result.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=2)
