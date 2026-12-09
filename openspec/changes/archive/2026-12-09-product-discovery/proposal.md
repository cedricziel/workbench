# Proposal

## Why

The factory turns a prompt into an attempt, and what the customer meant lives
only in the conversation. Each attempt re-derives requirements from the last
message, so intent is lost between turns and cannot be reviewed, diffed or
reused. Nothing records who the app is for, what they are trying to get done, or
what "done" means.

This change gives that intent a durable home: an org-level persona library, a
per-project roster, user stories and jobs to be done, immutable revisions, and a
deterministic rendering into `SPEC.md` that the code agent reads. The assistant
maintains the records through tools, and the server enforces the parts that must
not depend on a model.

## What Changes

- Add `Persona` records owned by an org, with immutable versions and optimistic
  concurrency.
- Add a per-project roster that attaches personas at a pinned version.
- Add `UserStory` and `Job` records owned by a project, referencing a roster
  persona.
- Add discovery revisions: immutable snapshots written when an attempt starts
  and when a member approves.
- Add a `specifying` stage that renders a deterministic `## Product intent`
  block into `SPEC.md` before generation, and commits it.
- Add HTTP CRUD for the library, roster, stories and jobs, plus batch and
  approval operations.
- Add three MCP tools: `get_discovery`, `search_personas` and `write_discovery`,
  so the assistant maintains records instead of restating them in chat.
- Add the assistant prompt that names the tools. The spec writer gets its own
  prompt; the code agent's prompt is unchanged and it reads `SPEC.md` from its
  working tree.
- Extend the operation registry so many operations can map to one MCP tool and
  an operation can be reachable on one surface only.
- Add configurable limits for personas per org and stories and jobs per project.

**BREAKING**: attempts gain a stage and a required discovery revision. The
store schema is created fresh; there is no migration and no backfill of existing
projects.

## Prerequisite

This change cannot merge before the `orgs-and-tenancy` slice. It needs `Org`,
`Membership`, and an authenticated actor threaded into the HTTP handlers and the
MCP toolset. Without the actor, org isolation cannot be enforced, so the change
must not start.

Discovery approval is an HTTP operation and deliberately not an MCP tool, so
the assistant cannot approve the revision it just wrote.

## Capabilities

### New Capabilities

- `product-discovery`: persona library, roster, stories, jobs, revisions,
  approval, limits, and the deterministic render into `SPEC.md`.

### Modified Capabilities

- `attempts`: adds the `specifying` stage and records the discovery revision an
  attempt was built from.
- `persistence`: adds durable discovery tables.
- `api-contract`: adds discovery operations to the shared registry.
- `mcp-surface`: adds the discovery tools to the inventory.
- `chat-surface`: adds discovery maintenance to the assistant's prompt, and the
  discovery card to the conversation UI.
- `kanban-console`: adds the Discovery destination and its approve action.

## Impact

- **Code**: `workbench-core` (new domain types, `Store` and `SpecWriter` ports,
  renderer, registry `Operation` gains optional HTTP and tool fields),
  `workbench-server` (routes, MCP tools, prompt assembly, actor threading),
  `workbench-adapters` (spec writer model call), `workbench-core/store`
  (tables, transaction, unique counter).
- **Config**: `WORKBENCH_MAX_PERSONAS_PER_ORG`,
  `WORKBENCH_MAX_STORIES_PER_PROJECT`, `WORKBENCH_MAX_JOBS_PER_PROJECT`.
- **Docs**: `docs/factory-design.md`, `docs/architecture.md`, `README.md`, the
  `verify` skill.
- **Out of scope**: the discovery gate at `awaiting_spec` (lands with
  `workflow-gates`), a console screen for the org library, the discovery skill
  (joins the built-in catalog with `mcp-skills`), backfill for existing
  projects, and any customer-authored skill.
