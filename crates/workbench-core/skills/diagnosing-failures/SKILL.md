---
name: diagnosing-failures
description: "Find out why an attempt or board card failed from its logs and stage, and decide whether to retry, rewrite the prompt, or change code."
---

# Diagnosing failures

## When to use

Use this skill when `wait_for_attempt` or `get_attempt` returns stage `failed`,
when a board card shows a failed attempt, or when an attempt is stuck.

## Steps

1. Get the attempt. Call `get_attempt` with its id, or `get_work_item` for a
   card and take the newest attempt. Read `stage`, `error`, and `logs`.
2. Place the failure. The `error` text usually starts with the failing part:
   `agent failed:`, `repository failed:`, `build failed:`, or
   `deploy failed:`. A git failure during checkout or push has no prefix. It
   reads `the project repository could not be cloned (git exited <code>)` or
   `the changes could not be pushed to the project repository (git exited
   <code>)`. Other git steps read `git <command> could not complete (git
   exited <code>)`. The last log lines before `failed:` show the last stage
   reached. Logs are also at `workbench://attempts/{id}/logs`.
3. Look the message up in the [failure catalog](references/failure-catalog.md)
   and take the action it names.
4. Check what is live. A failed attempt never replaces the live app. Call
   `get_project` and `list_attempts` to see the newest `deployed` attempt.
5. Act, using one of the three outcomes below.
6. Report the error text, the cause you found, and the action you took. If you
   do not know the cause, say that.

## Outcomes

- Retry as is. For an interruption that is not about the prompt: `attempt
  interrupted by restart`. Call `submit_attempt` with the same prompt, or
  `start_work_item` for a card.
- Rewrite the prompt. For a failure the prompt caused: a missing `entry` file,
  an impossible request for a `static` app, or a vague prompt. Use
  `shipping-attempts` and submit a new attempt.
- Change code. For a failure in the repository's code or a pull request. Use
  `changing-code`: open a workspace, fix, run checks, publish.
- Stop and tell the user. For repository, credential, or configuration errors
  that no prompt or code change can fix. Quote the error.

## Rules

- Read the error before you retry. Do not resubmit the same prompt on a
  failure you have not explained. The same input gives the same failure.
- Do not retry more than once without a changed cause. Board cards retry on
  their own up to the stage budget. Check that before you add a manual retry.
- Do not hide a failure. Report `failed` as `failed`, with the error.
- Do not claim a fix worked until a new attempt reaches `deployed`, or a check
  returns `exit_code` 0.
- An attempt that stays `queued` is waiting, not failed. A project runs one
  attempt at a time, so an earlier attempt must finish first.

## Read more

- [Failure catalog](references/failure-catalog.md): messages, causes, and the
  next action.
