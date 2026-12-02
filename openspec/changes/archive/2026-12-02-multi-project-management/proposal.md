# Proposal

## Why

The console can only switch between projects through a dropdown that is
refreshed by hand, and the API can create and read projects but never rename or
remove one. Agents are in the same position: they can add projects, but cannot
tidy them. Managing several projects therefore means leaving the console or
editing the database.

The factory also has no machine-readable description of its HTTP API. Every new
endpoint is discovered by reading `web.rs`, and MCP tools are maintained
separately, so the two surfaces can drift. This change makes management a
first-class flow in the console and makes one operation registry the source of
truth for the HTTP API, its OpenAPI document, and the MCP tools.

## What Changes

- Add `PATCH /api/projects/:id` to rename a project's display name. The slug and
  deployment URL stay fixed.
- Add `DELETE /api/projects/:id` as a **soft delete**: the project is marked
  deleted, disappears from lists and lookups, and its app URL returns `404`.
  Attempts, repositories, and deployments are retained.
- Add a shared **operation registry** in `workbench-core` describing each
  factory operation: HTTP method and path, request/response schemas, MCP tool
  name, description, annotations, and input schema.
- Generate `tools/list` from the registry and serve the registry as an
  **OpenAPI 3.1 document at `/openapi.json`**. A contract test fails when a
  registry operation is missing from the HTTP router or the MCP inventory.
- Add MCP tools `update_project`, `delete_project`, and `get_health` so every
  registry operation remains reachable by agents.
- Add project-management tools to the chat orchestrator automatically through
  the shared toolset.
- Replace the console's project dropdown with a **project sidebar**: create,
  select, rename, and delete projects, with the active project persisted in the
  browser and the selected app/repository reachable in one click.
- **BREAKING**: the database adds `projects.deleted_at` and bumps the SQLite
  `user_version`. Existing data directories are unsupported; start with a fresh
  one, per the project's no-migration rule.

## Capabilities

### New Capabilities

- `api-contract`: the operation registry, the `/openapi.json` document, and the
  rule that every operation is exposed by both the HTTP API and MCP.
- `project-workspace`: the console's multi-project sidebar and its create,
  select, rename, and delete flows.

### Modified Capabilities

- `projects`: rename and soft-delete operations, `deleted_at`, and list/lookup
  behavior that hides deleted projects.
- `mcp-surface`: `update_project`, `delete_project`, and `get_health` tools, and
  a tool inventory generated from the operation registry.
- `persistence`: projects retain a `deleted_at` marker and soft-deleted records
  stay stored while disappearing from reads.
- `attempts`: attempts belonging to a soft-deleted project are hidden from
  reads, while their history is retained.
- `app-hosting`: a soft-deleted project's app URL returns `404` even though its
  deployment files remain on disk.

## Impact

- **Code**: `workbench-core` (domain `deleted_at`, store queries, new `api`
  module), `workbench-server` (`web.rs` routes and `/openapi.json`, `mcp.rs`
  generated inventory and new tool handlers), `ui/` (project sidebar and API
  calls).
- **API**: `PATCH /api/projects/:id`, `DELETE /api/projects/:id`,
  `GET /openapi.json`; project JSON gains `deleted_at`.
- **MCP**: `update_project`, `delete_project`, `get_health`.
- **Storage**: new `deleted_at` column, `USER_VERSION` bump to 2.
- **Docs**: architecture API/MCP tables, README tool list, `verify` skill.
- **Out of scope**: restore/undelete UI, cascading deletion of attempts or
  repositories, authentication, archive semantics, a durable attempt queue.
