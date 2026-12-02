# Design

## Context

`Store` is a trait in `workbench-core` with one implementation, `SqliteStore`,
holding a single mutexed `rusqlite` connection. `Factory` runs a `TaskQueue` of
per-project unbounded channels ([factory.rs:288](/Users/cedricziel/.t3/worktrees/workbench/t3-e6839856-b831083e6035c48d/crates/workbench-core/src/factory.rs:288));
dispatch state is process memory, attempt state is the database, and the two are
reconciled only by `recover()` at startup, which fails everything non-terminal.

Attempts are already rows with a `stage` column, so the queue is latent in the
schema. Two constraints shape the design: the pipeline guarantees one attempt per
project at a time in submission order ([attempts spec](/Users/cedricziel/.t3/worktrees/workbench/t3-e6839856-b831083e6035c48d/openspec/specs/attempts/spec.md)),
and that guarantee must survive more than one process claiming work. See
proposal.md for motivation.

## Goals / Non-Goals

**Goals:**

- One datastore for attempt state and dispatch.
- Per-project ordering and exclusivity enforced by the database, not by process
  state.
- Queued attempts survive restart; in-flight attempts still fail.
- Postgres specifics stay inside the store implementation; `Factory` keeps
  calling traits.

**Non-Goals:**

- Resuming a partially executed attempt. Stages are not idempotent.
- Stage-level queues (separate generate/build/deploy workers).
- Attempt cancellation, priority, or delays.
- Running workers against a read replica or multiple databases.

## Decisions

### `sqlx` as the database client

`sqlx` over `tokio-postgres` plus manual mapping, and over Diesel. We need
async, a connection pool, `compile-time-free` queries (no `DATABASE_URL` at build
time so `cargo build` stays portable), and `PgListener` for notifications.
Diesel is sync-first and adds a build-time schema step; `tokio-postgres` would
mean hand-rolling a pool. Offline query metadata is not worth the build coupling
for nine queries.

### Schema

```sql
CREATE TABLE projects (
  seq            bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id             uuid PRIMARY KEY,
  slug           text NOT NULL UNIQUE,
  name           text NOT NULL,
  repository_url text NOT NULL,
  url            text NOT NULL,
  created_at     timestamptz NOT NULL,
  updated_at     timestamptz NOT NULL
);

CREATE TABLE attempts (
  seq         bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id          uuid PRIMARY KEY,
  project_id  uuid NOT NULL REFERENCES projects(id),
  name        text NOT NULL,
  prompt      text NOT NULL,
  stage       text NOT NULL,
  logs        jsonb NOT NULL,
  error       text,
  deployment  jsonb,
  created_at  timestamptz NOT NULL,
  updated_at  timestamptz NOT NULL
);

CREATE INDEX attempts_by_project ON attempts(project_id, seq DESC);
CREATE INDEX attempts_queued ON attempts(seq) WHERE stage = 'queued';

CREATE UNIQUE INDEX attempts_one_running_per_project
  ON attempts(project_id)
  WHERE stage IN ('generating', 'building', 'deploying');
```

`seq` replaces SQLite's implicit rowid and stays the ordering key, so "newest
first" and FIFO dispatch do not depend on timestamp resolution. Timestamps become
`timestamptz`; the domain keeps `chrono::DateTime<Utc>` and only the mapping
changes. `logs` and `deployment` stay JSON blobs: every read loads the whole
attempt, so normalizing log lines into rows buys nothing and costs a join.

The partial unique index is the core decision. It makes "at most one running
attempt per project" a schema fact, so the guarantee holds with N processes, a
buggy claim query, or a manual `INSERT`. It deliberately excludes `queued`, so
several attempts can still be outstanding on one project.

Alternative considered: `pg_advisory_xact_lock(hashtext(project_id))` per claim.
It works, but every worker path must take and release it, it cannot skip a busy
project cleanly without a try-lock, and the invariant stays in code. Rejected.

### Claim

```sql
WITH next AS (
  SELECT a.id FROM attempts a
  WHERE a.stage = 'queued'
    AND NOT EXISTS (
      SELECT 1 FROM attempts r
      WHERE r.project_id = a.project_id
        AND r.stage IN ('generating', 'building', 'deploying'))
  ORDER BY a.seq
  FOR UPDATE OF a SKIP LOCKED
  LIMIT 1
)
UPDATE attempts SET stage = 'generating', updated_at = now()
WHERE id = (SELECT id FROM next)
RETURNING ...;
```

