---
name: workbench-factory
description: "Start here before working with the workbench factory: how projects, attempts, the board, and code workspaces fit together, the ground rules, and which skill to load for each job."
---

# Workbench factory

Workbench turns a request into a deployed app. Every request is an attempt on a
durable project. The project owns one git repository and one stable URL. You
work through tools only.

## Ground rules

- Use tools for every state change. Never describe a change as made until a
  tool result says so.
- Never invent ids. Copy project, attempt, card, stage, and workspace ids from
  tool results.
- List or read before you create. Call `list_projects` or `get_project` first,
  so you do not create a duplicate.
- Never claim a deployment without a tool result. An attempt is deployed only
  when `get_attempt` or `wait_for_attempt` returns stage `deployed` with a
  deployment.
- Surface errors as they are. Quote the attempt `error` field. Do not guess a
  cause.
- Some tools change state and may pause for human approval in the console.
  Wait for the decision. Do not work around a refusal.

## Core loop

1. Find the project with `list_projects`, or `get_project` by id or slug. If
   none fits, call `create_project` with a `name`.
2. Call `submit_attempt` with the `project_id` and a prompt. Load
   `shipping-attempts` first if the prompt needs care.
3. Call `wait_for_attempt` with the attempt `id`. It returns when the attempt
   is terminal or the timeout passes (default 60 s, at most 300 s). If the
   stage is still not terminal, call it again.
4. Report. On `deployed`, give the deployment URL. On `failed`, give the
   `error` and load `diagnosing-failures`.

Attempts on one project run one at a time, in submission order. A failed
attempt never replaces the live app.

## Which skill to load

| Job | Skill |
| --- | --- |
| Write a prompt, submit it, verify the deployment | `shipping-attempts` |
| Plan work as cards, set stages, auto-start, retries | `working-the-board` |
| Edit real code in the repository and open a pull request | `changing-code` |
| An attempt or card failed and you need the next step | `diagnosing-failures` |
| React to forge webhooks with agents and triggers | `event-agents` |

Load only the skill the task needs. Call `get_skill` with its name for the
instructions, then `read_skill_file` with the skill name and a path from its
file list for a reference file.

## Resources

Read-only state is also available without a tool call:
`workbench://orgs`, `workbench://orgs/{org_id}/projects`,
`workbench://orgs/{org_id}/projects/{slug}`,
`workbench://orgs/{org_id}/projects/{slug}/board`,
`workbench://orgs/{org_id}/projects/{slug}/attempts`,
`workbench://attempts/{id}`, and `workbench://attempts/{id}/logs`. Logs are
Markdown. Other reads return JSON.

## Read more

- [Concepts](references/concepts.md): the terms and their limits.
- [Tools](references/tools.md): every tool with its description. Read it with
  `read_skill_file` when you need a tool you have not used.
