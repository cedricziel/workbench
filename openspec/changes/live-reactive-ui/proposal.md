# Proposal

## Why

The console is a snapshot: it loads projects once, and every tool card shows the
attempt state from the moment the tool returned. A build started from another
tab, an MCP client, or the assistant itself is invisible until the person
reloads or asks again, so a running build looks identical to a stuck one.

## What Changes

- The factory publishes a typed domain event after every persisted project,
  attempt, and deployment change: project created/renamed/deleted, attempt
  queued, attempt stage/log/error/deployment update, deployment activated.
- `GET /api/events` streams those events as server-sent events. The stream opens
  with `resync`, names its events (`project.created`, `attempt.updated`, …),
  sends keep-alive comments, and emits `resync` again when a subscriber falls
  behind. There is no replay or event log; `resync` tells clients to refetch.
- The console subscribes once through a shared live store. The project sidebar,
  project tool cards, attempt tool cards, and attempt lists render the live
  version of an entity when one exists and fall back to the tool result
  snapshot otherwise. Deleted projects disappear and the selection clears.
- EventSource reconnects are treated like a first connect: refetch projects and
  known attempts, then continue incrementally.
- The publisher is adapter-independent and lives behind `Factory`. Replacing
  SQLite with Postgres, or feeding events from an out-of-process queue later,
  does not change the SSE endpoint or the UI contract.
- No schema, `Store`, queue, or recovery changes. No new MCP tool: the event
  stream is an HTTP transport for UI state, not a factory operation.

## Capabilities

### New Capabilities

- `live-updates`: factory event publication, the `/api/events` SSE contract,
  reconnection and lag behavior, and the console's live state.

### Modified Capabilities

- `project-workspace`: the sidebar must reflect project create/rename/delete
  from any surface without a reload, not only after the console's own actions.

## Impact

- `workbench-core`: `Event` type and a `broadcast` sender in `Factory`;
  publication in `create_project`, `rename_project`, `delete_project`,
  `submit_attempt`, and every persisted attempt transition.
- `workbench-server`: `GET /api/events` SSE handler with keep-alive and lag
  handling; route wiring in `web.rs`.
- `ui/`: event client and live store/provider; `App.tsx`, `ProjectSidebar.tsx`,
  and the project/attempt cards read live state; Vitest coverage with a fake
  `EventSource`.
- `docs/architecture.md` and the `verify` skill gain the event stream and the
  live-update checks.
- No change to `Store`, database schema, queue semantics, recovery, MCP tools,
  or `wait_for_attempt`.
