---
name: changing-code
description: "Change real code in a project's repository through a code workspace: open it, read and edit files, run fmt, clippy, and tests, review the diff, and publish a pull request."
---

# Changing code

## When to use

Use this skill when the change is to the repository's real code and you want to
edit exact files, run checks, and get a reviewable pull request. For a prompt
that rebuilds and deploys the generated app, use `shipping-attempts`.

A workspace is not an attempt. It never enters the queue, never writes attempt
rows, and never deploys. Publishing opens a pull request and stops there.

## Before you start

`open_workspace` takes a `thread_id`: the UUID of a conversation thread that is
scoped to a live project. You cannot create or look up a thread with a tool. Use
the thread id you were given. If you have none, tell the user and stop. Do not
invent one. A thread with no project fails with a conflict.

## Steps

1. Call `open_workspace` with `thread_id`. Keep the workspace `id`. Calling it
   again while the workspace is open returns the same one.
2. Look around. Call `list_workspace_files` (the path defaults to the root),
   then `read_workspace_file` for the files you will change. Read before you
   write.
3. Edit. Call `write_workspace_file` with the full new content of the file.
   It replaces the file and creates parent directories. Call
   `delete_workspace_file` to remove a file or an empty directory.
4. Check. Call `run_workspace_check` with `check` set to `fmt`, `clippy`, or
   `test`. Run all three before you publish. Read `exit_code`, `timed_out`, and
   `output`.
5. If a check fails, fix the code and run that check again. `fmt` only checks.
   It does not rewrite files, so fix formatting by editing.
6. Review. Call `get_workspace_diff`. Confirm the diff holds only what you
   meant to change.
7. Publish. Work through the
   [publish checklist](references/publish-checklist.md), then call
   `publish_workspace` with a `title` and an optional `body`. Report the
   returned `pull_request_url`.
8. Call `close_workspace` when the work is done. It removes the checkout.

## Rules

- Paths are relative to the checkout. Absolute paths, `..`, and `.git` are
  rejected. Symlinks are skipped or refused.
- Files are UTF-8 text. Binary files and files over the size caps are refused.
  See [workspace limits](references/workspace-limits.md).
- Run the checks yourself. Do not report a green build from reading code.
- Publishing never pushes `main` and never deploys. CI gates the pull request
  branch. Merging is outside these tools. Do not say the change is live.
- Publishing again after more edits updates the same branch and returns the
  same pull request.
- A closed workspace refuses every operation with a conflict. Open a new one.

## Read more

- [Workspace limits](references/workspace-limits.md): path rules, caps, check
  kinds, and timeouts.
- [Publish checklist](references/publish-checklist.md): what to confirm before
  you open a pull request.
