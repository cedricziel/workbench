# Publish checklist

`publish_workspace` commits everything in the checkout, pushes a branch, and
opens a pull request against `main`.

## What it does

- Stages all changes (`git add --all`) and commits them. The commit message is
  the first line of `title`.
- Pushes the branch `workbench/ws-<8 hex characters>`. The name is fixed on
  first publish and reused after.
- Opens a pull request against `main` with `title` and `body`, or reuses the
  one that exists for the branch.
- Returns `{ branch, pull_request_url }`.

## What it never does

- It never pushes `main`. The adapter refuses a branch named `main` or
  `master`.
- It never deploys. Nothing in the pull request changes a live app.
- It never merges. CI gates the published branch. Merging is outside the
  workspace tools.

## Before you call it

- [ ] `get_workspace_diff` shows only intended changes, and `truncated` is
      false. If it is true, list the changed paths from `status` and check
      the rest by reading those files.
- [ ] `run_workspace_check` with `fmt` returned `exit_code` 0.
- [ ] `run_workspace_check` with `clippy` returned `exit_code` 0.
- [ ] `run_workspace_check` with `test` returned `exit_code` 0 and did not
      time out.
- [ ] No secrets, tokens, or generated output in the diff.
- [ ] `title` is not empty. It says what changed in one line.
- [ ] `body` says why, and what you verified.

## Failures

| Error                                                   | Meaning and next step                                                       |
| ------------------------------------------------------- | --------------------------------------------------------------------------- |
| `a publish title must not be empty`                     | Pass a non-empty `title`.                                                   |
| `nothing to publish: the workspace has no changes`      | No edits and no earlier branch. Edit first.                                 |
| `the active repository adapter does not support pull requests` | The configured repository cannot open pull requests. Tell the user. |
| `workspace <id> is closed`                              | Open a new workspace. The old edits are gone.                               |

## After publishing

Report the `pull_request_url` and the check results. Say that the pull request
is open and unmerged. Do not say the change is deployed.
