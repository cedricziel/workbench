# Proposal

## Why

Work only enters Workbench through a human surface today: the console, the HTTP
API, or MCP. The forge can create work on its own — an agent pushes to a pull
request, opens an issue, or comments — but none of that reaches the factory. The
goal is event-driven agency: a verified webhook from Forgejo or GitHub routes to
a named agent definition, the agent inspects the repository with packaged
skills, and it acts. The first behavior is an automated pull-request review that
posts a comment.

## What Changes

- **Webhook ingress:** `POST /webhooks/forgejo` and `POST /webhooks/github`
  accept raw deliveries, verify an HMAC-SHA256 signature, enforce a body limit,
  and require the repository to be in the configured owner/organization.
- **Normalized events:** one provider-neutral event model for pull requests,
  issues, issue and pull-request comments, and pushes, with provider adapters
  that own signature formats and payload shapes.
- **Durable deliveries:** every accepted delivery is stored with its event,
  action, repository, actor, status, and reason. Repeated delivery ids are
  idempotent.
- **Agent definitions and skills:** named agents with a system prompt, tool
  allowlist, skill list, and turn budget; skills with a body and description.
  Both are rows in the shared Postgres database with HTTP and MCP management
  operations.
- **Triggers:** a row maps `(provider, event, action, repository pattern)` to an
  agent and a validated prompt template with event placeholders.
- **Agent runs:** durable, queued per agent, logged, with a terminal
  `succeeded`/`failed` state and the final answer. Runs interrupted by a restart
  fail like attempts do.
- **Run executor:** checks out the pull request's head into a run workspace,
  exposes read-only repository tools plus `post_comment`, and drives the model
  loop through the existing `ChatModel` port.
- **Forge actions:** a `ForgeClient` boundary comments on the event's issue or
  pull request; adapters exist for Forgejo and GitHub.

## Capabilities

### New Capabilities

- `webhooks`: ingress routes, provider verification and normalization, delivery
  persistence, owner scope, idempotency, and dispatch to triggers.
- `event-agents`: agent definitions, skills, triggers, durable runs, the run
  executor and its tools, and forge comment actions.

### Modified Capabilities

- `api-contract`: the operation registry and OpenAPI document include agent,
  skill, trigger, delivery, and run operations.
- `persistence`: additive tables for deliveries, agents, skills, triggers, and
  runs in the shared Postgres database, and restart recovery for interrupted
  runs.
- `authentication`: webhook routes are exempt from session authentication but
  require a valid signature; webhook secrets are redacted like other secrets.
- `mcp-surface`: the tool inventory gains the management and read tools derived
  from the new registry operations.

## Impact

- `workbench-core`: event and run domain types, `WebhookProvider`, `ForgeClient`,
  `Workspace`, and `RunExecutor` boundaries; store schema and operations; API
  registry entries.
- `workbench-adapters`: Forgejo and GitHub webhook verifiers and normalizers;
  forge comment clients; git workspace checkout with per-forge credentials.
- `workbench-server`: two public routes, run dispatch from ingress, the run
  worker, management handlers, MCP dispatch, and composition-root wiring.
- Postgres schema: additive tables and an `EventStore` implementation; no
  migration of existing tables.
- New dependencies: `hmac` (and its `subtle` comparison) for signatures.
- **Configuration:** `WORKBENCH_FORGEJO_WEBHOOK_SECRET`,
  `WORKBENCH_GITHUB_WEBHOOK_SECRET`, `WORKBENCH_GITHUB_OWNER`,
  `WORKBENCH_GITHUB_TOKEN`, `WORKBENCH_GITHUB_API_URL`,
  `WORKBENCH_GITHUB_CLONE_URL`, `WORKBENCH_RUN_TIMEOUT`.

## Non-goals

- Outbound webhooks from Workbench to other systems.
- Agents that edit code, commit, push, or open pull requests. A run's only write
  is a comment on the triggering issue or pull request.
- Arbitrary event types, replay of missed deliveries, or a delivery retry API.
- GitHub App installation tokens; v1 uses a static token.
- Shell, network, or MCP factory tools inside an event agent.
- Per-project authorization for event agents; a configured agent can act on any
  repository in the configured owner scope.
