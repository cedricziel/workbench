# Design

## Context

Workbench is a three-crate workspace: `workbench-core` (domain, ports, pipeline,
store), `workbench-adapters` (template agent, static builder, local deployer),
`workbench-server` (axum HTTP + UI, MCP stdio, binary). The pipeline is
`Factory` → `Agent` → `Builder` → `Deployer`, with `JobStore` in memory and
deployed trees under `$DATA/apps/<job-id>/`.

Constraints that shape this design:

- One process serves HTTP, MCP, and the background pipeline; there is no worker
  pool, broker, or shared cache.
- Adapters are the only extension point; surfaces must keep calling `Factory`.
- `TemplateAgent` is deterministic and overwrites a fixed set of files, so a
  repeat attempt produces identical bytes and must still create a commit.
- No credentials in tests: the default repository adapter must be local and
  offline.
- The project is a walking skeleton: correctness and a small dependency surface
  beat throughput.

See [proposal.md](proposal.md) for motivation and the six spec deltas for
required behavior.

## Goals / Non-Goals

**Goals:**

- A durable project aggregate that owns a slug, a git repository, and a stable
  app URL, with attempts as its append-only history.
- One repository boundary that has a credential-free local implementation and a
  Forgejo implementation behind the same trait.
- Deployments that are immutable per attempt and switched by an atomic pointer,
  so a failed or in-flight attempt can never replace live content.
- Project-scoped FIFO execution that still runs different projects in parallel.
- Stable, documented SQLite schema created on startup, with restart recovery.

**Non-Goals:**

- Multi-process workers, a durable queue, or resuming interrupted attempts.
- Migrating old jobs, old `$DATA/jobs/`, or old `$DATA/apps/<uuid>/` trees.
- Authentication, per-project authorization, repository webhooks, or branch
  strategies beyond a single `main`.
- Garbage collection of old attempt worktrees, builds, or deployment versions.
- Real LLM generation; the template agent stays.

## Decisions

### 1. Rename `Job` to `Attempt` and reshape the ports

`Attempt` replaces `Job`, with `project_id` as a required field and
`AttemptId = Uuid`. `BuildRequest` becomes `GenerationRequest { prompt, name }`;
`JobStore` becomes one `Store` trait covering projects and attempts:

```rust
#[async_trait]
pub trait Store: Send + Sync {
    async fn insert_project(&self, project: Project) -> Result<()>;
    async fn get_project(&self, id: ProjectId) -> Result<Option<Project>>;
    async fn get_project_by_slug(&self, slug: &str) -> Result<Option<Project>>;
    async fn list_projects(&self) -> Result<Vec<Project>>;
    async fn touch_project(&self, id: ProjectId) -> Result<()>;

    async fn insert_attempt(&self, attempt: Attempt) -> Result<()>;
    async fn get_attempt(&self, id: AttemptId) -> Result<Option<Attempt>>;
    async fn list_attempts(&self, project: ProjectId) -> Result<Vec<Attempt>>;
    async fn update_attempt(&self, attempt: Attempt) -> Result<()>;
    async fn fail_non_terminal_attempts(&self, reason: &str) -> Result<usize>;

    async fn counts(&self) -> Result<Counts>; // { projects, attempts }
}
```

Two new ports join the existing three:

```rust
#[async_trait]
pub trait Repository: Send + Sync {
    fn name(&self) -> &'static str;
    async fn provision(&self, slug: &str) -> Result<String>; // clone URL
    async fn checkout(&self, project: &Project, dir: &Path) -> Result<()>;
    async fn commit_and_push(&self, project: &Project, attempt: AttemptId, dir: &Path, summary: &str) -> Result<()>;
    async fn remove(&self, slug: &str) -> Result<()>; // rollback after a failed insert
}

#[async_trait]
pub trait Deployer: Send + Sync {
    fn name(&self) -> &'static str;
    async fn stage(&self, artifact: &Artifact, project: &Project, attempt: AttemptId) -> Result<Deployment>;
    async fn activate(&self, project: &Project, attempt: AttemptId, deployment: &Deployment) -> Result<()>;
}
```

`Deployer` is split into stage/activate to make publication two-phase (decision
7). `Error` gains `ProjectNotFound(Uuid)`, `AttemptNotFound(Uuid)`,
`Repository(String)`, and `Config(String)`; `Error::NotFound` disappears.

