# Proposal

## Why

Workbench can now queue work and hold a conversation about it, but it still
cannot change code. Every attempt runs a deterministic template agent that
writes a static page, and every push goes to `main`. The factory therefore
cannot build the factory. The shortest path to dogfooding is to let the same
model that drives the console open an editable checkout of a project's
repository, edit it, run the repository's checks, and publish a branch as a pull
request. CI already gates pull requests and deploys `main`, so the deploy half
of the loop exists.

## What Changes

- **Attach existing repositories.** `POST /api/projects` accepts an optional
  `repository_url`. An attached project skips provisioning, records
  `repository_origin: "attached"`, and never deletes the repository. The URL
  must use the configured forge host, or be a local path when the local adapter
  is active.
- **Code workspaces.** Opening a workspace checks the thread's project
  repository out under `$DATA/worktrees/`. Open is idempotent, close removes the
  tree, and a missing tree is recreated on demand. A thread without a project
  cannot open a workspace.
- **Workspace tools.** The shared operation registry gains open, close, list,
  read, write, delete, diff, check, and publish operations, each available over
  HTTP and MCP. No arbitrary shell: the check operation runs exactly one of
  `fmt`, `clippy`, or `test` in the checkout with a bounded timeout, capped
  output, and a child environment stripped of credentials.
- **Publish a pull request.** Publishing commits the tree, pushes a
  `workbench/*` branch, and opens a Forgejo pull request against `main`,
  returning and storing its URL. Re-publishing pushes to the same branch.
  Publishing never pushes `main` and never deploys.
- **BREAKING**: project payloads gain `repository_origin`; project creation
  accepts `repository_url`; the MCP inventory grows by the workspace tools.

## Capabilities

### New Capabilities

- `code-workspaces`: attaching a repository, opening and closing a thread's
  checkout, file and diff operations, bounded checks, and pull-request
  publishing.

### Modified Capabilities

- `projects`: creation accepts an existing repository and the project payload
  reports its origin.
- `project-repositories`: attached repositories replace provisioning, and
  repository deletion does not apply to them.
- `api-contract`: workspace operations join the shared registry, and the project
  and create schemas gain the new fields.
- `mcp-surface`: the tool inventory includes the workspace tools, and
  `create_project` accepts a repository URL.

## Impact

- `workbench-core`: workspace domain and store rows, attach validation, and the
  workspace orchestration in `Factory`.
- `workbench-adapters`: Forgejo attach validation and pull-request client, local
  attach support, and the cargo check runner.
- `workbench-server`: HTTP handlers, MCP dispatch, OpenAPI/schema entries, and
  the chat tool inventory.
- Postgres: a `workspaces` table and a `projects.repository_origin` column. No
  migration; a fresh database is expected.
- Documentation and the verify skill. Generated-app builders and deployers are
  unchanged.
- Builds on thread-scoped chat (#22) and the durable queue (#25); implement
  after both merge.
