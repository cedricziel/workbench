---
name: shipping-attempts
description: "Ship a change to a project's generated app: write the attempt prompt, submit it, wait for the build, and verify the deployment."
---

# Shipping attempts

## When to use

Use this skill to build or change a project's generated app and put it live. To
edit code in the repository by hand, use `changing-code`. To run several
changes from a board, use `working-the-board`.

## Steps

1. Resolve the project. Call `list_projects` or `get_project` (by id or slug).
   Call `create_project` only if none fits.
2. Check history. Call `list_attempts` with the project id. Skip this only for
   a new project. If an attempt is `queued` or in progress, a new attempt waits
   behind it.
3. Write one prompt per change. See
   [writing prompts](references/writing-prompts.md). The prompt must not be
   empty.
4. Call `submit_attempt` with `project_id` and `prompt`. It returns the queued
   attempt. Keep its `id`.
5. Call `wait_for_attempt` with that `id`. The default wait is 60 seconds and
   the maximum is 300 (`timeout_ms`, in milliseconds). A return with a
   non-terminal stage means the timeout passed. Call it again.
6. Read the terminal attempt.
   - `deployed`: the attempt has a `deployment` with a URL. Report it.
   - `failed`: the attempt has an `error` and logs. Quote the error and load
     `diagnosing-failures`.
7. Verify before you report success. See below.

## Verify a deployment

Do not infer success from silence or from a file name. Check one of these:

- The result of `wait_for_attempt` or `get_attempt` shows stage `deployed` and a
  `deployment` URL.
- `get_project` returns the project `url`, the stable address. It serves the
  newest deployed attempt.
- `list_attempts` shows which attempt is the newest `deployed` one.

A `failed` attempt never changes what is live. The previous deployment keeps
serving. Say so when you report a failure.

## MCP Tasks (optional)

If the host declares the `io.modelcontextprotocol/tasks` extension,
`submit_attempt` and `start_work_item` can return a task backed by the durable
attempt. Poll it with `tasks/get`. Cancelling with `tasks/cancel` is
cooperative. Hosts without the extension use `wait_for_attempt`, which always
works.

## Rules

- One attempt per requested change. Do not batch unrelated changes into one
  prompt.
- Do not resubmit while an attempt for the same change is still running.
- Do not submit an identical prompt after a failure. Find the cause first.
- Attempts on one project run in submission order, one at a time.
- Never report a URL you did not read from a tool result.

## Read more

- [Writing prompts](references/writing-prompts.md): what makes a prompt work.
- [App contract](references/app-contract.md): what a generated app must contain.
