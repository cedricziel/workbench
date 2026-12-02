# Tasks

## 1. Foundation: dependencies, config, and data layout

- [x] 1.1 Add workspace dependencies `rusqlite` (features `bundled`) and `reqwest` (default features off, `json` + `rustls-tls`), wire them into `workbench-core` and `workbench-adapters`, and verify `cargo tree -p workbench-core | grep rusqlite` and `cargo tree -p workbench-adapters | grep reqwest` show the new crates.
- [x] 1.2 Add a `Config` type in `workbench-core` that reads `WORKBENCH_DATA_DIR` and the four `WORKBENCH_FORGEJO_*` variables, applies the documented defaults, and fails when host is set without owner or token; verify unit tests cover defaults, local mode, and each missing-variable error.
- [x] 1.3 Define data paths (`db_path`, `repos_dir`, `worktrees_dir`, `builds_dir`, `deployments_dir`, `askpass_path`) as methods on `Config` or a `Paths` helper; verify a unit test asserts every path is under `WORKBENCH_DATA_DIR` and none is under the worktrees directory.
- [x] 1.4 Check at startup that the `git` binary is available and return a `Config`/`Io` error naming `git` when it is not; verify a test that overrides `PATH` to an empty directory expects the startup error.

## 2. Domain and ports

- [x] 2.1 Replace `Job`/`JobId` with `Project`, `Attempt`, `ProjectId`, and `AttemptId` in `workbench-core::domain`, including a required `project_id`, stored `url`, and `Project::new`/`Attempt::new` constructors; verify `cargo test -p workbench-core domain::` passes with tests for the new constructors.
- [x] 2.2 Rename `BuildRequest` to `GenerationRequest` and keep `Stage`, `LogLine`, `Manifest`, `GeneratedProject`, `Artifact`, and `Deployment`; verify `cargo clippy --workspace --all-targets -- -D warnings` reports no remaining `Job`/`BuildRequest` references outside the migration commit.
- [x] 2.3 Implement slug allocation (`base = slugify(name)` or `project`, `-2`, `-3`, …, 48-char limit with base truncation) as a pure function taking a set of taken slugs; verify unit tests cover empty input, duplicates, truncation at 48, and a suffix that itself forces truncation.
- [x] 2.4 Replace `JobStore` with the `Store` trait (project + attempt methods, `fail_non_terminal_attempts`, `counts`) and add the `Repository` trait (`provision`, `checkout`, `commit_and_push`, `remove`) and the two-phase `Deployer` trait (`stage`, `activate`); verify the crate compiles with `todo!()`-free signatures and trait tests compile.
- [x] 2.5 Extend `Error` with `ProjectNotFound`, `AttemptNotFound`, `Repository`, and `Config`, remove `Error::NotFound`, and map each to a stable message; verify unit tests assert the display text used by HTTP/MCP errors.

## 3. SQLite persistence

- [x] 3.1 Implement `SqliteStore::open(path)` with WAL, `foreign_keys=ON`, `busy_timeout=5000`, `synchronous=NORMAL`, the schema from design decision 2, and `user_version=1`; verify a test opens a temp file, reads `PRAGMA journal_mode` and `PRAGMA user_version`, and reopens the same file successfully.
- [x] 3.2 Implement project insert/get/get-by-slug/list/`touch_project` using `spawn_blocking` around a mutexed connection, ordering by `seq DESC`; verify tests cover round-trip fields, newest-first order for same-millisecond inserts, and unique-slug violation mapping to a store error.
- [x] 3.3 Implement attempt insert/get/list-for-project/update and JSON encoding of `logs` and `deployment`; verify tests round-trip a deployed attempt with two log lines and a failed attempt with `deployment = NULL`.
- [x] 3.4 Implement `fail_non_terminal_attempts` in one transaction: non-terminal rows become `failed` with the restart reason and an appended log line, terminal rows unchanged; verify a test seeds `queued`, `generating`, `deployed`, and `failed` rows and asserts the exact resulting stages, errors, and log counts.
- [x] 3.5 Implement `Store::counts`; verify a test asserts counts after inserts and after recovery still match the rows.
- [x] 3.6 Delete `InMemoryStore` and update `workbench-core::lib` re-exports; verify `grep -r InMemoryStore crates/` returns nothing and `cargo test -p workbench-core` passes.
- [x] 3.7 Reject an unsupported `PRAGMA user_version` at open with a message telling the operator to use a fresh data directory; verify a test sets `user_version=99` and expects the open error.

