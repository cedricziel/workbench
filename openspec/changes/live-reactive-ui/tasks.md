# Tasks

## 1. Factory events

- [x] 1.1 Add a `workbench_core::Event` enum with `name()`/`payload()` for
      `project.created`, `project.updated`, `project.deleted`,
      `attempt.queued`, `attempt.updated`, and `deployment.activated`
      (`resync` stays transport-level); verify unit tests cover each name and
      payload shape.
- [x] 1.2 Add a `broadcast::Sender<Event>` created inside `Factory::new`, a
      process-local `AtomicU64` sequence attached to every event, and a
      `Factory::subscribe()` receiver; verify a subscriber receives an event
      with an increasing `id` and constructor call sites are unchanged.
- [x] 1.3 Publish project events after `create_project`, `rename_project`, and
      `delete_project` persist; verify a factory test receives the created,
      renamed, and deleted project and a failed mutation publishes nothing.
- [x] 1.4 Add a private `persist_attempt` helper that writes the attempt and
      publishes `attempt.updated`; route `transition`, the post-commit log
      write, and the failure path through it, and publish `attempt.queued` from
      `submit_attempt`; verify a test observes queued → generating → building →
      deploying → deployed in order and every attempt payload includes
      `project_id`.
- [x] 1.5 Publish `deployment.activated` after `Deployer::activate` succeeds;
      verify the event follows the `deployed` attempt event and carries the
      deployment URL.

## 2. Event stream endpoint

- [x] 2.1 Add `GET /api/events` returning `text/event-stream` with no-cache and
      no-buffering headers, an initial `resync` frame with the current `id:`,
      and named JSON frames with increasing `id:` values; verify an integration
      test reads `resync` first and a `project.created` frame after creating a
      project through the same router, then asserts the ids increase.
- [x] 2.2 Add a 15-second keep-alive comment and map broadcast `Lagged` to a
      `resync` frame without closing the stream; verify a unit test with a
      one-slot channel observes `resync` after two unconsumed events.
- [x] 2.3 Verify a dropped subscriber does not stop an attempt or other
      subscribers by running an attempt after dropping a receiver and asserting
      the attempt still reaches `deployed`.
- [x] 2.4 Reject a mismatched `Origin` on `GET /api/events` with `403` and
      allow requests without an `Origin`; verify both cases in an integration
      test.

## 3. Live state in the console

- [x] 3.1 Add `ui/src/events.ts` with the event union, payload guards, and an
      idempotent `applyLiveEvent` reducer for projects, attempts, deleted ids,
      `deployment.activated`, unknown names, and malformed payloads; verify
      Vitest covers create/update/delete, queued/updated, unknown, and invalid
      input.
- [x] 3.2 Add an `EventSource` wrapper that subscribes to the known names and
      reports open/closed status; verify a fake `EventSource` test dispatches
      events and the returned cleanup closes the source.
- [x] 3.3 Add `LiveProvider` with projects, attempts, deleted-project ids,
      `refreshProjects`, `rememberProject`, `useLiveProject`, and
      `useLiveAttempt`; mount it in `ui/src/main.tsx` around `<App/>`; on
      connect and `resync` refetch projects and known attempts; verify tests
      cover initial load, live upsert, deleted selection, and reconnect refetch.
- [x] 3.4 Add `getAttempt` to `ui/src/projects.ts` and move project loading in
      `App.tsx` onto `LiveProvider` while keeping `projectId`, `localStorage`,
      the selection context (`ScopeContext` today, `ShellContext` after the
      `ChatPage` extraction), and `ProjectSidebar`'s prop contract unchanged;
      verify existing project tests and `pnpm build` still pass.

## 4. Live surfaces

- [x] 4.1 Render `AttemptCard` from `useLiveAttempt(id) ?? snapshot` so stage,
      logs, error, and deployment update in place; verify a component test
      starts with `queued` and asserts `building` plus the deployment link after
      a live update.
- [x] 4.2 Render single-project cards and project-list rows from
      `useLiveProject(id)` and show a deleted state when the provider marks the
      id deleted; verify a rename updates the card and a delete replaces it
      with a deleted badge.
- [x] 4.3 Render attempt-list rows through a component that resolves
      `useLiveAttempt` per row; verify an attempt in the list advances stage
      without a new tool result.
- [x] 4.4 Verify the sidebar updates from events alone: create, rename, and
      delete through the API while the console is rendered and assert the rows
      change without calling `refreshProjects` from the test.

## 5. Documentation and verification

- [x] 5.1 Document the event types, `GET /api/events`, resync semantics, and
      the no-replay boundary in `docs/architecture.md`; verify every named event
      and route in the document matches the implementation.
- [x] 5.2 Update `.opencode/skills/verify/SKILL.md` with a live-update check:
      open the console twice, start an attempt in one tab, and confirm the other
      tab's attempt card advances and the deployment link appears.
- [x] 5.3 Run `cargo fmt --all -- --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace`, `cd ui && pnpm
test && pnpm build`, and `python3 scripts/test_deploy_truenas.py`; verify
      all pass.
