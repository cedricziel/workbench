# Proposal

## Why

Attempt state lives in SQLite and dispatch lives in an in-memory per-project
channel. That combination has two costs we no longer want: an attempt that is
still `queued` when the process stops is lost and marked `failed` on startup, and
dispatch is pinned to a single process because nothing outside it can see or
claim the queue. Both problems disappear if one datastore owns the rows and
hands them out with `FOR UPDATE SKIP LOCKED`, so we get durable dispatch without
adding a broker alongside the database.

## What Changes

- Replace `SqliteStore` with a Postgres-backed `Store` using `sqlx`. Connection
  comes from `WORKBENCH_DATABASE_URL`; the `workbench.db` file and its WAL side
  files are gone. **BREAKING** — no SQLite fallback and no data migration; a
  fresh database is the upgrade path.
- Move schema ownership into the store: identity columns for ordering,
  `timestamptz` timestamps, `jsonb` for logs and deployment, a foreign key from
  attempts to projects, and a partial unique index that makes "at most one
  running attempt per project" a schema invariant.
- Add durable dispatch: a worker claims the oldest `queued` attempt whose
  project has no running attempt, using `FOR UPDATE SKIP LOCKED`. `LISTEN/NOTIFY`
  wakes idle workers; a periodic claim stays the source of truth because
  notifications are lossy.
- Change restart recovery: only attempts that were past `queued` fail on
  startup. Queued attempts survive and run.
- Bound dispatch with a configurable global concurrency limit so a slow agent or
  build cannot fan out without limit.
- Create `threads`, `messages`, and `approvals` in the same schema, so the
  conversation work planned in `conversational-console-hardening` implements
  queries and routes against this store instead of adding a second one or
  stranding conversation data on SQLite.
- Create `board_stages` and `work_items` in the same schema, and link attempts to
  work items, so the `kanban-board` change implements queries against this store.
  Composite foreign keys keep a work item, its stage, and its attempt in one
  project.
- Tests run against a throwaway Postgres per test via `testcontainers`; CI and
  local dev point `DATABASE_URL` at a service container or the compose file.

Non-goals: attempt cancellation, resuming an interrupted in-flight attempt,
stage-level queues, multi-region or broker-based dispatch.

## Capabilities

### New Capabilities

- `attempt-queue`: durable claiming and dispatch of queued attempts, per-project
  exclusivity and ordering, wakeups, global concurrency bound, and resumption of
  queued work after a restart.

### Modified Capabilities

- `persistence`: storage moves from a SQLite file under `WORKBENCH_DATA_DIR` to
  Postgres reached by `WORKBENCH_DATABASE_URL`; schema creation, value types, and
  the restart-recovery rule change with it. Conversation tables join the same
  schema with foreign keys to projects.

Conversation and board behavior — thread and message API, titles, scoping,
rehydration, approval decisions, board ordering, auto-start, and routing — stays
specified by `conversational-console-hardening` and `kanban-board`. This change
owns only the tables, constraints, and ordering they depend on.

## Impact

- `crates/workbench-core`: `store.rs` rewritten; `ports::Store` gains claim and
  resume operations and loses the fail-everything-non-terminal recovery call;
  `factory.rs` dispatch and `recovery.rs` change; all core and recovery tests
  move to a Postgres fixture.
- `crates/workbench-adapters`: `tests/reconciliation.rs` fixture changes.
- `crates/workbench-server`: composition root opens Postgres; test harness in
  `tests/common/mod.rs` uses testcontainers; restart and end-to-end tests
  re-check resumption.
- Cross-change dependency: `conversational-console-hardening` keeps its UI work
  independent but lands thread persistence and approval durability after this
  change. Its spec still names `workbench.db` and `user_version` and must be
  amended; its schema contract is pinned in `design.md` here.
- Cross-change dependency: `kanban-board` lands after this change and owns its
  queries, auto-start, and routing. Its schema contract is pinned in `design.md`
  here; attempts gain `work_item_id` and `origin_stage_id` in the initial table
  definition rather than through an `ALTER`.
- Dependencies: remove `rusqlite`, add `sqlx` (postgres, runtime-tokio, uuid,
  chrono, json), `testcontainers` (dev).
- `deploy/truenas/compose.yaml`: add a Postgres service and the database URL.
- Docs: `README.md` configuration table, `docs/architecture.md` pipeline,
  persistence, and non-goals sections.
