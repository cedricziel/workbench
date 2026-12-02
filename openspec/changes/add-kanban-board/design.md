# Design

## Context

See `proposal.md` for motivation and `specs/` for the behavior contract.

The board lands after four in-flight changes and assumes their contracts:

- `postgres-store-and-queue` owns the schema. The tables are `board_stages`
  and `work_items`; work items point at `board_stage_id`; attempts gain
  `work_item_id` and `origin_stage_id`; `attempts_one_active_per_work_item`
  covers `queued` through `deploying`; labels are `text[]`; priority is
  constrained; `retry_count` and `max_retries` exist.
- `live-reactive-ui` owns `GET /api/events` and `workbench_core::Event` with
  `name()` / `payload()`. The board adds one additive variant.
- Auth is merged. `Identity.subject` is the stable principal key; there is no
  users table.
- `ChatPage` is extracted. `App` owns selection, the project sidebar, the
  header, and `ShellContext`; `ChatPage` reads `useShell()`.
- `workbench_core::api::OPERATIONS` is the single registry for HTTP, MCP, and
  OpenAPI. The contract test fails if a registered operation is missing from
  any surface.

## Goals / Non-Goals

**Goals:**

- Keep one source of truth for board state and one dispatch path for work.
- Make movement, auto-start, retry, and success routing deterministic and
  terminating.
- Extend the existing operation registry and event stream rather than adding
  parallel surfaces.
- Split the shell without touching the conversation components.

**Non-Goals:**

- Arbitrary conditional transitions, human gates, WIP limits, or swimlanes.
- Per-user ownership, permissions, or assignment validation.
- Board state in the project repository.
- A second event stream, a second store, or a second DDL site.

## Decisions

### 1. A work item outlives its attempts

A `WorkItem` is durable project state. An `Attempt` is one run of it. The link
is one-to-many: `work_items.id` is stable, `attempts.work_item_id` is nullable
(chat/API attempts stay unlinked), and `attempts.origin_stage_id` captures the
stage the item occupied when the run started.

Alternatives: make cards and attempts the same row (columns would mirror the
pipeline and stop being configurable); keep the board only in UI state (loses
history and multi-client behavior).

### 2. `BoardStore` port over the pinned Postgres schema

Add a `BoardStore` port next to `Store`, implemented by the same
`PostgresStore`. It owns stage and item queries plus their transactions. The
DDL stays in `postgres-store-and-queue`; this change adds no schema file.

The schema already enforces what the board must not violate:

- `(project_id, board_stage_id)` and `(project_id, work_item_id)` composite
  foreign keys prevent cross-project placement;
- `attempts_one_active_per_work_item` prevents a second active run;
- `ON DELETE SET NULL (on_success_stage_id)` clears routes when a stage is
  deleted.

The board still pre-checks each rule so clients get a domain error rather than
a raw constraint violation. The index and foreign keys are the backstop.

Project creation needs a stage seed and the project row atomically. Change
`Store::insert_project` to take the initial stages and write both in one
transaction. A project without at least one stage would violate the board
contract, and there is no project delete to clean up a partial insert.

### 3. Stage policy is data; success routing is acyclic

A stage carries `auto_start`, `on_success_stage_id`, and `max_retries`. This is
the smallest useful workflow language and covers the Warp-style case without a
full blueprint engine.

`on_success_stage_id` is validated inside the same transaction that writes the
stage:

1. lock the project's stages with `SELECT … FOR UPDATE`;
2. walk the success graph from the proposed target;
3. reject a self-route or any path back to the edited stage, naming the path.

Locking the project's stages serializes concurrent edits, so two clients cannot
each add one half of a cycle. Cycles are rejected rather than bounded by a
counter: a cycle is almost always a configuration mistake, and rejecting it at
save keeps the runtime free of a second budget.

Alternative: allow cycles with a per-item auto-success counter. More state,
another reset rule, and a worse failure mode (it burns N runs before telling
the user their workflow loops).

### 4. Ordering is an integer list, renumbered on write

Stages and items have an integer `position`. A list is ordered by
`(position, seq)`. A create appends; a move removes the row from the source
list, inserts at the clamped index, and renumbers both affected lists from
zero. No unique constraint is used: it would need deferrable constraints and
would still break mid-transaction.

Alternative: fractional positions (fewer writes) or linked lists (more joins).
Integer renumbering is simple, observable, and fine at board scale.

### 5. Movement and settlement live in `Factory`

All mutations go through `Factory`, so HTTP, MCP, chat, and the console share
one path. The relevant methods are:

- `create_work_item`, `move_work_item`, `start_work_item`;
- `create_stage`, `update_stage`, `delete_stage`;
- `settle_attempt(attempt)`, called after an attempt reaches a terminal stage.

The start path pre-checks for an active attempt and inserts with
`work_item_id` and `origin_stage_id`. Auto-start is called from the same
command that creates or moves an item, after the move is persisted. It is
idempotent: a missing active attempt is the condition to start, and the unique
index is the backstop.

Settlement runs only after the attempt's terminal stage has been written, so a
retry cannot race the partial unique index (Postgres frees the slot the moment
`failed` is committed). It also runs after recovery has failed a running
attempt, so a restarted factory never leaves a card pretending to run.

Because the success graph is acyclic, a successful run may auto-start the
target stage and still terminate at a stage with no success target. A manual
move during a run is detected by comparing the item's current stage with
`origin_stage_id`; a difference suppresses both success routing and retry.

### 6. Retry budget belongs to the item

`retry_count` lives on the work item, not the stage, so two cards in one stage
do not share a budget. It resets on manual move, manual start, and success. A
failure increments it before the replacement attempt is queued. A stage with
`auto_start` false never retries, even when its budget is non-zero.

