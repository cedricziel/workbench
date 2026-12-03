---
name: workbench-factory
description: "Start here before working with the workbench factory: how projects, attempts, the board, and code workspaces fit together, the ground rules, and which skill to load for each job."
---

Use the tools for every state change, and never claim a deployment without a tool result. Never invent ids; list or read before you create.

The core loop: find a project with `list_projects` or `get_project`, or make one with `create_project`. Submit one attempt per requested change with `submit_attempt`, call `wait_for_attempt` until the attempt is deployed or failed, then report the deployment URL or the error.

Load the skill that matches the job before you start it. The full tool list is in [references/tools.md](references/tools.md).