One statement, one transaction, no lock held past the claim. The `NOT EXISTS`
clause makes busy projects be skipped rather than block; the unique index is the
actual enforcement if two workers race past it — the loser's `UPDATE` fails on
the index and the whole claim rolls back, leaving the attempt `queued`. The claim
loop treats that error as "nothing to do" and retries on the next cycle.

The claim moves the attempt to `generating` rather than adding a separate
`claimed` state. That keeps the stage set unchanged for surfaces and means a
crash during a claim leaves an attempt that recovery fails, never one stranded in
a state no transition covers. It also appends no log line, so the pipeline's own
`transition(Generating)` still produces exactly one log per stage as it does
today.

### Dispatcher in core

A fixed pool of worker loops. Each loop claims one attempt, runs
`Factory::run_attempt`, and repeats; the pool size is the concurrency bound, so
no semaphore is needed and backpressure is inherent. Workers start explicitly
after recovery (`start_dispatch`) and are idempotent, because a queued attempt
surviving a restart must run even if nothing is submitted afterwards.

The in-memory `TaskQueue` and its generation counter are deleted; correctness no
longer depends on that bookkeeping.

### Wakeups are an optimization

Workers await either a `Notify` or a poll timeout (default one second). The store
exposes an optional wakeup handle:

```rust
fn wakeup(&self) -> Option<Arc<tokio::sync::Notify>>;
```

`PostgresStore` returns one fed by a `PgListener` on a dedicated connection (not
from the pool, so a long-lived listener cannot exhaust it); `insert_attempt`
issues `pg_notify` in the same transaction so a commit implies the notification.
Fakes and other stores return `None`, and the poll timeout keeps them correct. A
duplicate or missed notification changes latency, never outcome — which is why
nothing depends on delivery.

Alternative considered: make claims event-driven with no poll. Rejected;
notifications are dropped when no listener is connected, and the spec requires a
missed wakeup to be recoverable.

This channel is a queue wakeup, not a domain event feed. It carries no payload,
it is delivered at commit, and it is lossy by design, so nothing user-facing may
depend on it. A live UI feed belongs in the process that writes the row — the
factory's own broadcast — which every surface shares. Workers run in that same
process, so in-process events stay complete without a second transport; only a
future out-of-process worker would need one, and that is a separate decision.

### Recovery narrows to running stages

`Store::fail_non_terminal_attempts` becomes `fail_running_attempts`, which
targets `generating`, `building`, and `deploying` only. `recover()` calls it, then
reconciles deployment pointers as before. `queued` attempts are left for the
dispatcher.

### Conversation tables share the schema

`conversational-console-hardening` needs durable threads, messages, and pending
approvals. They join this schema so conversation state is not stranded on the
store being deleted and there is one DDL site:

```sql
CREATE TABLE threads (
  seq        bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id         uuid PRIMARY KEY,
  title      text NOT NULL,
  project_id uuid REFERENCES projects(id) ON DELETE SET NULL,
  created_at timestamptz NOT NULL,
  updated_at timestamptz NOT NULL
);

CREATE TABLE messages (
  seq       bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id        uuid PRIMARY KEY,
  thread_id uuid NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
  role      text NOT NULL,
  parts     jsonb NOT NULL,
  status    text NOT NULL CHECK (status IN ('complete', 'incomplete')),
  created_at timestamptz NOT NULL
);

CREATE TABLE approvals (
  seq          bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id           uuid PRIMARY KEY,
  thread_id    uuid NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
  tool_call_id text NOT NULL,
  tool_name    text NOT NULL,
  arguments    jsonb NOT NULL,
  status       text NOT NULL CHECK (status IN ('pending', 'allowed', 'denied')),
  created_at   timestamptz NOT NULL,
  decided_at   timestamptz,
  UNIQUE (thread_id, tool_call_id)
);

CREATE INDEX threads_recent ON threads(updated_at DESC, seq DESC);
CREATE INDEX threads_by_project ON threads(project_id, updated_at DESC);
CREATE INDEX messages_by_thread ON messages(thread_id, seq);
```

Split of ownership: this change owns the tables, keys, constraints, and
ordering. The other change owns the `ConversationStore` trait, the queries, the
routes, and the `parts` and `arguments` JSON shapes. Nothing here specifies chat
behavior, and the conversational change keeps its own capability spec for that.

`parts` is an opaque `jsonb` column on purpose: content parts are an
assistant-ui contract that will keep growing (tool calls, approvals, reasoning),
and modeling them as columns would force a schema change per part kind. Same for
approval `arguments`.