Alternative: keep `Job` with an optional `project_id`. Rejected — the spec makes
the project mandatory, and an `Option` invites code paths that build projectless
attempts. No compatibility aliases.

### 2. SQLite via `rusqlite` (bundled), one connection, JSON columns

Use `rusqlite` with the `bundled` feature so no system `libsqlite3` is needed in
the Debian runtime image. The database lives at
`$WORKBENCH_DATA_DIR/workbench.db`; SQLite creates `-wal` and `-shm` beside it
on the same volume.

`SqliteStore` owns `Arc<std::sync::Mutex<Connection>>`. Every trait method runs
inside `tokio::task::spawn_blocking`, takes the mutex, and returns plain domain
values. One connection is enough: the workload is a handful of writes per
attempt, and WAL mode plus a 5 s `busy_timeout` covers concurrent readers.

Connection setup on open:

```sql
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;
PRAGMA synchronous = NORMAL;
```

Schema (`user_version = 1`, created on startup, never migrated):

```sql
CREATE TABLE IF NOT EXISTS projects (
  seq            INTEGER PRIMARY KEY AUTOINCREMENT,
  id             TEXT NOT NULL UNIQUE,
  slug           TEXT NOT NULL UNIQUE,
  name           TEXT NOT NULL,
  repository_url TEXT NOT NULL,
  url            TEXT NOT NULL,
  created_at     TEXT NOT NULL,
  updated_at     TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS attempts (
  seq         INTEGER PRIMARY KEY AUTOINCREMENT,
  id          TEXT NOT NULL UNIQUE,
  project_id  TEXT NOT NULL REFERENCES projects(id),
  name        TEXT NOT NULL,
  prompt      TEXT NOT NULL,
  stage       TEXT NOT NULL,
  logs        TEXT NOT NULL,          -- JSON array of { at, message }
  error       TEXT,
  deployment  TEXT,                   -- JSON { url, target, adapter } or NULL
  created_at  TEXT NOT NULL,
  updated_at  TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS attempts_by_project ON attempts(project_id, seq DESC);
```

- `seq AUTOINCREMENT` is the ordering key; `created_at` ties are common when two
  attempts are inserted in the same millisecond, so list queries use
  `ORDER BY seq DESC` rather than timestamps.
- Timestamps are RFC 3339 UTC strings (`chrono`), matching the JSON wire format.
- `logs` and `deployment` are JSON text. They are always read and written as a
  whole attempt; no query filters on their contents, so normalizing them buys
  nothing and costs joins.
- `stage` is the snake_case `Stage` wire value (`queued`, `deployed`, ...).

Startup runs `CREATE TABLE IF NOT EXISTS` and `PRAGMA user_version = 1`. There
is no migration path: an unrecognized `user_version` is a startup error telling
the operator to use a fresh data directory (per the no-backwards-compatibility
rule).

Alternatives: `sqlx` (async, compile-time checked queries) adds a macro/tooling
and runtime dependency footprint that a walking skeleton does not need;
`sled`/JSON files lose SQL ordering and atomic multi-row updates. `rusqlite`
with `spawn_blocking` is the smallest correct choice.

### 3. Git through the `git` CLI, not a library

All repository operations shell out to `git` via `tokio::process::Command`
(`checkout`, `commit`, `push`, `init --bare`, `clone`). Reasons:

- The local adapter and Forgejo both speak ordinary git URLs; no TLS or
  credential plumbing is reimplemented.
- `libgit2`/`git2` needs a native library and its own TLS stack, and `gix` push
  support is still limited. The CLI is already the reference implementation.
- Docker can install one package; the test environment has git.

Both adapters share a `GitRunner` helper in `workbench-adapters` that builds the
command environment:

```text
GIT_TERMINAL_PROMPT=0
GIT_ASKPASS=<data_dir>/git-askpass.sh
GIT_CONFIG_NOSYSTEM=1
WORKBENCH_GIT_USERNAME=<owner>          (Forgejo only)
WORKBENCH_GIT_TOKEN=<token>             (Forgejo only, never argv)
```

The askpass script is written once at startup, mode `0700`, and contains no
secret — it prints `WORKBENCH_GIT_USERNAME` for a username prompt and
`WORKBENCH_GIT_TOKEN` otherwise. This keeps the token out of `.git/config`
(the remote URL is `https://host/owner/repo.git`), out of argv/`ps`, and out of
trace output. Git stderr is passed through `redact(token, ...)` before it is
stored on the attempt or logged. `GIT_TRACE*` variables are removed from the
child environment.