## 4. Repository adapters

- [x] 4.1 Add a shared `GitRunner` in `workbench-adapters` that builds `tokio::process::Command`s with `GIT_TERMINAL_PROMPT=0`, `GIT_CONFIG_NOSYSTEM=1`, removal of `GIT_TRACE*`, and an optional askpass environment; verify unit tests inspect the constructed `Command` environment (or a small `git_env()` helper) for those keys.
- [x] 4.2 Write the askpass script at startup (`$DATA/git-askpass.sh`, mode 0700) that echoes `WORKBENCH_GIT_USERNAME` for username prompts and `WORKBENCH_GIT_TOKEN` otherwise; verify a test runs the script with both prompt strings and asserts the outputs, and asserts the file mode.
- [x] 4.3 Implement `LocalRepository::provision` as `git init --bare --initial-branch=main` at `$DATA/repos/<slug>.git` returning `file://<abs path>`; verify a test provisions, asserts the path is a bare repo (`git rev-parse --is-bare-repository`), and asserts the returned URL contains the slug.
- [x] 4.4 Implement `LocalRepository::checkout` as a fresh clone into `$DATA/worktrees/<attempt-id>` with an empty-repository branch bootstrap (`git checkout -b main`); verify tests cover first checkout into an empty bare repo and a second checkout that lands on `main`.
- [x] 4.5 Implement `LocalRepository::commit_and_push` with `git add --all`, one `commit --allow-empty -m "attempt <id>: <summary>"`, and `push origin HEAD:refs/heads/main`; verify tests assert one commit after the first attempt, two commits after a repeat with identical files, and that the attempt id appears in each message.
- [x] 4.6 Assert build/deploy artifacts cannot enter commits: run the real pipeline layout in a test (worktree sibling to `builds/` and `deployments/`) and verify `git ls-tree -r HEAD` contains only agent files.
- [x] 4.7 Implement `LocalRepository::remove` and repository failure mapping so a missing repo, failed clone, or failed push returns `Error::Repository`; verify tests cover `remove`, a push to a deleted bare repo, and the exact error variant.
- [x] 4.8 Implement `ForgejoRepository` provisioning, checkout, commit/push, and delete against the Forgejo HTTP API with `reqwest` (org endpoint, user endpoint fallback on 404, `full_name` verification, `auto_init=false`, `private=true`); verify request-shape tests against a local mock HTTP listener assert method, path, auth header, body, and the mismatch-cleanup call.
- [x] 4.9 Redact the token from every captured git and HTTP error before it reaches `Error::Repository` or logs; verify a unit test passes a synthetic stderr containing the token and asserts the stored message does not.

## 5. Factory, project creation, and attempt queue

- [x] 5.1 Rebuild `Factory` around `Arc<dyn Store>`, `Arc<dyn Repository>`, `Arc<dyn Agent>`, `Arc<dyn Builder>`, `Arc<dyn Deployer>`, and the data paths; verify `cargo test -p workbench-core factory::` compiles and existing pipeline tests are updated to the new constructor.
- [x] 5.2 Implement `Factory::create_project(name)` under a creation mutex: allocate slug, provision, insert, roll back the repository on insert failure; verify tests cover a unique slug, `project` default, `-2` suffix, and a failing store insert that triggers `Repository::remove`.
- [x] 5.3 Implement `Factory::submit_attempt(project_id, prompt)` validating a non-empty prompt and existing project, inserting a `queued` attempt with an initial log line, and returning before generation starts; verify tests cover empty prompt, unknown project, and a response observed while the stage is still `queued`.
- [x] 5.4 Implement `TaskQueue` with one unbounded mpsc channel and worker per project, FIFO delivery, worker exit, and generation-checked map cleanup; verify a test submits three attempts with a blocking first adapter call and asserts execution order and that the map is empty after completion.
- [x] 5.5 Run the pipeline per attempt: `generating` → checkout + agent, `building` → builder, `deploying` → deployer stage, persist `deployed`, then `deployer.activate`; verify an integration test reaches `deployed` with one log line per transition and a deployment whose `url` equals the project `url`.
- [x] 5.6 Ensure any stage error sets `failed`, records the error, appends a log line, leaves `deployment` absent, and never calls a later stage; verify tests inject failures in checkout, generate, build, and stage, asserting stage, error, and missing deployment.
- [x] 5.7 Ensure attempts on different projects run concurrently while same-project attempts never overlap; verify a test with two projects and a barrier adapter observes both pipelines in flight, and a one-project test observes no overlap and newer content last.
- [x] 5.8 Touch `project.updated_at` on terminal attempt transitions and expose `Factory::list_projects`, `Factory::get_project`, `Factory::list_attempts`, `Factory::get_attempt`; verify tests assert project timestamps advance and reads return only the project's own attempts.