Ordering keys are `seq` everywhere, for the same reason as attempts: thread order
is `(updated_at DESC, seq DESC)` so two threads touched in the same microsecond
still list deterministically, and messages order by `seq`, not `created_at`.

No `parent_id` on `messages`. Branch navigation stays in-session; the stored row
set is the active path. If branches ever need to survive reload, that is a new
column and a new decision, not something to guess at now.

Two assumptions recorded rather than asked, both cheap to change before the
tables have rows: `messages.status` is `complete`/`incomplete`, and
`approvals.status` is `pending`/`allowed`/`denied`. Both are `CHECK`-constrained
so an unknown status fails the write instead of being stored.

`ON DELETE SET NULL` on `threads.project_id` is declared for correctness but is
currently unreachable: no route or trait deletes projects. The scenario that
depends on it is untestable today and should be dropped from the conversational
change, not satisfied with a fake delete path.

### Board tables share the schema

`kanban-board` needs per-project stages, work items, and attempt linkage. Same
rule as conversations: one DDL site, behavior spec owned elsewhere.

```sql
CREATE TABLE board_stages (
  seq                 bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id                  uuid PRIMARY KEY,
  project_id          uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  name                text NOT NULL,
  position            integer NOT NULL,
  auto_start          boolean NOT NULL DEFAULT false,
  on_success_stage_id uuid,
  max_retries         integer NOT NULL DEFAULT 3 CHECK (max_retries >= 0),
  created_at          timestamptz NOT NULL,
  updated_at          timestamptz NOT NULL,
  UNIQUE (project_id, id),
  FOREIGN KEY (project_id, on_success_stage_id)
    REFERENCES board_stages(project_id, id) ON DELETE SET NULL (on_success_stage_id)
);

CREATE TABLE work_items (
  seq            bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id             uuid PRIMARY KEY,
  project_id     uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  board_stage_id uuid NOT NULL,
  title          text NOT NULL,
  description    text NOT NULL DEFAULT '',
  priority       text NOT NULL DEFAULT 'normal'
                 CHECK (priority IN ('low', 'normal', 'high', 'urgent')),
  labels         text[] NOT NULL DEFAULT '{}',
  assignee       text,
  position       integer NOT NULL,
  retry_count    integer NOT NULL DEFAULT 0 CHECK (retry_count >= 0),
  created_at     timestamptz NOT NULL,
  updated_at     timestamptz NOT NULL,
  UNIQUE (project_id, id),
  FOREIGN KEY (project_id, board_stage_id) REFERENCES board_stages(project_id, id)
);

CREATE INDEX board_stages_by_project ON board_stages(project_id, position, seq);
CREATE INDEX work_items_by_stage ON work_items(board_stage_id, position, seq);
CREATE INDEX work_items_by_labels ON work_items USING gin (labels);

-- folded into the attempts DDL above, not an ALTER:
--   project_id uuid NOT NULL REFERENCES projects(id),
--   work_item_id uuid,
--   origin_stage_id uuid,
--   FOREIGN KEY (project_id, work_item_id) REFERENCES work_items(project_id, id),
--   FOREIGN KEY (project_id, origin_stage_id) REFERENCES board_stages(project_id, id)

CREATE UNIQUE INDEX attempts_one_active_per_work_item
  ON attempts(work_item_id)
  WHERE work_item_id IS NOT NULL
    AND stage IN ('queued', 'generating', 'building', 'deploying');
```

**Renamed from the proposed contract.** The table is `board_stages`, not
`stages`, and work items point at it through `board_stage_id`. `attempts.stage`
already means the pipeline stage (`generating`/`building`/…), and a `stages`
table meaning board columns puts two unrelated concepts in every join. Renaming
later is a migration; renaming now is free. `attempts.origin_stage_id` keeps its
name and references `board_stages`.

**Composite foreign keys, not single-column ones.** The proposed contract had
`work_items.stage_id` and `work_items.project_id` as independent references, so
nothing stopped a work item in project A from sitting in project B's stage, or an
attempt from linking a work item of a different project. `(project_id,
board_stage_id)` and `(project_id, work_item_id)` close that at the database
level. The routing columns get the same treatment for the same reason. Note the
`ON DELETE SET NULL (column)` form: a bare `SET NULL` on a composite key would
also null `project_id`, which is not what anyone wants. That needs PG 15+; we
target 17.

**`labels` stays `text[]`.** The requirement is containment and equality, which
is exactly what an array plus a GIN index does (`labels @> ARRAY['urgent']`).
`jsonb` would work too but costs a JSON round-trip per read and gives nothing
back for this access pattern.