The retry loop is bounded by `max_retries`; the success loop is bounded by the
acyclic graph. Together the board cannot generate unbounded work.

### 7. Board operations join the shared registry

Every board and overview operation is one `Operation` in
`workbench_core::api::OPERATIONS`, with request/response component schemas.
HTTP routes are added to `web.rs`, and MCP dispatch is added to `mcp.rs`; the
OpenAPI document and `tools/list` are generated from the same registry. No
board tool is MCP-only. The contract test walks the registry and proves each
operation answers over HTTP and appears in MCP and OpenAPI.

Component schemas: `BoardStage`, `WorkItem`, `Board`, `WorkItemDetail`,
`Overview`, and create/update/move request bodies. `Attempt` gains nullable
`work_item_id` and `origin_stage_id`.

### 8. `board.updated` is the structural event

Attempt progress arrives as `attempt.queued` / `attempt.updated` with the full
attempt, including `work_item_id`. The board updates the matching card in
place.

Structural changes (stage create/update/delete/reorder, item create/update/
delete/move, settlement moves) publish one additive `board.updated` event with
`{ "project_id": … }`. A board refetches the affected project. This is coarse
on purpose: a reorder touches many rows, and sending one event per affected row
would require a reducer that reconstructs positions. Attempts benefit from
fine-grained events; structure does not.

Event publication happens after the store write. A failed write publishes
nothing. Missing or duplicate events are latency bugs, not correctness bugs:
the board refetches on `resync`, reconnect, and any unknown structural event.

### 9. Shell and routes

`App` becomes `AppShell`. It keeps selection, `workbench.project` persistence,
the identity header, the project sidebar, and the `ShellContext` provider. A
navigation rail lists `Overview | Board | Chat`; the project sidebar stays
mounted once across all three.

Routes are client-side and below `LiveProvider`, which stays in `main.tsx`:

- `/` — Overview, the landing destination;
- `/projects/:slug/board` — Board;
- `/projects/:slug/chat` — Chat.

The shell resolves the slug against the live project list. An unknown or
deleted slug falls back to `/`. Selecting a project while on Board or Chat
updates the slug in the route; selecting one on Overview does not navigate.
The server serves the embedded index for these client routes with explicit
handlers, not a wildcard that could shadow `/api` or `/apps`.

No router dependency is added; a small history-based hook is enough and avoids
a provider that must sit above `LiveProvider`.

### 10. Live state is one stream

`LiveProvider` already owns the single `EventSource`. Add a subscription hook
(`useLiveEvent`) so the board and overview can receive events without opening
a second stream. The board handles `attempt.*` as an upsert of the card's
latest attempt, `board.updated` as a project refetch, `project.*` as an
overview refetch or removal, and `resync` as a full refetch. Unknown names are
ignored.

Board mutations update local state optimistically and are reconciled by the
next event or refetch. `attempt.*` events for unlinked attempts are ignored.

Alternative: polling the board. Rejected because the live change already ships
the stream and two mechanisms would diverge.

### 11. Assignee is a principal key, not a user table

`work_items.assignee` is nullable text holding `Identity.subject`: the OIDC
`sub` for people and `api:<name>` for bearer identities. When auth is enabled
and the caller omits an assignee, the server uses the caller's subject. With
auth disabled, the field is free text. There is no users table and no foreign
key; assignment does not grant access or ownership.

### 12. UI composition

`BoardPage` owns board fetching, stage settings, drag/drop, filters, and the
card side panel. `OverviewPage` owns the overview fetch. Both read the selected
project from `useShell()`. `ChatPage` is untouched.

The board uses native drag and drop plus a move menu that performs the same
operation for keyboard users. Stage settings are a popover with explicit
buttons for move left/right, so keyboard behavior does not depend on drag. The
side panel fetches `get_work_item` when opened and refetches on attempt events
for that item.

## Risks / Trade-offs

- **Retry storms** → per-item budget, `auto_start` gate, and a manual move reset
  that the user controls. The budget is visible in the stage editor.
- **Success-routing cycles** → rejected atomically at save with a named path.
  A direct database edit can still create one; recovery is the only automated
  producer, and the graph is read fresh per settlement.
- **Settlement failure after an attempt is terminal** → the attempt outcome
  stands; the card may be stale until the next event or refetch. Log the error;
  the board refetch is the repair path.
- **Event lag or loss** → `resync` and reconnect refetch. Structural events are
  coarse, so one missed frame costs at most one board refresh.
- **Reordering cost** → renumbering a column is O(n) writes. Boards are small;
  a fractional-order scheme can replace it later without a contract change.
- **Sync between the live provider and the board** → add a listener rather than
  a second `EventSource`; rebase on `live-reactive-ui` before landing.
- **UI file conflicts** → `App.tsx` and `styles.css` are the collision points.
  The shell split is ours, `ChatPage`/`ProjectSidebar` stay theirs, and the
  extraction lands first.
- **Soft-deleted projects** → board rows remain but every read goes through the
  live-project check. The overview filters deleted projects.
- **Auth optional** → assignee defaults only when an identity exists; otherwise
  it is free text and no behavior depends on it.

## Migration Plan

1. Land `postgres-store-and-queue` (schema and queue).
2. Land `live-reactive-ui` (`/api/events`, `Event`, `LiveProvider`).
3. Land the `ChatPage` extraction (already in progress).
4. Land the board in reviewable slices: core + store, API/MCP/registry, shell
   and overview, board UI.
5. No data migration: the Postgres change starts from a fresh database, and
   new projects seed their stages at creation. Existing pre-Postgres data is
   not carried forward.

Rollback is the previous image. Board tables and rows remain unused; no other
surface reads them.

## Open Questions

None. The remaining choices are visual polish and can change without touching
the contracts above.
