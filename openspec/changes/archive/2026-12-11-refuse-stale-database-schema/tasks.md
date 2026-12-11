# Tasks

## 1. Specify refusal behavior in store tests

- [x] 1.1 Add database tests proving a stale marker and an unversioned existing application table fail with the expected version guidance before DDL; run them against the configured Postgres test database and confirm they fail against current behavior
- [x] 1.2 Replace tests that expect stale or missing markers to reapply DDL with assertions for refusal, and verify fresh concurrent creation still succeeds

## 2. Refuse incompatible schemas

- [x] 2.1 Update schema inspection and locked creation flow to reject stale or unversioned existing schemas without DDL; run focused store tests
- [x] 2.2 Update README database-upgrade guidance and verify the guidance says to drop and recreate stale databases

## 3. Verify integration

- [x] 3.1 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`
