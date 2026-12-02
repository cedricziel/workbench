# Tasks

## 1. Domain, store, and factory lifecycle (PR 1)

- [x] 1.1 Add `deleted_at: Option<DateTime<Utc>>` to `Project` with `None` in `Project::new`, and verify the existing domain tests still pass and a new test asserts the field serializes as `deleted_at: null`.
- [x] 1.2 Add `deleted_at TEXT` to the `projects` schema, bump `USER_VERSION` to `2`, and verify opening an old `user_version` still fails with the fresh-data-directory message while a new database round-trips a project with a null and then a non-null marker.
- [x] 1.3 Filter `get_project`, `get_project_by_slug`, `list_projects`, and `counts` on `deleted_at IS NULL`, and join `projects` in `get_attempt`; verify store tests cover hidden deleted projects and excluded attempt counts.
- [x] 1.4 Add `Store::update_project` and `Store::delete_project` (or equivalent) that preserve slug/repository/URL, set `updated_at`, and prefix a repeat delete with a not-found result; verify store tests cover rename and idempotency.
- [x] 1.5 Add `Factory::rename_project` (trimmed, non-empty name) and `Factory::delete_project` (soft delete), and verify factory tests cover rename, delete, deleted-project reads, attempt submission after delete, and attempts of a deleted project.
- [x] 1.6 Verify `cargo test -p workbench-core` passes and `cargo clippy -p workbench-core --all-targets -- -D warnings` is clean.

## 2. Operation registry and OpenAPI (PR 2)

- [x] 2.1 Add `crates/workbench-core/src/api.rs` with the `Operation`/`McpTool` types, component schema constants, and the nine project/attempt/health operations; verify a unit test asserts unique operation ids, methods, paths, and tool names.
- [x] 2.2 Implement `api::openapi()` producing an OpenAPI 3.1 object with `paths`, path parameters, request bodies, responses, and `components.schemas`; verify a unit test asserts each operation path/method and that every `$ref` target exists.
- [x] 2.3 Implement `api::mcp_tools()` from the registry and verify a unit test asserts each tool carries a description, object input schema, and annotations matching its read-only flag.
- [x] 2.4 Replace the hand-written array in `workbench-server/src/mcp.rs` with `api::mcp_tools()` plus the MCP-only `wait_for_attempt` helper, and verify the existing MCP transport tests still pass with the updated inventory.
- [x] 2.5 Add `update_project`, `delete_project`, and `get_health` dispatch arms that reuse `Factory` methods and validate exactly the registry's arguments; verify tests cover success, blank name, unknown id, and extra fields.
- [x] 2.6 Export `api` from `workbench-core` and add `GET /openapi.json` in `web.rs`; verify an HTTP test asserts `200`, `application/json`, and a `3.1` version with the expected paths.
- [x] 2.7 Add the contract test that walks `OPERATIONS`, exercises every HTTP route with real ids, compares the MCP inventory, and checks payload keys against schema properties; verify it fails when a registry entry's route or tool is removed.
- [x] 2.8 Verify `cargo test -p workbench-server` and `cargo clippy -p workbench-server --all-targets -- -D warnings` pass.

## 3. HTTP management routes (PR 3)

- [x] 3.1 Add `PATCH /api/projects/{id}` with strict body parsing (`name` only, non-empty), returning the updated project; verify tests cover success, blank name, unknown field, invalid JSON, unknown id, deleted id, and unchanged slug/url.
- [x] 3.2 Add `DELETE /api/projects/{id}` returning `200` with `deleted_at`; verify tests cover success, list exclusion, repeat delete, reads, app URL `404`, and attempt submission rejection.
- [x] 3.3 Update `GET /api/health` counts to exclude soft-deleted projects and their attempts; verify tests cover the count change after delete.
- [x] 3.4 Update the route-status matrix and serving tests so a deleted project's app and nested asset return `404` while a sibling project still serves.
- [x] 3.5 Verify `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` pass.

## 4. Console project sidebar (PR 4)

- [x] 4.1 Add `ui/src/projects.ts` with typed fetch helpers for list/create/rename/delete and a Vitest test for request shapes and error propagation.
- [x] 4.2 Replace the scope dropdown with a `ProjectSidebar` that lists live projects, marks the active one, includes the "no project" option, and persists the selection under `workbench.project`; verify the remembered id is cleared when the project is absent.
- [x] 4.3 Add create flow (name input, submit, reload, select) and verify empty input still creates the default project and failures render a dismissible error.
- [x] 4.4 Add inline rename (Enter/blur save, Escape cancel, blank cancels) and verify the row updates while the slug and selection stay fixed.
- [x] 4.5 Add confirmed delete (two-step control) that reloads the list and clears an active selection; verify cancelling leaves the project selected.
- [x] 4.6 Show app and repository links for the active project, keep the existing chat/runtime scoping, and verify the layout stacks the sidebar at narrow widths.
- [x] 4.7 Verify `pnpm --dir ui build` and `pnpm --dir ui test` pass, then build the UI into `crates/workbench-server/static/` and confirm `/` serves it.

## 5. Documentation and verification (PR 5)

- [x] 5.1 Update `docs/architecture.md` with the operation registry, `/openapi.json`, the new routes and MCP tools, soft-delete semantics, and the `user_version` bump; verify every listed route exists in `web.rs`.
- [x] 5.2 Update `README.md` with the project-management endpoints, MCP tool list, and OpenAPI URL; verify the examples match the implemented request and response shapes.
- [x] 5.3 Update `.opencode/skills/verify/SKILL.md` to create, rename, delete, and switch projects through the UI and to fetch `/openapi.json`; verify the skill runs end to end against a fresh local instance.
- [x] 5.4 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `python3 scripts/test_deploy_truenas.py`; verify all pass.
- [x] 5.5 Run `openspec validate multi-project-management --strict` and verify the change is valid before archiving.