The token never reaches `Project` or `Deployment`; it exists only in the process
environment and the adapter struct.

### 4. Per-attempt worktrees under `$DATA/worktrees/<attempt-id>/`

Each attempt gets a fresh clone, never a reused working directory:

```
$DATA/
  workbench.db
  git-askpass.sh
  repos/<slug>.git/                     local bare repositories (default adapter)
  worktrees/<attempt-id>/               git clone + agent output
  builds/<attempt-id>/                  StaticBuilder artifact
  deployments/<project-id>/<attempt-id>/  staged, immutable app tree
  deployments/<project-id>/current      pointer file containing an attempt id
```

Flow: `Repository::checkout` clones the project URL into the attempt worktree,
then the agent generates into it. For an empty repository the clone succeeds
with no commits and an unborn `HEAD`; checkout then runs
`git checkout -b main`. For repeat attempts the clone checks out `main`
already. `commit_and_push` runs:

```sh
git add --all
git -c user.name=workbench -c user.email=workbench@localhost \
    commit --allow-empty -m "attempt <attempt-id>: <prompt first line>"
git push origin HEAD:refs/heads/main
```

`--allow-empty` guarantees the required commit even when `TemplateAgent`
rewrites identical bytes. Exactly one commit is created per attempt.

Build and deploy output are siblings of the worktree, never children, so
`git add --all` inside the worktree cannot pick them up. The database and
askpass script live at the data root for the same reason. A `.gitignore` is not
relied on for this guarantee.

Alternatives: a persistent per-project working tree with `git worktree add` per
attempt — cheaper, but it leaves stale worktree metadata after restarts and
requires pruning; a fresh clone is a few milliseconds for these repositories and
is self-cleaning. Reusing `<slug>/` as the checkout path is rejected because the
repository name is remote-owned and the local path must be tied to the attempt.

### 5. Provision the repository, then record the project

`Factory::create_project` runs under a process-wide creation mutex:

1. Derive a candidate slug (`slugify(name)` or `project`), then probe the store
   and append `-2`, `-3`, … (truncating the base so the total stays ≤ 48).
2. Call `Repository::provision(slug)`; it returns the clone URL.
3. Build `Project` with `url = /apps/projects/<slug>/` and insert it. The
   `slug` and `id` unique indexes are the final arbiter.
4. If the insert fails, call `Repository::remove(slug)` best-effort and return
   the error. No project row exists, so no project is listed.

Provisioning before insertion is deliberate: a project row without a usable
repository would be a broken record, and the spec forbids recording a project
when provisioning fails. The reverse order would require a `pending` project
state and a second write.

Rollback can itself fail (Forgejo down, delete forbidden), leaving an orphan
repository with no project row. That orphan is inert; a retry with the same slug
reuses the name and surfaces the backend's conflict as a creation error. This is
an accepted, documented risk rather than a silent reuse.

Alternatives: insert first and provision asynchronously — violates "creation
fails and no project is recorded"; compensating delete in the same call is the
simplest consistency story.

### 6. Per-project FIFO queue with parallel projects

`Factory` owns a `TaskQueue`:

```rust
struct TaskQueue {
    workers: Mutex<HashMap<ProjectId, mpsc::UnboundedSender<AttemptId>>>,
}
```

`submit_attempt` validates the prompt and project, inserts the attempt as
`queued`, then sends its id to the project's unbounded channel. A worker task is
spawned on first submission for that project; it loops receiving attempt ids and
runs the pipeline sequentially. When the channel closes the worker exits and
removes its map entry under the mutex, guarded by a generation check so a
concurrent re-submission cannot lose its sender.

Why an explicit channel rather than a `tokio::sync::Mutex` per project: a mutex
serializes execution but does not guarantee that tasks call `lock()` in
submission order, and the spec requires submission order. An mpsc channel is
FIFO by construction. Unbounded channels keep `submit_attempt` synchronous and
non-blocking; the queue length is bounded by client behavior, which is
acceptable without auth.

Different projects have different workers, so their attempts run concurrently.
No global lock is taken around the pipeline; only `create_project` has a
slug-allocation mutex.

### 7. Two-phase deployment with an atomic current pointer

`LocalDeployer` writes an immutable version tree per attempt and switches a
pointer; it never mutates a version after it is published:

1. `stage(artifact, project, attempt)` copies the artifact into
   `deployments/<project-id>/<attempt-id>.tmp`, then renames it to
   `deployments/<project-id>/<attempt-id>/`. It returns
   `Deployment { url: /apps/projects/<slug>/, target: <version dir>, adapter: "local" }`.
   Nothing is served from this directory yet.
2. `Factory` records the attempt as `deployed` with that deployment (one DB
   update), which is the point the spec calls "reports deployed".
3. `Factory` calls `deployer.activate(project, attempt, deployment)`, which
   writes `deployments/<project-id>/current.tmp` and renames it to `current`.
   The file holds the attempt id. Rename within one directory is atomic.
4. Serving resolves `current` on each request and serves
   `deployments/<project-id>/<file>`, so the switch is invisible to in-flight
   requests and the URL never changes.

Failed attempts never reach step 1 with a successful result and never touch
`current`, so previously published content survives. If `activate` fails after
the DB update (a local rename, effectively disk failure), the attempt stays
`deployed` — terminal stages may not transition — the failure is logged, and
startup reconciliation repairs the pointer.

Startup reconciliation: for every project, select the newest attempt with stage
`deployed` and a non-null deployment, and make `current` point at it (or delete
`current` when there is none). This heals a crash between step 2 and step 3 and
rolls back a pointer that references a non-deployed attempt.

Ordering DB-before-pointer is what enforces "content SHALL NOT be served before
the attempt reports `deployed`". The opposite order would expose new content
during the `deploying` window.

Alternatives: swap symlinks (`current -> <attempt-id>`) — equivalent, but
symlink resolution interacts with the path-containment check; a text pointer
file is easier to audit and test. Mutating a single `current/` directory in
place — violates "failed attempts must not replace published content" and makes
serving racy.

### 8. Stable URL and slug serving

`Project.url` is computed once at creation (`/apps/projects/<slug>/`) and
stored, so project and attempt responses report the same string without
recomputing it. `LocalDeployer` receives the project and copies that URL into
each `Deployment`.

App routes:

- `GET /apps/projects/:slug` → `308` to `/apps/projects/:slug/`.
- `GET /apps/projects/:slug/` and `/apps/projects/:slug/{*path}` → resolve slug
  through the store, read `current`, canonicalize the version directory and the
  requested file, reject absolute paths, `..`, and any canonical path outside
  the version directory, then serve with the existing content-type map.
- Unknown slug, missing pointer, missing file, or invalid UTF-8 path → `404`.
- Old `/apps/<uuid>/` routes are deleted; axum's fallback returns `404`.

Serving does not require the attempt's DB row; the pointer is the source of
truth for content. The DB is authoritative for whether an attempt reports
`deployed`, and reconciliation keeps the two aligned.

### 9. Startup and recovery

`build_factory` becomes the composition root and returns a struct with the
`Factory` plus the apps/deployments root for the web layer:

1. Create `$DATA` and open `workbench.db`; create the schema.
2. `fail_non_terminal_attempts("attempt interrupted by restart")`: each
   non-terminal attempt gets `stage = failed`, that error, and an appended log
   line; `updated_at` is bumped. `deployed`/`failed` rows are untouched.
3. Reconcile deployment pointers as described in decision 7.
4. Build adapters from config (repository adapter, agent, builder, deployer).
5. Return the factory; HTTP and MCP share it.

Startup fails fast on an invalid configuration (Forgejo host set without owner
or token, unreadable data dir, missing `git` binary, unsupported DB
`user_version`) with a message naming the variable or path.

Health counts come from `Store::counts()` and reflect the recovered state.

### 10. Configuration and local default

| Variable                        | Default          | Meaning                                                                    |
| ------------------------------- | ---------------- | -------------------------------------------------------------------------- |
| `WORKBENCH_ADDR`                | `127.0.0.1:8787` | HTTP bind address (`serve`).                                               |
| `WORKBENCH_DATA_DIR`            | `.workbench`     | Database, repositories, worktrees, builds, deployments.                    |
| `WORKBENCH_FORGEJO_HOST`        | unset            | Base URL, e.g. `https://code.58lab.org`. Unset selects the local adapter.  |
| `WORKBENCH_FORGEJO_OWNER`       | —                | Organization that owns generated repositories. Required with host; the org must already exist. |
| `WORKBENCH_FORGEJO_REPO_PREFIX` | `workbench-`     | Repository name prefix; final name is `<prefix><slug>`.                    |
| `WORKBENCH_FORGEJO_TOKEN`       | —                | API and push token. Required with host; never serialized or logged.        |
| `RUST_LOG`                      | `info`           | Log filter; logs stay on stderr.                                           |