**`attempts_one_active_per_work_item` includes `queued` on purpose** and is
allowed to, because the project-level index does not cover `queued` and these
constraints are independent. Keeping `queued` in scope means a work item has at
most one attempt in flight, backlog included — which is what auto-start and
routing need, since a second queued attempt would route the item a second time
after the first finishes. The cost: a second submit for the same work item must
surface a typed conflict, not a raw constraint violation. The kanban change must
pre-check and return a domain error such as "attempt already in progress for this
work item"; the index is the backstop, not the error message.

**`position` has no unique constraint.** Reordering a board is a multi-row
update, and a unique `(project_id, position)` would need deferred constraints and
still break mid-transaction. Duplicate positions are tolerated and ties break by
`seq`, which is why both indexes carry `seq`.

**No failure route.** Failure is handled in place, not by moving the card: an
origin stage with `auto_start` re-submits while `retry_count` is under
`max_retries`, and otherwise the card stays put with a failed badge. That keeps
the routing graph to success edges, and `retry_count` lives on the work item
rather than the stage so two cards in one stage do not share a budget. Resetting
it on manual move, manual start, and success is board logic, not schema; the
column only guarantees it never goes negative.

Two things this schema cannot solve, for the kanban change to decide:
auto-start routing is still a graph (`on_success_stage_id`), so `A → B → A` is
expressible and would auto-start forever; and stage entry must be idempotent, or
a retry will submit a second attempt that `attempts_one_active_per_work_item`
rejects. A failed attempt frees that slot, so a retry can be inserted.

### Tests use testcontainers per test

Each test gets its own `postgres:17-alpine` container via `testcontainers`, so
tests keep running in parallel with no shared schema and no cleanup ordering. One
fixture helper returns a connected `PostgresStore`; `Config::local` takes the
resulting URL instead of a data directory. Production and dev use
`WORKBENCH_DATABASE_URL`, aimed at the compose service or an external instance.

### Schema creation takes an advisory lock

On open, the store runs `CREATE TABLE IF NOT EXISTS` and `CREATE INDEX IF NOT
EXISTS` inside a transaction holding `pg_advisory_xact_lock`, so several
processes starting at once cannot race DDL. No migration machinery: an older
database is abandoned.

## Risks / Trade-offs

- **Per-test containers slow the suite and can exhaust Docker.** Roughly 2–5s
  each, and a full suite keeps dozens alive at once. Mitigation: pin the image,
  prewarm it in CI, and cap concurrent containers at four — measured stable over
  repeated runs, where unthrottled startup occasionally failed to boot one.
- **The project loses its zero-dependency path.** `cargo test` and `cargo run`
  now need Docker or a reachable database. Mitigation: compose file carries the
  service; CI uses a service container; this is accepted in the proposal.
- **A race can surface as a failed claim.** Two workers claiming different
  attempts of the same project can both pass `NOT EXISTS`; the unique index makes
  the second `UPDATE` fail. Mitigation: treat that error as "no work", log at
  debug, retry next cycle — never fail the attempt over it.
- **Holding a transaction for the attempt's duration would poison the queue.**
  Mitigation: the claim commits before any adapter runs; adapters never run
  inside a database transaction.
- **Conversation tables land before their queries are written**, so the schema
  could drift from what the console needs. Mitigation: the contract is pinned in
  this design and the tables start empty, so adding a column is free until the
  conversational change starts its persistence tasks.
- **Two changes touch one schema.** Mitigation: one DDL site owned here, behavior
  specs owned there; a schema change made by either change must go through the
  schema function, not a second `CREATE TABLE`.
- **`PgListener` losing its connection silently.** Mitigation: the listener task
  reconnects with backoff and the poll timeout covers any gap.
- **Ordering by `timestamptz` would be unstable for fast inserts.** Mitigation:
  `seq` identity is the ordering key everywhere, as `AUTOINCREMENT` is today.
- **`.opencode/skills/verify` and docs describe SQLite.** Mitigation: update
  README, architecture, and verify during the change, not after.

## Migration Plan

No data migration. An existing `WORKBENCH_DATA_DIR` is reused for repositories,
worktrees, builds, and deployments; `workbench.db*` is ignored and its projects
and attempts are not imported. Deploying means adding the compose service and
setting `WORKBENCH_DATABASE_URL`; rollback is reverting the image, which returns
to SQLite against the untouched data directory.

Ordered in two PRs: the store swap first (SQLite-shaped pipeline semantics, no
dispatch change), then the durable queue replacing `TaskQueue`.
