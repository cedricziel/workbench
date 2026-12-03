---
name: event-agents
description: "Set up agents that react to forge webhooks: define skills, agents, and triggers, choose prompt placeholders, and inspect deliveries and runs."
---

# Event agents

## When to use

Use this skill to make the factory respond to a Forgejo or GitHub event, such
as a pull request opened, with an agent that reads the code and can comment.
This is separate from projects and attempts. An event agent never builds or
deploys anything.

## How it fits together

1. A forge sends a webhook. The factory checks its signature and stores the
   delivery.
2. A trigger that matches the provider, event, action, and repository renders
   its prompt from the event and creates a run.
3. The run clones the repository at the pull request head or pushed ref. The
   agent works there with its tools and its skills.
4. The only write is a comment on the triggering issue or pull request. The
   final answer is stored on the run. It is not posted for you.

Ingress is configured on the server, not by a tool. Without a webhook secret
for the provider, deliveries do not arrive.

## Steps

1. List first. Call `list_skills`, `list_agents`, and `list_triggers` so you do
   not duplicate or collide with existing names.
2. Create skills if the agent needs guidance. Call `create_skill` with
   `name`, `description`, and `body`. The body is Markdown, at most 64 KiB.
3. Create the agent with `create_agent`: `name`, `description`,
   `system_prompt`, `tools`, `skills`, and optional `max_turns`.
   - `tools` must list at least one entry from
     [agent tools](references/agent-tools.md). There is no shell and no factory
     tool. `post_comment` is the only write.
   - `skills` must name skills that already exist.
   - `max_turns` is 1 to 16, default 8.
4. Create the trigger with `create_trigger`: `name`, `agent`, `provider`
   (`forgejo` or `github`), `event`, `prompt`, and optionally `actions`,
   `repositories`, and `enabled`.
   - `event` is one of `pull_request`, `issue`, `issue_comment`,
     `pull_request_comment`, `push`.
   - Empty `actions` matches any action. Empty `repositories` matches any
     repository.
   - `repositories` are case-insensitive patterns where `*` matches any run of
     characters, for example `acme/*`.
   - The prompt may use the placeholders in
     [placeholders](references/placeholders.md), written `{{name}}`.
5. Inspect. After an event arrives, call `list_deliveries` and `get_delivery`
   (status, reason, run id). Then `get_run` for the run's status, logs, output,
   and error.

## Rules

- Event agents can use only skills stored with `create_skill`. The built-in
  skills, including this one, are for you and cannot be attached to an agent.
  `create_agent` with a built-in skill name is refused.
- Names are 1 to 48 characters of lowercase ASCII letters, digits, and hyphens,
  with no leading or trailing hyphen.
- Limits: agent `system_prompt` 64 KiB, skill body 64 KiB, description 1,024
  bytes, trigger prompt 8 KiB, at most 16 skills per agent, at most 16
  repository patterns of up to 128 characters, actions up to 64 bytes.
- A placeholder the event does not carry fails the delivery. Use `{{number}}`,
  `{{title}}`, `{{body}}`, `{{url}}`, `{{head_sha}}`, and `{{ref}}` only for
  events that have them.
- `post_comment` is available only for events that have an issue or pull
  request number.
- Delete in order. `delete_agent` is refused while a trigger uses the agent.
  `delete_skill` is refused while an agent uses the skill.
- Delivery status is `received`, `ignored`, `queued`, or `failed`. Run status is
  `queued`, `running`, `succeeded`, or `failed`. A restart fails every run that
  was not finished. It does not resume it.
- A run is bounded by `WORKBENCH_RUN_TIMEOUT` (default 600 seconds).
- Write the skill and system prompt for an agent that reads only the checkout.
  It cannot call the factory.

## Read more

- [Agent tools](references/agent-tools.md): the tools an agent may use.
- [Placeholders](references/placeholders.md): the names a trigger prompt may
  use.
