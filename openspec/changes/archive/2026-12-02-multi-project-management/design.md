# Design

## Context

See `proposal.md` for motivation. Today `web.rs` declares the REST routes and
calls `Factory` directly, while `mcp.rs` owns a hand-written tool array and a
separate `match` for dispatch. Project rows have no deletion marker, and the
console keeps its project scope in a dropdown whose options are fetched once.

The repository requires a fresh database instead of migrations, so the new
column can be added to the schema with a `user_version` bump. Axum 0.8 uses
`{id}` path parameters and embeds the UI assets; the new OpenAPI document must
not depend on Node or generated files.

## Goals / Non-Goals

**Goals:**

- One operation registry that drives both the OpenAPI document and the MCP tool
  inventory, with a test that catches drift in either direction.
- Project lifecycle operations that are identical over HTTP, MCP, and chat.
- A console sidebar whose actions call the public HTTP API, never a private
  endpoint.

**Non-Goals:**

- Generating axum handlers from the registry. Handlers keep their typed
  extractors; the registry publishes their contract and the test proves the
  routes exist.
- Restoring deleted projects, cascading deletes, or cancelling in-flight
  attempts.
- A JSON-schema validation dependency; schemas are constants checked against
  real payloads.
- Editing slugs or deployment URLs.

## Decisions

### 1. Static operation registry in `workbench-core`

Add `crates/workbench-core/src/api.rs` with:

```rust
pub struct Operation {
    pub id: &'static str,          // create_project
    pub summary: &'static str,
    pub method: &'static str,      // POST
    pub path: &'static str,        // /api/projects
    pub request: Option<&'static str>,  // component schema name
    pub response: &'static str,    // component schema name
    pub status: u16,
    pub mcp: McpTool,              // name, description, read_only, input schema
}
pub const OPERATIONS: &[Operation] = &[/* ... */];
pub fn openapi() -> serde_json::Value;
pub fn mcp_tools() -> serde_json::Value;
```

Schemas live as JSON constants keyed by component name (`Project`, `Attempt`,
`Health`, `CreateProject`, `UpdateProject`, `SubmitAttempt`, `Error`) and are
assembled into `components.schemas`. The MCP input schema is a separate field
because MCP's argument shape differs from the HTTP body (for example
`get_project` accepts `id` or `slug`).

Alternatives:

- **`utoipa` derives.** Rejected: it adds a dependency and still needs a custom
  MCP view of each tool, so it would not be the single source the principle
  asks for.
- **A checked-in `openapi.json`.** Rejected by the selected option: it is a
  second list to maintain and cannot be tested against the router as directly.

Dispatch stays explicit in `Toolset::call`, one arm per operation. The registry
guarantees advertisement, not implementation; the contract test covers the
implementation by calling each tool and each route.

### 2. `GET /openapi.json`

The handler returns `Json(workbench_core::api::openapi())`. The document is built
once per call (small, no I/O) so there is no cache to invalidate. It is
unauthenticated like the rest of the API, and lists only the registry's
`/api/*` operations; the UI, app hosting, `/mcp`, and the SSE chat stream are
described in architecture docs rather than in the registry because they are not
project-operation APIs and have no 1:1 MCP tool.

Paths use OpenAPI `{id}` syntax, matching axum. Every path parameter becomes a
required string parameter. Each operation gets `operationId`, `summary`,
`200`/`201`/`204` response as declared, and a JSON request body when the
operation has one.

Alternative: publish the document from a build script into static assets.
Rejected: the binary already owns the data and tests need the live value.

### 3. Contract test against real routes

An integration test in `crates/workbench-server/tests/`:

1. Reads `api::OPERATIONS`.
2. Calls `GET /openapi.json` and asserts every operation id and path/method is
   present.
3. Calls MCP `tools/list` and asserts registry tool names are present and the
   inventory has no extra tool except `wait_for_attempt`.
4. Creates a project, then exercises every registry HTTP operation with real
   ids (create, list, get, rename, delete, submit, list attempts, get attempt,
   health) and asserts the declared success status. A missing route yields
   `404`/`405` and fails the test.
5. Compares the real project and attempt JSON keys with the component schema
   properties.

This is deliberately behavioral rather than introspective: axum does not expose
its route table, and a status check fails when a route is renamed without
updating the registry.

### 4. Soft delete with filtered reads

Add `deleted_at TEXT` to `projects`. `DELETE` sets it to `Utc::now()` only when
the row is live. All read paths filter `deleted_at IS NULL`:

