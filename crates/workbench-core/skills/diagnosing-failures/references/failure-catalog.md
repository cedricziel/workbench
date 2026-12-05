# Failure catalog

Messages are as the code writes them. `<x>` marks a variable part. The action
column names the outcome: retry, rewrite the prompt, change code, or stop.

## Before an attempt exists

| Message or symptom                                         | Cause                                         | Action                                              |
| ---------------------------------------------------------- | --------------------------------------------- | --------------------------------------------------- |
| `invalid request: prompt must not be empty`                | `submit_attempt` got a blank prompt.          | Rewrite the prompt.                                 |
| `project not found: <id>`                                  | Wrong id, or the project was soft-deleted.    | `list_projects`. Do not guess ids.                  |
| `conflict: repository is already attached to a project: <url>` | `create_project` with a taken `repository_url`. | Use the existing project.                       |
| `repository failed: ...` on `create_project`               | The forge refused creation. A missing organization or a token without `write:organization` fails here. | Stop. Report the error. |
| `repository failed: forgejo create repository could not be reached` on `create_project` | The forge is unreachable. | Stop. Report the error. |

## During an attempt

| Stage when it failed | Message or symptom                                    | Cause                                              | Action                                         |
| -------------------- | ----------------------------------------------------- | -------------------------------------------------- | ---------------------------------------------- |
| any running stage    | `attempt interrupted by restart`                      | The server restarted mid-attempt.                  | Retry as is.                                   |
| `generating`         | `the project repository could not be cloned (git exited <code>)` | Checkout failed: the repository was unreachable or refused access. The project stays usable. | Retry once. If it repeats, stop and report. |
| `generating`         | `the changes could not be pushed to the project repository (git exited <code>)` | Push failed: the repository was unreachable or refused the push. The project stays usable. | Retry once. If it repeats, stop and report. |
| `generating`         | `git <command> could not complete (git exited <code>)` | Another git step in the attempt failed, such as `add` or `commit`. | Retry once. If it repeats, stop and report. |
| `generating`         | `git <command> could not start`                       | The server could not run git, so the attempt never reached the repository. | Stop and report. |
| `generating`         | `the attempt worktree path is not usable`             | The attempt's checkout directory has a name git cannot be given. | Stop and report. |
| `generating`         | `agent failed: ...`                                   | The agent could not produce the app.               | Read the message. Rewrite the prompt.          |
| `building`           | `build failed: invalid entry path: <entry>`           | `app.json` `entry` is absolute or contains `..`.   | Rewrite the prompt. See the app contract in `shipping-attempts`. |
| `building`           | `build failed: entry <entry> not found in generated project` | `entry` names a file that does not exist.   | Rewrite the prompt to keep `index.html`. If the repo holds its own `app.json`, change code. |
| `building`           | `build failed: ...` with an OS error                  | Copy or disk error.                                | Retry once. Then stop and report.              |
| `deploying`          | `deploy failed: ...`                                  | Staging the version failed.                        | Retry once. Then stop and report.              |
| `deployed`           | App still shows old content                           | The pointer switch failed after `deployed` was recorded. Startup recovery repairs it. | Stop and report. A restart repairs it. |

## Waiting and queue

| Symptom                                    | Cause                                           | Action                                       |
| ------------------------------------------ | ----------------------------------------------- | -------------------------------------------- |
| `wait_for_attempt` returns a non-terminal stage | The timeout passed (default 60 s, max 300 s). | Call it again.                               |
| Attempt stays `queued`                     | An earlier attempt on the project is running.   | Wait. Use `list_attempts` to see the queue.  |

## Board

| Message or symptom                                  | Cause                                              | Action                                                      |
| --------------------------------------------------- | -------------------------------------------------- | ----------------------------------------------------------- |
| `conflict: work item already has an active attempt` | `start_work_item` on a card that is queued or running. | Wait for the attempt.                                   |
| Card stays failed                                   | The retry budget in an auto-start stage is spent, or the stage does not auto-start. | Diagnose the newest attempt. Fix the cause. `start_work_item`. |
| Card did not move after success                     | You moved it during the run, or its stage has no success target. | Check `get_board`. Move it by hand if needed. |
| `delete_work_item` refused                          | The card has a queued or running attempt.          | Wait for the attempt to end.                                |
| `delete_stage` refused                              | The stage holds cards, or it is the last stage.    | Move the cards first.                                       |
| `create_stage` or `update_stage` names a cycle      | The success target would close a loop.             | Pick a different target, or clear it with `null`.           |

## Workspace

| Message or symptom                                          | Cause                                       | Action                                              |
| ----------------------------------------------------------- | ------------------------------------------- | --------------------------------------------------- |
| `conflict: thread has no project; scope it before opening a workspace` | The thread is not scoped to a project. | Stop. Tell the user.                          |
| `thread not found: <id>`                                    | Wrong thread id.                            | Stop. Do not guess ids.                             |
| Check `exit_code` not 0                                     | The code fails the check.                   | Change code. Read `output`, fix, run again.         |
| Check `timed_out` true                                      | The check ran past ten minutes.             | Stop and report. |
| `file is larger than the ... byte read limit`               | The file is over 256 KiB.                   | Edit other files, or stop and report.               |
| `workspace <id> is closed`                                  | The workspace was closed.                   | `open_workspace` again.                             |
| `nothing to publish: the workspace has no changes`          | No edits yet.                               | Edit, then publish.                                 |
| `the active repository adapter does not support pull requests` | The repository adapter cannot open them. | Stop. Report.                                       |

## Event agents

| Delivery or run symptom                                 | Cause                                           | Action                                         |
| ------------------------------------------------------- | ----------------------------------------------- | ---------------------------------------------- |
| Delivery `ignored`, reason `no matching trigger`        | No enabled trigger matches provider, event, action, and repository. | Fix the trigger. See `event-agents`. |
| Delivery `ignored`, reason `repository outside configured owner` | The repository is outside the configured owner. | Stop. Report.                       |
| Delivery `failed`, reason `invalid request: trigger requires <name>` | The prompt uses a placeholder this event does not carry, such as `{{number}}` on a push. | Edit the trigger prompt. |
| Run `failed`, `run failed: model is not configured`     | The factory has no model configured.            | Stop. Report.                                  |
| Run `failed`, `agent not found` or `skill not found`    | The trigger names an agent, or the agent names a skill, that was deleted. | Recreate it. |
| Run `failed`, `run exceeded the <n>s budget`            | The run hit `WORKBENCH_RUN_TIMEOUT`.            | Narrow the agent prompt, or stop and report.   |
| Run `failed`, `run failed: turn budget reached after <n> turns` | The agent kept calling tools until `max_turns`. | Raise `max_turns` (at most 16) or simplify the prompt. |