## 6. Deployment, serving, and startup recovery

- [x] 6.1 Rewrite `LocalDeployer` to stage into `deployments/<project-id>/<attempt-id>.tmp`, rename to the final version dir, and return `Deployment { url: /apps/projects/<slug>/, target, adapter }` without touching `current`; verify tests assert the version tree exists, `current` does not, and the returned URL uses the slug.
- [x] 6.2 Implement `LocalDeployer::activate` writing `current.tmp` then renaming to `current` with the attempt id; verify a test activates two attempts and asserts `current` contains the newer id and the older version tree is untouched.
- [x] 6.3 Add startup reconciliation that points each project's `current` at its newest `deployed` attempt with a deployment, or removes it when there is none; verify tests cover a missing pointer, a stale pointer, and no deployed attempts.
- [x] 6.4 Implement slug-based app serving: `/apps/projects/:slug` → 308, index and nested files resolved through `current`, canonicalization + containment, unknown slug/missing file/symlink escape → 404, content types preserved; verify axum handler tests cover each case including `../` and a symlink that escapes.
- [x] 6.5 Rebuild `build_factory` as the composition root: create dirs, open the store, run recovery and reconciliation, select `Repository` by config, and return the factory plus deployment root; verify a test builds a factory twice on one temp directory and observes the same project and attempt counts.

## 7. HTTP surface

- [x] 7.1 Replace the router with project-first routes (`/api/health`, `/api/projects`, project reads, project attempts, `/api/attempts/:id`, app routes) and delete the `/api/requests` and `/apps/:id` routes; verify tests assert `201/200/400/404` for each new route and `404` for every removed route.
- [x] 7.2 Implement project creation parsing (optional string `name`, reject invalid JSON, non-string, and unknown fields) and map errors to `400 {"error": ...}`; verify tests cover `{}`, `{"name":"Coffee Shop"}`, `{"name":42}`, and malformed JSON.
- [x] 7.3 Implement project reads/lists with newest-first ordering and UUID parsing (`400` for non-UUID, `404` for unknown); verify tests assert order, single reads, and both error statuses.
- [x] 7.4 Implement attempt submission and reads with the same UUID/error rules, including `404` for an unknown project on both submission and listing; verify tests assert a `201` attempt has the right `project_id` and `queued` stage and that `GET /api/attempts/:id` returns logs and deployment.
- [x] 7.5 Update health to `{"status":"ok","projects":n,"attempts":m}` from `Store::counts`; verify a test creates one project and one attempt, calls health, restarts on the same directory, and sees the same counts.
- [x] 7.6 Update `main.rs`/`AppState` wiring for the new factory shape and deployment root, keeping `serve` and `mcp` commands; verify `cargo build -p workbench-server` succeeds and both commands start on a temp data dir.

## 8. MCP surface

- [x] 8.1 Replace the tool inventory with exactly `create_project`, `list_projects`, `get_project`, `submit_attempt`, `list_attempts`, `get_attempt`, each with the documented `inputSchema` and `additionalProperties: false`; verify a test asserts the exact name list and required fields.
- [x] 8.2 Implement `create_project` and `list_projects` by delegating to `Factory`, returning JSON text content and `isError` for invalid arguments; verify tests cover a named project slug, newest-first listing, and a non-string name.
- [x] 8.3 Implement `get_project` and `get_attempt` with required id validation and messages that name the missing record; verify tests cover a missing id, unknown id, and a successful read.
- [x] 8.4 Implement `submit_attempt` (required `project_id` and non-empty `prompt`) and `list_attempts`; verify tests assert no attempt is created for a missing/unknown project or empty prompt, and that listing is project-scoped.
- [x] 8.5 Keep the transport contract and unknown-tool behavior intact: notifications unanswered, unknown tool → `-32602`, stdout protocol-clean; verify tests cover notification silence, unknown tool, and a line-by-line stdout parse.