- `get_project`, `get_project_by_slug`, and `list_projects`.
- `list_attempts` already resolves the project first, so it inherits the filter.
- `get_attempt` joins `projects` and filters the same way.
- `counts` counts live projects and attempts whose project is live.
- `web::serve_app` resolves the slug through `get_project_by_slug`, so a deleted
  project's app URL becomes `404` without touching deployment files.

`USER_VERSION` moves to `2`. An old data directory fails startup with the
existing "use a fresh data directory" error.

Alternative: a separate tombstones table. Rejected: one nullable column is
simpler, keeps the project row and its timestamps together, and a future restore
only clears the column.

### 5. Rename changes the display name only

`PATCH /api/projects/:id` accepts exactly `{"name": string}`. The factory trims
and rejects empty names, updates `name` and `updated_at`, and returns the
project. The slug—and therefore the repository and app URL—is fixed by the
existing slug rule. The MCP tool `update_project` uses the same factory method,
so validation cannot diverge.

Alternative: rename by changing the slug and migrating the repository. Rejected:
it breaks stable URLs and the persisted history contract.

### 6. Delete returns the deleted project

`DELETE /api/projects/:id` returns `200` with the project and its `deleted_at`
rather than `204`. Both surfaces then share one response schema, the UI can
confirm what was deleted, and MCP keeps the "project JSON as text content"
convention. A repeat delete is `404` because the row is no longer live.

### 7. MCP inventory and health

`mcp_tools()` from the registry produces the tool array; `Toolset::tools()`
returns it. `wait_for_attempt` is appended as an MCP-only helper: it has no new
HTTP route and is a client convenience over `get_attempt`, so it is not a
factory operation. `get_health` is a registry operation because `/api/health`
already exists and the parity rule applies to new registry entries.

This changes the tool inventory that `conversational-factory` specified. The
change updates that requirement rather than preserving an old list.

### 8. Console sidebar

`ui/src/App.tsx` gains a `ProjectSidebar`:

- Loads `/api/projects` on mount; empty and error states are rendered in the
  sidebar.
- Create: a controlled input plus form submit; `POST /api/projects`, then
  reload and select the new id. An empty input is allowed and sends `{}`.
- Rename: clicking the row's rename control turns the name into an input;
  Enter/blur sends `PATCH /api/projects/:id`, Escape cancels. A blank value
  cancels without a request.
- Delete: a two-step inline confirm (`Delete` → `Confirm`), then
  `DELETE /api/projects/:id`; reload and clear the selection if it was active.
- Selection: `projectId` state mirrored to `localStorage` under
  `workbench.project`. On load, a remembered id not present in the fetched list
  falls back to `""`.
- The existing "Auto — let the assistant choose" option becomes the first
  sidebar entry. Selecting a project scopes the chat exactly as before and shows
  app/repository links in the sidebar footer.

The sidebar is part of the same assistant-ui provider tree so selecting a
project changes the runtime adapter's `projectId` without a page reload. CSS
uses a two-column layout above 900px and stacks the sidebar above the thread
below it.

Alternative: a modal project manager. Rejected: switching must stay one click
away while chatting; a persistent rail shows the active scope.

### 9. In-flight attempts during deletion

Soft delete does not cancel the per-project queue. An attempt already running
may finish after deletion; it continues to update its stored row and
deployment, but the project stays hidden from reads and its app URL stays `404`.
Cancellation needs queue changes that are out of scope. The UI only allows
delete after confirmation and the project disappears immediately; a later
restore would reveal the completed history.

## Risks / Trade-offs

- **Hand-written schemas drift from serde structs** → the contract test compares
  schema keys with real payload keys; adding a field without updating the schema
  fails the test.
- **Registry and dispatch diverge** → the contract test calls every registered
  HTTP route and MCP tool, not just their listings.
- **Soft delete grows storage without a purge path** → accepted for this change;
  a future restore/purge change can build on `deleted_at`.
- **Deleting a project with a running attempt leaves work in flight** → the
  result is hidden and no content is served; documented as a non-goal rather
  than silently cancelling.
- **Old data directories fail to start** → intentional per the no-migration
  rule; the error message already tells operators to use a fresh directory.

## Migration Plan

1. Ship the schema with `deleted_at` and `USER_VERSION = 2`; deploy against a
   fresh `WORKBENCH_DATA_DIR`.
2. Roll back by redeploying the previous image with its original data directory;
   the new database is not readable by the old binary and vice versa.

No data copy, dual read, or compatibility shim is added.
