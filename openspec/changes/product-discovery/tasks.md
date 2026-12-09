# Tasks

## 0. Prerequisite

- [x] 0.1 Confirm `orgs-and-tenancy` is merged: `Org` and `Membership` exist, HTTP handlers resolve an authenticated actor, and the MCP toolset can read it. If any is missing, stop; do not build a parallel identity path.

## 1. Discovery storage, HTTP surface and registry (PR 1)

- [x] 1.1 Add the discovery domain types to `crates/workbench-core/src/domain.rs`: `Persona`, `PersonaVersion`, `RosterEntry`, `UserStory`, `Job`, `DiscoveryRevision`, `DiscoveryWorkingSet`, ids, `Origin`, `Priority`, and the snapshot digest; verify unit tests cover construction and serde round-trips.
- [x] 1.2 Add the schema to `crates/workbench-core/src/store.rs`: `personas`, `persona_versions`, `project_roster`, `user_stories`, `jobs`, `discovery_revisions`, with foreign keys to `orgs` and `projects`, creator and editor columns, and a unique constraint on `(project_id, counter)`; verify a fresh database creates all tables and `SCHEMA_VERSION` is bumped.
- [x] 1.3 Add a store transaction or batch method so one call applies every operation and rolls back together; verify a failing operation leaves no row behind.
- [x] 1.4 Implement persona create, read, list, update and archive with version increments, `409` on a stale `base_version`, attribution, and the archive guard that ignores soft-deleted projects; verify store tests cover each case.
- [x] 1.5 Implement roster attach, re-pin and detach with the referenced-persona guard; verify tests cover a pinned attach, an idempotent re-attach, detach with a live story returning `409`, and detach after the referencing project is soft-deleted.
- [x] 1.6 Implement story and job CRUD with validation, roster membership checks, attribution and archive semantics; verify tests cover a missing criterion, an off-roster persona, and an archive keeping the row. Check that the persona's org matches the project's org.
- [ ] 1.7 Implement the working set read, the canonical digest, revision snapshots at attempt creation and approval, idempotent approval by digest, and the `409` on a counter race; verify tests cover no revision on edit, an identical-digest approval returning the existing revision, and two concurrent creations yielding one row.
- [x] 1.8 Add the limits from `WORKBENCH_MAX_PERSONAS_PER_ORG`, `WORKBENCH_MAX_STORIES_PER_PROJECT` and `WORKBENCH_MAX_JOBS_PER_PROJECT` to `config.rs` with defaults and startup validation; verify tests cover defaults, a custom value, and a zero value failing startup.
- [ ] 1.9 Change `Operation` in `crates/workbench-core/src/api.rs` to carry optional HTTP method and path plus optional MCP tool name, allow many operations to share a tool, and support more than one success status; verify the registry rejects an entry with neither surface and the contract tests assert distinct tool names rather than one tool per operation.
- [ ] 1.10 Add every discovery component schema to `api.rs`, including `discovery_revision` on the attempt and the new `specifying` stage value, and register the HTTP-only entity operations plus the three tools; verify `/openapi.json` describes each path and the MCP inventory is exactly the declared tool names.
- [ ] 1.11 Add the HTTP routes from the `product-discovery` spec, including the batch operation, with actor-resolved membership checks returning `404` across orgs; verify integration tests cover every route, `404` for a foreign project, and `409` for the guarded cases.
- [ ] 1.12 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`; verify all three pass.

## 2. Assistant tools, prompt and console (PR 2)

- [ ] 2.1 Add `get_discovery`, `search_personas` and `write_discovery` to the MCP toolset from the registry, and assert `approve_discovery` is not callable; verify MCP tests cover the happy path, an unknown project, an atomic batch rollback, the `search_personas` limit clamp, and the rejected approval call.
- [ ] 2.2 Assert the updated inventory in the MCP and chat contract tests; verify stdio and HTTP still return the same list.
- [ ] 2.3 Assemble the assistant prompt from the base rules plus a roster summary for the selected project, naming the three tools and the read-write loop; verify a chat test asserts the prompt names the tools and omits off-roster personas.
- [ ] 2.4 Add a scripted-model test that reveals a persona and a story and asserts one `write_discovery` call with two operations; verify a failing batch produces a reply that reports the failure and no success claim.
- [ ] 2.5 Render a discovery card in the console for `write_discovery` listing each operation and its target and carrying the write-tool approval decision, and a compact card for the read tools; verify a mocked thread renders an allowed batch, a denied batch and an error batch.
- [ ] 2.6 Add the Discovery destination to the console with the roster, stories, jobs, the revision strip, the unapproved marker, the newer-version marker, the approve action and the empty state, and add it to the navigation rail; verify a UI test covers approved, unapproved and empty projects.
- [ ] 2.7 Document the tools, the approval boundary and the configuration variables in `docs/architecture.md` and `README.md`; verify the names match the code.
- [ ] 2.8 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`; verify all three pass.

## 3. Specifying stage and render (PR 3)

- [ ] 3.1 Add the `Specifying` stage to `Stage` and the pipeline, between `Queued` and `Generating`, appending a log line and updating `updated_at`; verify tests cover the transition order and a failure keeping later stages out of the log.
- [ ] 3.2 Snapshot the working set and set `discovery_revision` when the attempt is created, so the submit response carries the counter; verify tests cover a pinned revision, an empty working set, and the field surviving a later working-set edit.
- [ ] 3.3 Implement the deterministic `## Product intent` renderer with total ordering, numbered criteria, the approval line and the empty-set line; verify a golden test asserts the exact block for a fixture revision and that two renders are byte-identical.
- [ ] 3.4 Add the `SpecWriter` port and an adapter with its own prompt that turns the pinned revision plus the request into the remainder of `SPEC.md`; verify a mock adapter test covers success and a model failure failing the attempt at `specifying`.
- [ ] 3.5 Write `SPEC.md` to the working tree and commit it through the `Repository` port before generation; verify an integration test asserts the file exists in the tree the agent receives and is committed.
- [ ] 3.6 Update the `verify` skill with a discovery smoke test: create a persona, attach it, create a story, start an attempt, inspect `SPEC.md` and the attempt's revision; verify the skill runs end to end against a local instance.
- [ ] 3.7 Update `docs/factory-design.md` where the implementation settled a detail and `docs/architecture.md` with the new stage; verify the documents name the stage order and the new tables.
- [ ] 3.8 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`; verify all three pass.