When `WORKBENCH_FORGEJO_HOST` is unset, `build_factory` constructs
`LocalRepository` with root `$DATA/repos`. It creates bare repositories with
`git init --bare --initial-branch=main`, pushes with `git push` over filesystem
paths, needs no network or credentials, and reports
`repository_url = file://<absolute path>`. Test suites therefore run offline by
default. If host is set but owner or token is missing, startup fails rather than
silently falling back to local.

Forgejo provisioning always calls `POST {host}/api/v1/orgs/{owner}/repos`
where `owner` is the configured organization; there is no user-namespace
fallback. It verifies the response `full_name` equals `{owner}/{repo}` and
deletes the repository if it does not. `auto_init=false`, `private=true`.
Rollback uses `DELETE {host}/api/v1/repos/{owner}/{repo}`. A missing org or a
token without `write:organization` fails project creation with `Error::Repository`
naming the org and the required scope. Generated repositories are therefore
segregated from personal repositories. HTTP uses `reqwest` with `rustls-tls`
and `json` (no OpenSSL in the runtime image).

### 11. Domain and API JSON

`Project`:

```json
{
  "id": "0f0f...",
  "slug": "coffee-shop",
  "name": "Coffee Shop",
  "repository_url": "file:///data/repos/coffee-shop.git",
  "url": "/apps/projects/coffee-shop/",
  "created_at": "2026-12-02T10:00:00Z",
  "updated_at": "2026-12-02T10:00:00Z"
}
```

`Attempt`:

```json
{
  "id": "9a9a...",
  "project_id": "0f0f...",
  "name": "coffee-shop",
  "prompt": "add a contact page",
  "stage": "queued",
  "logs": [{ "at": "2026-12-02T10:01:00Z", "message": "attempt queued" }],
  "error": null,
  "deployment": {
    "url": "/apps/projects/coffee-shop/",
    "target": "/data/deployments/<project-id>/<attempt-id>",
    "adapter": "local"
  },
  "created_at": "2026-12-02T10:01:00Z",
  "updated_at": "2026-12-02T10:01:00Z"
}
```

`deployment` is `null` until `deployed` and always `null` after failure.
`name` is the project slug (the template agent uses it for `app.json`), kept
because the persistence spec requires attempts to retain it.

Routes:

| Method | Path                                                    | Success                               | Errors                                                 |
| ------ | ------------------------------------------------------- | ------------------------------------- | ------------------------------------------------------ |
| GET    | `/`                                                     | `200` UI                              | —                                                      |
| GET    | `/api/health`                                           | `200 {status:"ok",projects,attempts}` | —                                                      |
| POST   | `/api/projects`                                         | `201` Project                         | `400` invalid JSON/non-string name                     |
| GET    | `/api/projects`                                         | `200` Project[] newest first          | —                                                      |
| GET    | `/api/projects/:id`                                     | `200` Project                         | `400` non-UUID, `404` unknown                          |
| POST   | `/api/projects/:id/attempts`                            | `201` Attempt (`queued`)              | `400` empty prompt/invalid UUID, `404` unknown project |
| GET    | `/api/projects/:id/attempts`                            | `200` Attempt[] newest first          | `400` non-UUID, `404` unknown project                  |
| GET    | `/api/attempts/:id`                                     | `200` Attempt                         | `400` non-UUID, `404` unknown                          |
| GET    | `/apps/projects/:slug`                                  | `308`                                 | —                                                      |
| GET    | `/apps/projects/:slug/`, `/apps/projects/:slug/{*path}` | `200` file                            | `404` unknown/missing/traversal                        |
| any    | `/api/requests*`, `/apps/<uuid>*`                       | —                                     | `404`                                                  |

All error bodies are `{"error": "..."}`. `name` is optional and must be a
string when present; arrays, numbers, and `null` are rejected. Empty or
whitespace prompts are rejected before an attempt row is written.

### 12. MCP tool surface

Exactly six tools, matching the spec inventory:

