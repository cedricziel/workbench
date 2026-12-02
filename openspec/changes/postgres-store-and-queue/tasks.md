# Tasks

## 1. PR 1 — Postgres store

- [x] 1.1 Add `sqlx` (postgres, runtime-tokio, uuid, chrono, json) and `testcontainers` as a dev dependency to the workspace manifest, remove `rusqlite`, and verify `cargo check --workspace` fails only where `SqliteStore` is still referenced
- [x] 1.2 Add `WORKBENCH_DATABASE_URL` to `Config` with a required-for-serve error message, drop `Paths::db_path`, and verify the config tests assert a missing URL fails startup and a present one is carried into the server
- [x] 1.3 Write `PostgresStore` with the schema, `seq` identity columns, `timestamptz`, `jsonb`, and the partial unique index from design.md, taking the advisory lock around DDL, and verify a store test creates the schema twice without error
- [x] 1.4 Port every `Store` method to `sqlx` with identical observable semantics; verify the ported store tests cover round-trips, newest-first listing on identical timestamps, duplicate-slug constraint, and a null deployment
- [x] 1.5 Replace `fail_non_terminal_attempts` with `fail_running_attempts`, update `recover()` to call it, and verify core store tests assert `generating`/`building`/`deploying` fail while `deployed`/`failed` are untouched
- [x] 1.6 Add a testcontainers fixture returning a connected `PostgresStore` plus its URL; verify a smoke test can insert and read a project against a live container
- [x] 1.7 Move the core, recovery, and adapters test fixtures onto the container fixture and verify `cargo test -p workbench-core -p workbench-adapters` passes
- [x] 1.8 Update `Server::build` to open `PostgresStore` from the URL and remove the SQLite path, and verify `cargo run -- serve` fails fast with a clear message when the URL is unreachable
- [x] 1.9 Move the server test harness in `tests/common/mod.rs` onto testcontainers, then verify `cargo test -p workbench-server` passes including restart, end-to-end, and serving tests
- [x] 1.10 Add a `postgres:17-alpine` service, volume, healthcheck, and `WORKBENCH_DATABASE_URL` to `deploy/truenas/compose.yaml`, keeping the structured compose object in the deploy script in sync, and verify the deploy script's mock-API test still passes
- [x] 1.11 Update the README configuration table, `docs/architecture.md` persistence and on-disk layout sections, and `.opencode/skills/verify` to describe Postgres; verify no doc still claims the database lives under `WORKBENCH_DATA_DIR`
- [x] 1.12 Add the `threads`, `messages`, and `approvals` tables, foreign keys, `CHECK` constraints, and indexes from design.md to the same schema function; verify a store test creates a thread with and without a project, rejects a message against an unknown thread, and rejects a status outside the allowed vocabulary
- [x] 1.13 Verify deleting a thread removes its messages and approvals while leaving other threads, projects, and attempts intact, and that message order is stable for rows inserted in the same transaction
- [x] 1.14 Add `board_stages` and `work_items`, the composite foreign keys that keep work items, stages, and attempts in one project, the `labels` GIN index, and the `work_item_id`/`origin_stage_id` columns on attempts; verify a store test rejects a work item pointing at another project's stage and rejects a stage routing to another project's stage
- [x] 1.15 Verify a work item accepts one queued attempt and rejects a second while the first is queued or running, and that a null `work_item_id` stays unconstrained
- [x] 1.16 Verify deleting a thread removes its messages and approvals while leaving other threads, projects, and attempts intact, and that message order is stable for rows inserted in the same transaction
- [x] 1.17 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`; verify all three pass before opening PR 1

## 2. PR 2 — Durable queue

- [ ] 2.1 Add `Store::claim_next_attempt` implementing the single-statement claim from design.md; verify a store test claims the oldest attempt, skips a project with a running attempt, and never returns a terminal or running attempt
- [ ] 2.2 Add a store test with two concurrent claims on one project and verify exactly one succeeds while the other observes no work and leaves its attempt `queued`
- [ ] 2.3 Add `Store::wakeup` returning an optional `Notify`, wire `PgListener` on a dedicated connection in `PostgresStore`, and emit `pg_notify` inside `insert_attempt`'s transaction; verify a store test observes a wakeup after an insert
- [ ] 2.4 Replace `TaskQueue` in `Factory` with the worker pool from design.md, expose `start_dispatch`, and verify submission wakes a worker without waiting for the poll interval
- [ ] 2.5 Add the configurable concurrency limit and verify an attempt-queue test asserts at most N attempts are in running stages while the rest stay `queued`
- [ ] 2.6 Update recovery to leave `queued` attempts alone and verify a restart test shows a queued attempt running after startup with no new submission
- [ ] 2.7 Verify a stopped worker mid-claim leaves the attempt `failed` after restart and never re-runs it
- [ ] 2.8 Verify a missed wakeup is recovered by the poll cycle, using a store whose wakeup returns `None`
- [ ] 2.9 Keep the existing ordering and concurrency guarantees green: verify `same_project_attempts_run_in_submission_order`, `same_project_attempts_never_overlap_and_newer_wins`, and `different_projects_run_concurrently` pass against Postgres
- [ ] 2.10 Update the attempts and architecture documentation to describe the database-backed queue, and verify no doc still describes an in-memory per-project channel
- [ ] 2.11 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and the verify skill; verify all pass before opening PR 2
