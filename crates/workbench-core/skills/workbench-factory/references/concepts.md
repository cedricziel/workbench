# Concepts

Terms as the tools and JSON use them.

## Project

A durable app in one organization. It has a UUID `id`, an org-scoped `slug`, a
`name`, a repository URL, and a `url` for the deployed app.

- The slug is lowercase ASCII, hyphen-separated, at most 48 characters. A
  duplicate gets the smallest free numeric suffix (`-2`, `-3`).
- `url` is `/apps/<org-slug>/<project-slug>/`. It is set at creation and never changes.
  Renaming with `update_project` changes the name only.
- `create_project` takes an org id, an optional `name`, and an optional `repository_url`.
  Without `repository_url` the factory provisions a repository. An attached
  repository can belong to only one project.
- `delete_project` is a soft delete. Reads hide the project and its app URL
  stops serving. Records, repository, and deployments stay on disk.

## Attempt

One request to change the app. It belongs to one project and records the
prompt, stage, logs, error, deployment, and the card it came from, if any.

Stages in order: `queued`, `generating`, `building`, `deploying`, `deployed`.
An attempt ends `failed` from any non-terminal stage, with the error recorded.
`deployed` and `failed` are terminal.

- `generating`: the factory checks out the repository, the agent writes the
  app, and the factory commits and pushes.
- `building`: the builder validates `app.json` and copies the artifact.
- `deploying`: the deployer stages an immutable version.
- `deployed`: the new version is live.

A project runs one attempt at a time. An attempt interrupted by a server
restart becomes `failed`. A `queued` attempt survives a restart.

## Deployment

The result of a deployed attempt: a URL, an adapter-specific target, and the
adapter name. A failed attempt has no deployment and leaves the previous live
version untouched.

## App contract

Every generated project has an `app.json` with `name`, `kind`, `entry`, and
`description`. `kind` is `static`, the only kind today. `entry` must be a file
inside the project. See the `shipping-attempts` skill.

## Board, BoardStage, WorkItem

The board is a project's work tracker. A `BoardStage` is an ordered column with
a name, a position, an `auto_start` flag, an optional success target
(`on_success_stage_id`), and a retry budget (`max_retries`). A `WorkItem` is a
card with a title, description, priority, labels, assignee, stage, and retry
count. New projects get `Backlog`, `In progress`, and `Done`. See the
`working-the-board` skill.

## CodeWorkspace

A checkout of a project's repository tied to one conversation thread. You read
and edit files, run checks, and publish a pull request. It is not an attempt:
it never enters the queue and never deploys. See the `changing-code` skill.

## Agent, Skill, Trigger, Delivery, Run

These belong to the event path, not to projects.

- Skill: stored Markdown guidance with a name, description, and body.
- Agent: a system prompt, a tool list, a skill list, and a turn budget.
- Trigger: maps a forge event, actions, and repository patterns to an agent and
  a prompt template.
- Delivery: one webhook the factory received. Status is `received`, `ignored`,
  `queued`, or `failed`.
- Run: one agent execution for a delivery. Status is `queued`, `running`,
  `succeeded`, or `failed`.

Names for agents, skills, and triggers are 1 to 48 characters of lowercase
ASCII letters, digits, and hyphens, with no leading or trailing hyphen. See the
`event-agents` skill.
