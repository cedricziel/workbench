# Design

## Context

See [proposal.md](proposal.md) for motivation. The pieces this design builds on:

- `Factory` is the only entry point surfaces use; adapters are chosen in
  `Server::build`.
- Attempts own `$DATA/worktrees/<attempt-id>` and always push `main` through
  `Repository::commit_and_push`.
- The MCP inventory is generated from `workbench-core::api::OPERATIONS`; the
  contract test walks that registry against both surfaces.
- Threads, thread messages, and approvals land with the conversation change and
  live in the same Postgres schema.
- Postgres is the only durable store; filesystem holds repositories, worktrees,
  builds, and deployments. There is no migration path.

## Goals / Non-Goals

**Goals:**

- One editable checkout per thread, isolated from attempts and from other
  threads.
- A model-facing toolset that is safe by construction: named file operations, a
  fixed check set, no shell, bounded sizes and time.
- Publishing that leaves `main` and deployments alone.
- Attaching repositories without turning workbench into an arbitrary-URL git
  proxy.

**Non-Goals:**

- Autonomous coding attempts driven by the board. This is the human-in-the-loop
  path; the same workspace and publish primitives are reused later.
- A real sandbox for untrusted code. Checks run as the server user with a
  scrubbed environment and a timeout.
- Container builders or deployers for generated apps.
- Per-user authorization or per-project ownership.
- Multiple workspaces per thread, or workspace branches shared across threads.

## Decisions

### Workspace is thread-scoped and durable

A workspace is one row keyed by a UUID with a unique open workspace per
`thread_id`. The thread resolves the project; an unscoped thread is refused.
This matches the console's conversation model and gives concurrent chats
separate checkouts. A project-scoped workspace was rejected because two tabs
would edit the same tree, and an in-memory map was rejected because branch and
pull-request state must survive a restart.

Rows live in a `workspaces` table in the shared Postgres schema. The checkout
itself lives at `$DATA/worktrees/ws-<workspace-id>`, a sibling of attempt
worktrees, so `git add --all` in either never sees the other.

Opening is idempotent: a unique partial index on open rows for a thread makes a
racing second open observe the existing workspace instead of creating another.
If the directory disappeared (volume restore, manual cleanup), the next
operation clones the project repository again rather than failing. A closed
workspace is terminal; opening the thread again creates a new workspace.

### Attach is an explicit project origin

`Project` gains `repository_origin` (`managed` or `attached`) and
`POST /api/projects` gains an optional `repository_url`. The active repository
adapter validates the URL:

- **Forgejo:** scheme and host must equal the configured
  `WORKBENCH_FORGEJO_HOST`; the path must name a repository on that host. The
  owner does not have to be the provisioning organization, so a personal or
  existing project repository can be attached. Host equality is what keeps the
  forge token from being sent to an attacker-supplied server.
- **Local:** an absolute path or `file` URL.

A unique index on `repository_url` stops the same repository from backing two
projects. Attaching never calls the forge's create/delete API; deleting an
attached project stays soft because project deletion is already soft.

Alternative considered: a single configured "self" repository seeded at
startup. It is smaller, but it cannot express any other repository and would
need a second path later.

### Repository port grows workspace primitives

`Repository` gains:

```rust
fn validate_attached(&self, url: &str) -> Result<()>;
async fn head(&self, dir: &Path) -> Result<String>;
async fn diff(&self, dir: &Path) -> Result<RepoDiff>;
async fn publish_branch(&self, project: &Project, dir: &Path, branch: &str, message: &str)
    -> Result<()>;
```

`commit_and_push` keeps its attempt semantics. `publish_branch` commits the
working tree and pushes `HEAD:refs/heads/<branch>` without force. The Forgejo
and local adapters both implement the git half; only Forgejo can open a pull
request.

A separate `PullRequests` port owns forge pull-request calls:

```rust
fn supports(&self) -> bool;
async fn open(&self, project: &Project, request: NewPullRequest) -> Result<PullRequest>;
async fn find(&self, project: &Project, branch: &str) -> Result<Option<PullRequest>>;
```

Separating it from `Repository` keeps the local adapter honest (it implements
git but reports no pull requests) and keeps API tokens out of the repository
trait. The wiring passes `None` when the local adapter is active.

### Checks are a closed set behind a port

`CheckRunner` accepts a `CheckKind` (`fmt`, `clippy`, `test`) and a directory,
and returns exit code, combined output, duration, and timeout state. The cargo
adapter:

- maps each kind to a fixed argv, never a shell;
- clears the child environment and sets only `PATH`, `HOME`, `CARGO_HOME`,
  `RUSTUP_HOME`, `TERM`, and `CARGO_TARGET_DIR`;
- points `CARGO_TARGET_DIR` at `$DATA/checks/<workspace-id>/target`, outside the
  checkout, so `target/` never appears in a diff or a commit;
- enforces a ten-minute timeout, kills the process group, and caps the returned
  output tail at 32 KiB;
- serializes checks per workspace so two runs do not fight over cargo locks.

Non-zero exit is a normal result, not a tool error: the model needs to read the
failure. Invalid names, missing workspaces, and timeouts are errors.

Alternative considered: a Docker-per-check sandbox. It is the right eventual
answer, but it needs image management, socket policy, and cache volumes, and
the deployed container does not currently expose a Docker socket. The scrubbed
environment and timeout bound the blast radius until that lands.

### Workspace tools join the shared registry

All nine operations are registry entries with HTTP routes and MCP tools rather
than chat-only tools. This preserves the one-inventory rule and makes the
contract test cover them. File operations use query paths plus a JSON body for
writes because that is easier to exercise than multipart.

Limits: listing 1,000 entries and depth 8; reads 256 KiB; writes 1 MiB; diff
64 KiB; check output 32 KiB. Large results are refused or marked truncated;
they are never silently cut.

Paths are joined lexically, then canonicalized and checked to start with the
canonical workspace root. Symlinks are never followed for reads or writes, and
`.git` is refused even inside the root. Repository metadata is only touched by
git commands the server runs itself.

### Publishing is branch-first and idempotent

Publishing computes a branch name from the workspace id
(`workbench/ws-<first 8 hex>`), commits the tree with the supplied title as the
subject, pushes the branch, and opens a pull request against `main`. The
workspace row stores the branch and URL.

A second publish for the same workspace pushes to the stored branch and returns
the stored URL without calling the forge again. If the push succeeded but the
forge call crashed before the URL was stored, the next publish looks the branch
up with `find` before opening a duplicate. An empty diff is refused before any
push. A failed forge call leaves the workspace open and the local commit in
place; publishing again is safe.

`main` is never a push target, no force push is issued, and the deploy pipeline
is untouched. Publishing a `managed` project is allowed too; it simply opens a
PR against that generated repository.

### Factory owns the workspace operations

Surfaces continue to call `Factory`, never adapters. `Factory` holds the
`PullRequests` and `CheckRunner` ports and implements the workspace methods;
path and limit helpers live in a `workspaces` module. `Server::build` picks the
Forgejo or local adapters and the cargo checker, so tests can substitute fakes
without a forge or a toolchain.

Workspace operations are not attempts: they do not enter the queue, do not
write attempt rows, and do not change a project's deployment. Thread deletion
closes its open workspace best-effort; a directory left behind is pruned by the
same path cleanup that removes closed workspaces.

## Risks / Trade-offs

- **Checks execute repository code with server privileges** → scrubbed
  environment, fixed argv, timeout, container deployment. Documented as
  trusted-local until a sandbox lands.
- **Attached repositories widen what the forge token can reach** → host
  equality validation; no arbitrary hosts; token redaction in errors.
- **Large repositories and files can flood a model turn** → caps on every
  read/list/diff/check result and a clear truncated marker.
- **Cargo writes into the checkout** → `CARGO_TARGET_DIR` is outside; a shared
  cargo cache is mounted read-only or reused by `CARGO_HOME` so checks do not
  re-download the world.
- **A model can publish a bad pull request** → CI gates it, the PR is explicit,
  and nothing deploys from a branch.
- **An orphaned workspace after a crash** → rows persist; a missing checkout is
  recreated; closed rows keep their history.
- **Attached URL is clonable only with different credentials** → clone failure
  is reported without leaking the token; the operator fixes the URL or token.

## Migration Plan

No migration. `projects` gains a `repository_origin` column and `workspaces` is
a new table; both are created by the existing schema function. Deployment
expects a fresh database, consistent with the project's no-backward-
compatibility rule. Rollback is redeploying the previous image against a fresh
database; workspaces and branches on the forge are left in place.

## Open Questions

None blocking. The eventual sandbox implementation and a UI for browsing
workspaces can be decided without changing these contracts.