| Tool             | Input schema                                             | Result                 |
| ---------------- | -------------------------------------------------------- | ---------------------- |
| `create_project` | `{ name?: string }`                                      | Project JSON           |
| `list_projects`  | `{}`                                                     | Project[] newest first |
| `get_project`    | `{ id: string }` (required)                              | Project JSON           |
| `submit_attempt` | `{ project_id: string, prompt: string }` (both required) | queued Attempt JSON    |
| `list_attempts`  | `{ id: string }` (required)                              | Attempt[] newest first |
| `get_attempt`    | `{ id: string }` (required)                              | Attempt JSON           |

`additionalProperties: false` on every schema. Argument problems (wrong type,
missing id, unknown project/attempt, empty prompt) return a normal result with
`isError: true` and a text message; they do not create records. An unrecognized
tool name remains a JSON-RPC error `-32602`. `initialize`, `ping`, `tools/list`,
`tools/call`, notifications, and stderr logging are unchanged.

### 13. UI

`static/index.html` becomes project-first and stays dependency-free: a create
project form, a project list with slug/repository/URL, a project detail view
that submits a prompt to `/api/projects/:id/attempts`, polls the attempt list,
shows stage/logs/error/deployment, and links to `/apps/projects/<slug>/`. No
build step, no framework.

### 14. Tests

- `workbench-core`: slug allocation (empty, duplicates, 48-char truncation),
  attempt stage transitions, store behavior against a temp SQLite file,
  restart recovery (non-terminal → failed, terminal untouched), FIFO ordering
  and cross-project parallelism (two projects, controlled adapters).
- `workbench-adapters`: `LocalRepository` provision/checkout/commit/push,
  two commits on repeat, empty-repo first push, no build/deploy files in the
  commit, token redaction, `LocalDeployer` stage/activate and pointer atomicity.
- `workbench-server`: route status matrix (including removed routes), project
  responses, attempt poll, serving the deployed page and rejecting traversal and
  unknown slugs, health counts, MCP tool list and error cases, restart over the
  same data directory.
- No test sets Forgejo variables; a Forgejo HTTP test uses a mocked server only
  if one is already in the dependency tree; otherwise it is covered by the local
  adapter and unit-level request-shape tests.

## Risks / Trade-offs

- **Organization must exist and the token needs `write:organization`** → startup validates the configuration shape only; the first project creation surfaces a clear `Repository` error naming the org and scope. The `workbench` org is provisioned during rollout. Accepted because org membership is an operator decision.
- **Orphan repository after a failed project insert** → compensating delete on
  every failure path, logged when the delete fails; document that a retry may
  report the backend conflict. Accepted because the alternative (a `pending`
  project) adds a state the specs do not define.
- **DB-before-pointer crash window** → startup reconciliation points `current`
  at the newest `deployed` attempt; no content is ever published before the DB
  says `deployed`.
- **Token leakage through git output or process inspection** → token only in
  the child environment, askpass instead of argv or URL userinfo, all captured
  output passed through redaction, `GIT_TRACE*` stripped.
- **Unbounded in-memory queue** → no auth means any client can enqueue attempts;
  the walking skeleton accepts this and documents it. A durable/bounded queue is
  a later capability, not this change.
- **`git` binary must exist** → startup checks `git --version` and fails with a
  clear message; Docker installs git in both stages.
- **SQLite single connection serializes writes** → attempts are project-scoped
  and short; if throughput matters later, swap the store implementation without
  touching the pipeline.
- **Full clone per attempt** → slightly more I/O than `git worktree`, but no
  stale-worktree cleanup and no lock contention after restarts. Revisit if
  repositories grow.
- **No attempt cleanup** → worktrees, builds, and deployment versions accumulate
  under `$DATA`; disk pressure is an operational concern deferred to a later
  change.

## Migration Plan

1. Set `WORKBENCH_DATA_DIR` to a fresh directory (or empty the volume). No
   migration and no dual read of `jobs/` or `apps/<uuid>/`.
2. Deploy the new image; startup creates `workbench.db` and `repos/`.
3. Verify `GET /api/health` reports zero counts, create a project, submit an
   attempt, and open `/apps/projects/<slug>/`.
4. Rollback is a redeploy of the previous image with a fresh data directory;
   old job data is not restored by design.

## Open Questions

None. The remaining choices (GC policy, Forgejo org vs user nuances, real
agent) can change without touching the specs, the approach, or the task order.