## 9. Web UI

- [x] 9.1 Rewrite `static/index.html` for project-first flow: create project, list projects with slug/repository/URL, open a project, submit a prompt, poll attempts, show stage/logs/error/deployment, and link the app URL; verify manually with `cargo run -p workbench-server -- serve` against a temp data dir that a project can be created and an attempt reaches `deployed`.
- [x] 9.2 Remove every job/UUID URL from the UI and use only `/api/projects*`, `/api/attempts/:id`, and `/apps/projects/<slug>/`; verify `grep -n "api/requests\|/apps/.*uuid\|job" crates/workbench-server/static/index.html` returns no stale references.
- [x] 9.3 Add UI error handling for `400` and `404` API responses without breaking the page; verify by creating a project, stopping the server, and confirming the UI shows an error instead of throwing.

## 10. Configuration, Dockerfile, and deployment template

- [x] 10.1 Install `git` in the Docker runtime stage (and build stage if tests run there) and confirm the image contains `git --version`; verify `docker build -t workbench:verify .` and `docker run --rm workbench:verify git --version` succeed.
- [x] 10.2 Pass the `WORKBENCH_FORGEJO_*` variables through `deploy/truenas/compose.yaml` as optional environment entries without secrets in the file; verify `docker compose -f deploy/truenas/compose.yaml config` (with placeholder `__IMAGE__`/`__PORT__`) renders and that no token literal is present.
- [x] 10.3 Verify the container starts with only `WORKBENCH_DATA_DIR=/data` and no Forgejo variables, creates the DB and `repos/`, and reports healthy; verify `curl -fsS http://127.0.0.1:18789/api/health` returns the new counts shape.

## 11. Documentation

- [x] 11.1 Update `README.md` quick start, HTTP examples, MCP tool list, configuration table, and layout for projects/attempts and the local repository default; verify every command in the README runs against a temp data dir.
- [x] 11.2 Update `docs/architecture.md` pipeline diagram, domain table, ports/adapters, route table, MCP table, on-disk layout, failure semantics, and the removed in-memory/job statements; verify no `Job`, `JobStore`, `InMemoryStore`, `/api/requests`, or `/apps/<job` references remain (`grep -rn`).
- [x] 11.3 Update `docs/deployment.md` persistence notes (SQLite on the volume) and add the Forgejo repository variables and their local fallback; verify the documented variables match `Config` exactly.
- [x] 11.4 Update `.opencode/skills/verify/SKILL.md` steps 2 and 3 to create a project, submit an attempt, poll it, fetch `/apps/projects/<slug>/`, and call the six MCP tools; verify the skill's commands run unchanged against a temp data dir.

## 12. End-to-end verification

- [x] 12.1 Add a server integration test that creates a project, submits two attempts, waits for `deployed`, and asserts two commits in the project's repository plus stable URL content from the second attempt; verify the test passes offline with no `WORKBENCH_FORGEJO_*` variables set.
- [x] 12.2 Add a restart integration test: deploy an attempt, drop the factory, rebuild on the same data dir, and assert the project, attempt, deployment, and served page survive while a `generating` seeded attempt becomes `failed`; verify the test asserts both outcomes.
- [x] 12.3 Add a failure-isolation test: deploy content A, force the next attempt's push to fail, and assert the attempt is `failed`, the repository remains readable, a later attempt can start, and `/apps/projects/<slug>/` still serves A; verify the test runs through HTTP handlers.
- [x] 12.4 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `python3 scripts/test_deploy_truenas.py`; verify all four exit zero.
- [x] 12.5 Run the full `verify` skill (HTTP, MCP, container) on isolated temp data and ports, and confirm cleanup leaves no processes or directories behind; verify each step's expected output is observed.
