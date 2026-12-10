# Proposal

## Why

Workbench has an org decision inbox but no durable workflow gates, so people cannot pause attempts for spec, preview, promotion, or operator review. Adding gates as blocking decisions gives each pause one visible record and one answer path.

## What Changes

- Add four optional gates: `spec`, `preview`, `promote`, and `operator-review`. All default off.
- Add org policy and per-project overrides. An org can lock a gate so a project cannot change its effective setting.
- Add durable `awaiting_*` attempt states and define how a decision answer resumes an attempt or stops it.
- Open each gate as a blocking `direction` decision in the existing inbox. Store the gate verdict in the decision answer and do not add another approval mechanism.
- Define preview against the current staged deployment path. This change does not add a preview URL, container deployer, sandbox, or worker fleet.
- **BREAKING**: Extend attempt states, decision answer authorization, API schemas, and fresh-database schema without compatibility aliases or legacy data migration.

## Capabilities

### New Capabilities

- `workflow-gates`: Org policy, project overrides, gate decisions, and attempt pauses.

### Modified Capabilities

- `attempts`: Add awaiting states and gate continuation or stop behavior.
- `attempt-queue`: Keep awaiting attempts out of claims and requeue them on an allowing answer.
- `decision-inbox`: File gates as blocking decisions and allow authorized gate answers, including operator review.
- `orgs-and-tenancy`: Scope workflow policy and project overrides by authenticated org membership and role.
- `api-contract`: Define workflow policy, override, and gate answer contracts.
- `persistence`: Store gate configuration, gate-to-decision linkage, and resumable attempt state.
- `mcp-surface`: Expose effective gate configuration reads through the shared registry.
- `kanban-console`: Show gate settings and gate decisions in the existing console and inbox.

## Impact

- **Core**: `Factory`, attempt state transitions, decision filing and answering, and `Store` ports.
- **Persistence**: One schema batch with `ADD COLUMN IF NOT EXISTS`, a `SCHEMA_VERSION` bump, and the schema marker row. No dual reads or data migration.
- **Surfaces**: Shared HTTP and MCP operation registry, HTTP-only policy writes and answers, and console controls and status.
- **Limits**: Preview means the current staged candidate before activation. It has no separate URL or isolation. Worker restarts continue to fail interrupted non-terminal attempts under the current recovery model.
