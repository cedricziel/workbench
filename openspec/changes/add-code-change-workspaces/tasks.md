# Tasks

Four stacked PRs. Start after the thread-scoped chat (#22) and durable queue
(#25) changes have merged; the workspace operations assume a thread can resolve
its project.

## 1. PR 1 — Attached projects

- [x] 1.1 Add `RepositoryOrigin` (`managed`, `attached`) to `workbench-core` and a `repository_origin` field to `Project`; verify a serde round-trip and that every existing project fixture serializes the field
- [x] 1.2 Add the `projects.repository_origin` column, a unique index on `repository_url`, and `find_project_by_repository_url`; verify a store test round-trips both origins, rejects a duplicate repository URL, and leaves managed projects unchanged
- [x] 1.3 Add `Repository::validate_attached` to the local and Forgejo adapters; verify tests accept an absolute local path and a repository on the configured forge host, and reject a relative path, a foreign host, and a bare host mismatch with a trailing slash
- [x] 1.4 Change `Factory::create_project` to accept an optional repository URL, skip provisioning and rollback for a validated attachment, and record the origin; verify core tests with a fake repository assert no provision call, no delete on a later failed insert, and the correct origin
- [x] 1.5 Thread `repository_url` through the HTTP handler, `create_project` operation schema, MCP tool, and project component schema; verify API and MCP tests create an attached project and the contract test compares `repository_origin` in both payloads
- [x] 1.6 Document attachment in `README.md` and `docs/architecture.md` (origin, host validation, no deletion, no provisioning) and verify no doc claims every project is provisioned

## 2. PR 2 — Workspace lifecycle and files

- [x] 2.1 Add `Workspace`, `WorkspaceStatus`, and the workspace size limits to `workbench-core`; verify a domain test rejects a closed workspace for operations and accepts an open one
- [x] 2.2 Add the `workspaces` table with project and thread references, a unique open workspace per thread, and store methods to insert, get, close, and update publish fields; verify store tests cover idempotent insert, one-open-per-thread conflict, close, and reload
- [x] 2.3 Add `Paths::workspace_dir` for `$DATA/worktrees/ws-<id>` and `Paths::checks_dir`; verify a paths test keeps both outside the repository and worktree trees
- [x] 2.4 Implement `Factory::open_workspace` and `close_workspace`: resolve the thread's project, refuse an unscoped thread, reuse an open workspace, clone with `Repository::checkout`, capture the base commit, recreate a missing checkout, and close a thread's open workspace when the thread is deleted; verify core tests with a fake repository cover open, idempotent open, unscoped refusal, close, reopen after a deleted directory, and thread deletion
- [x] 2.5 Add `Repository::head` and `Repository::diff` to the local and Forgejo adapters; verify against a local bare repository that `head` returns the base commit, modified paths and untracked paths appear, and no commit is created
- [x] 2.6 Implement list, read, write, delete, and diff on an open workspace with lexical join plus canonical containment, `.git` refusal, symlink refusal, and the read/write/listing/diff caps; verify tests for traversal, absolute paths, symlink escape, `.git/config`, oversized content, and binary reads
- [x] 2.7 Wire the workspace service into `Factory` and `Server::build`, register `open_workspace`, `close_workspace`, `list_workspace_files`, `read_workspace_file`, `write_workspace_file`, `delete_workspace_file`, and `get_workspace_diff` in the operation registry, and add HTTP handlers plus MCP dispatch; verify the contract test walks both surfaces and API tests cover the conflict on a closed workspace
- [x] 2.8 Document workspace routes, paths, limits, and the thread-to-project rule in `docs/architecture.md` and the verify skill; verify a local instance opens, edits, diffs, and closes a workspace against an attached repository

## 3. PR 3 — Bounded checks

- [x] 3.1 Add `CheckKind`, `CheckResult`, and a `CheckRunner` port with a fake for tests; verify an invalid check name is refused before the runner is called
- [x] 3.2 Implement `CargoChecker` with fixed argv per check, cleared environment plus `PATH`/`HOME`/`CARGO_HOME`/`RUSTUP_HOME`/`TERM`/`CARGO_TARGET_DIR`, a ten-minute timeout, a 32 KiB output tail, and a per-workspace lock; verify adapter tests cover a passing fmt check, a failing clippy check, a missing secret in the child environment, and a timeout that kills the process
- [x] 3.3 Add `Factory::run_workspace_check` and register `run_workspace_check` over HTTP and MCP; verify a nonzero exit returns a normal result with its exit code, an unknown check is a tool error, and the contract test covers both surfaces
- [x] 3.4 Document the check set, timeout, output cap, and scrubbed environment, including the trusted-local warning; verify the verify skill runs all three checks on a workspace and reads the result

## 4. PR 4 — Publish pull requests

- [x] 4.1 Add the `PullRequests` port and a Forgejo client that opens and finds a pull request for a branch, reports unsupported for the local adapter, and redacts the token; verify mock-server tests for the create request, the existing-PR lookup, and a token-bearing error
- [x] 4.2 Add `Repository::publish_branch` for the local and Forgejo adapters, pushing `HEAD:refs/heads/<branch>` without force; verify a local bare repository receives the branch, `main` is unchanged, and a non-fast-forward push fails without a force push
- [x] 4.3 Implement `Factory::publish_workspace`: refuse an empty diff, commit with the title, choose the workspace branch, push, open or reuse the pull request, and store the branch and URL; verify core tests with fakes cover publish, empty-diff refusal, republish returning the same URL, and recovery when the URL was not stored
- [x] 4.4 Register `publish_workspace` over HTTP and MCP, include `branch` and `pull_request_url` in the workspace schema, and return them from open and publish; verify the contract test and an API test that publishes to a fake forge
- [x] 4.5 Add an end-to-end integration test that attaches a repository, opens a workspace, edits a file, runs fmt, publishes, and asserts the branch and pull request exist on a local Forgejo-compatible fake; verify no deployment row was created
- [ ] 4.6 Run the dogfood check against workbench itself: attach this repository, open a workspace, make a trivial edit, run `fmt` and `test`, publish, and verify the PR URL opens a real pull request with CI checks
- [x] 4.7 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `python3 scripts/test_deploy_truenas.py`, and the verify skill; verify all pass before opening PR 4
