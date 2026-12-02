# Tasks

## 0. Prerequisites

- [ ] 0.1 Rebase onto `postgres-store-and-queue` and verify `board_stages`, `work_items`, the attempt link columns, `attempts_one_active_per_work_item`, and the priority check exist in the store schema
- [ ] 0.2 Rebase onto `live-reactive-ui` and verify `GET /api/events`, `workbench_core::Event`, and the single `LiveProvider` are present
- [ ] 0.3 Rebase onto the `ChatPage` extraction and verify `ShellContext`, `ChatPage`, and the shared `ProjectSidebar` seam

## 1. Core domain and store (PR 1)

- [ ] 1.1 Add `BoardStage`, `WorkItem`, `Priority`, `Board`, `WorkItemDetail`, and `Overview` domain types plus nullable `work_item_id`/`origin_stage_id` on `Attempt`; verify serde round-trips and ordering helpers in `domain.rs` tests
- [ ] 1.2 Add the `BoardStore` port and `Error::Conflict`; verify a fake implementation and error mapping are covered by core tests
- [ ] 1.3 Implement stage create, update, delete, and ordered listing with empty-name, last-stage, non-empty-delete, and success-target clearing rules; verify store tests assert each refusal and each success
- [ ] 1.4 Implement success-graph cycle validation inside the stage write transaction, locking the project's stages; verify tests reject a self-route and a two-stage cycle with a named path and accept a linear route
- [ ] 1.5 Implement work-item create, update, delete, move, board read, detail read, and overview; verify tests cover label normalization, cross-project rejection, ordering and renumbering, one-active-attempt deletion refusal, and deleted-project exclusion
- [ ] 1.6 Change `Store::insert_project` to write the project and its three default stages in one transaction; verify a failed stage insert leaves no project and a created project's board is ordered as specified
- [ ] 1.7 Add `Factory::create_work_item`, `move_work_item`, `start_work_item`, `create_stage`, `update_stage`, and `delete_stage`; verify unit tests cover prompt fallback, retry reset, auto-start idempotence, and typed conflicts
- [ ] 1.8 Add `Factory::settle_attempt` and call it after terminal attempt writes and recovery; verify tests cover success routing, auto-start on the success target, retry in place up to the cap, exhausted budget, manual move winning, and a retry inserted only after the terminal write
- [ ] 1.9 Add the additive `board.updated` event and publish it after structural writes and settlement moves; verify event tests assert the payload and that a failed write publishes nothing

## 2. API, MCP, and registry (PR 2)

- [ ] 2.1 Add all board and overview operations plus their component schemas to `workbench_core::api::OPERATIONS`, including nullable attempt link fields; verify the registry uniqueness and OpenAPI reference tests pass
- [ ] 2.2 Add the HTTP board, stage, work-item, and overview routes with `409` conflict mapping; verify HTTP tests cover each success, validation failure, unknown/deleted project, cycle, last-stage, non-empty-stage, and active-attempt case
- [ ] 2.3 Add MCP dispatch for every board and overview tool; verify tests cover board read, item detail, create/move/start, cycle refusal, and that invalid arguments are tool errors
- [ ] 2.4 Extend the contract test to walk the new operations; verify every board operation answers over HTTP and appears in MCP and OpenAPI with no board-only MCP tool
- [ ] 2.5 Add an overview test with multiple projects and a soft-deleted project; verify counts, running items, needs-attention items, and deployment URLs match the fixtures

## 3. Shell and overview (PR 3)

- [ ] 3.1 Split `App` into `AppShell` with routes and the `Overview | Board | Chat` navigation rail, keeping selection, `workbench.project`, the header, and `ShellContext` unchanged; verify component tests cover destination switching, selection persistence, and Board-with-no-project
- [ ] 3.2 Add explicit server routes for `/projects/:slug/board` and `/projects/:slug/chat` that serve the embedded index without shadowing `/api`, `/mcp`, or `/apps`; verify serving tests cover each route and the fallback
- [ ] 3.3 Build `OverviewPage` against `GET /api/overview` with stage counts, running counts, needs-attention counts, and deployment links; verify tests cover loading, empty, error, and project selection
- [ ] 3.4 Update the chat destination to render `ChatPage` under the shell and remove the chat-only landing assumption; verify existing conversation tests still pass and the build-from-chat path still works

## 4. Board UI (PR 4)

- [ ] 4.1 Build `BoardPage` with ordered columns and cards, latest-attempt state, and inline card creation; verify component tests cover column order, card order, priority/labels/assignee, and the failed marker
- [ ] 4.2 Add stage settings for rename, move left/right, auto-start, success target, retry budget, and delete; verify tests cover cycle refusal, non-empty delete refusal, and last-stage refusal
- [ ] 4.3 Add drag-and-drop and a keyboard-equivalent move control for within-column and cross-column moves; verify tests cover drop index, cross-column auto-start, reorder-without-start, and keyboard parity
- [ ] 4.4 Add the card side panel with description, metadata, retry count, attempt history, logs, errors, deployment link, Start, Edit, and guarded Delete; verify tests cover history order, start, active-delete refusal, and panel refresh on an attempt event
- [ ] 4.5 Add label and assignee filters with composition and clearing; verify tests cover each filter, combined filters, and empty columns remaining visible
- [ ] 4.6 Add the shared live subscription hook to `LiveProvider` without a second `EventSource`; verify tests cover attempt upsert by `work_item_id`, `board.updated` refetch, `resync` refetch, unknown-event ignore, and reconnect refetch
- [ ] 4.7 Add board empty, missing-project, deleted-project, and request-error states plus keyboard and mobile affordances; verify each state is reachable and no request failure blanks the last known board

## 5. Docs and verification

- [ ] 5.1 Document the board model, stage policy, default stages, routes, tools, and live behavior in `docs/architecture.md` and `README.md`; verify every documented route, tool, and field matches the registry
- [ ] 5.2 Update `.opencode/skills/verify/SKILL.md` with board smoke checks: create a project, create and move a card, auto-start, success routing, retry exhaustion, cycle refusal, overview, and live refresh; verify the skill runs end to end
- [ ] 5.3 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cd ui && pnpm test && pnpm build`, and `python3 scripts/test_deploy_truenas.py`; verify all pass
