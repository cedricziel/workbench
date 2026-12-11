# Architecture

Workbench is a software factory: a request goes in, a running deployment comes
out. A request is always an **attempt** on a durable **project**; the project
owns one git repository and one stable URL, and every attempt is a commit on its
own `attempt/<id>` branch in that repository. Every adapter boundary is a trait, so local stubs can be
replaced with real infrastructure without changing the surfaces or the
pipeline.

## Goals

- One standard path for every build: **generate → build → deploy**.
- One conversational console, an HTTP API, and an MCP server, sharing the
  project/attempt JSON contract and the same pipeline.
- Durable projects and attempts that survive restarts, with history kept as
  repository commits.
- Deployment behind adapters, so Docker, Kubernetes, or a PaaS can be added
  without touching callers.
- A walking skeleton that runs with no credentials and no external services.

## Non-goals (for now)

- Customer billing and customer-configurable model budgets.
- Multi-process workers, resuming interrupted attempts.
- Migrating the earlier job-based data layout.
- Customer-selected providers, models, or credentials.
- Container image builds and remote deploys **for generated apps** (the traits
  exist; adapters are next). Workbench itself is already containerized and
  continuously deployed to hive.

## Pipeline

```
client (web / HTTP / MCP / chat)
      │  create project (once)               │ submit attempt (prompt)
      ▼                                      ▼
  Factory ──► Store (Postgres: projects, attempts, logs, deployments)
      │
      │  per-project FIFO queue
      ▼
  attempt: queued ─► specifying ─► generating ─► building ─► deploying ─► deployed
                       │               │             │            │
                       │               │             │            └─ Deployer::stage (immutable version)
                       │               │             └─ Builder (artifact tree)
                       │               └─ Agent edits the checkout, then commits attempt/<id>
                       └─ write and commit SPEC.md before the agent starts
      on any error: failed (no deployment, published app untouched)
```

An attempt moves `queued → specifying → generating → building → deploying → deployed`,
or pauses at an enabled workflow gate in `awaiting_spec`, `awaiting_preview`,
`awaiting_operator_review`, or `awaiting_promote`. A stopped gate or an error
ends in `failed`. `deployed` and `failed` are terminal. Each transition appends
a log line and updates `updated_at`, so any surface sees the same progress.
`Factory` records the attempt as `deployed` before the deployment pointer is
switched; content is never served before that point.

Queue membership is the attempt row itself: a worker claims the oldest `queued`
attempt whose project has nothing running, with `FOR UPDATE SKIP LOCKED`, and the
claim moves it to `specifying` in the same statement. A partial unique index
enforces one running attempt per project, so the invariant holds with any number
of workers or processes. Attempts on one project run one at a time in submission
order; attempts on different projects share a pool bounded by
`WORKBENCH_CONCURRENCY`. Queued attempts survive a restart and run when
dispatch starts. Gate waits also survive and keep their project reserved;
answers queue the attempt to continue from its saved checkpoint. An attempt
interrupted during active work is marked `failed`. See _Startup and recovery_.

`specifying` reads the immutable `discovery_revision` pinned when the attempt
was created. It renders that snapshot into the Product intent section, asks the
`SpecWriter` port for the rest of `SPEC.md`, then commits the file through the
`Repository` port before `Agent::generate` runs.

The pipeline lives in `workbench-core::Factory`; surfaces never call adapters
directly. That is what makes the standard path enforceable: adding a new
surface cannot skip stages.

### Workflow gates

Each organization starts with `spec`, `preview`, `operator-review`, and
`promote` disabled and unlocked. Owners and admins can update organization
policy with `GET/PATCH /api/orgs/:org_id/workflow-policy`. Each policy entry has
`enabled` and `locked` booleans. Any member can set an unlocked project override
with `GET/PATCH /api/projects/:id/workflow-gates`; send a boolean to set an
override or `null` to inherit the organization value. A locked organization
setting wins over the project override. Reads include the organization value,
lock, project override, and effective `enabled` value.

The gates run in the order `spec`, `preview`, `operator-review`, `promote`.
`spec` pauses after `SPEC.md` is committed and before generation. The other
gates pause after the candidate is staged and before activation. Each pause
creates a blocking `direction` decision with `proceed` and `stop` options in
the existing decision inbox. Any organization member can answer member-audience
gates. Only an admin or owner can answer `operator-review`, whose audience is
`operator`. Answers use `POST /api/orgs/:org_id/decisions/:decision_id/answer`
with `{"answer":"proceed"}` or `{"answer":"stop"}`. `proceed` queues the
attempt from its saved checkpoint. `stop` fails it with a gate-stop reason.

The `preview` gate identifies the staged attempt and deployment adapter, but
does not provide a preview URL. The current deployer has no separate preview
runtime; a preview URL is planned with `oci-build-and-deploy`.

Gate waits and their checkpoints persist across restarts. An answer resumes
without repeating completed generation, build, or staging work. Attempts
interrupted during active stages still fail during startup recovery.

## Domain model

| Type                | Meaning                                                                                                  |
| ------------------- | -------------------------------------------------------------------------------------------------------- |
| `Project`           | Stable UUID, organization-scoped slug, repository URL and origin, deployment URL, timestamps, and soft-delete marker. The stored repository URL is the internal clone URL; clients are shown a derived reference (see below). |
| `Org`               | Globally unique slug and name that own projects and memberships. |
| `Membership`        | A subject's organization role: `member`, `admin`, or `owner`. |
| `Attempt`           | Belongs to exactly one project; prompt, stage, logs, error, deployment, optional work item.              |
| `BoardStage`        | Ordered project column: name, position, auto-start, success target, retry budget.                        |
| `WorkItem`          | Durable board card: title, description, priority, labels, assignee, stage, retry count, and optional decision fields. |
| `Board`             | Ordered stages with their ordered items and each item's latest linked attempt.                           |
| `CodeWorkspace`     | Thread-scoped checkout of a project repository: base commit, branch, pull-request URL, open/closed.      |
| `GenerationRequest` | `prompt` plus the project `name` passed to the agent.                                                    |
| `Manifest`          | Standard app contract written by the agent (`app.json`).                                                 |
| `GeneratedProject`  | Agent output: directory + manifest.                                                                      |
| `Artifact`          | Build output: immutable directory + manifest.                                                            |
| `Deployment`        | URL, adapter-specific target, adapter name.                                                              |

A project's `url` is assigned at creation as
`/apps/<org-slug>/<project-slug>/` and never changes. Project slugs are unique
within an organization. Slugs are lowercase ASCII, hyphen-separated, at most
48 characters; duplicates get the smallest free numeric suffix (`-2`, `-3`, …).

### Work board

Every project owns ordered `BoardStage`s and `WorkItem`s. A new project seeds
`Backlog`, `In progress`, and `Done`; `In progress` auto-starts work, routes
success to `Done`, and retries failures up to its budget. A stage can be
renamed, reordered, switched to auto-start, given a success target, and given a
retry budget. Success targets must form an acyclic graph inside the project;
an edit that would close a cycle is refused.

Moving a card into an auto-start stage queues an attempt from the card's
description (or its title when the description is empty). The attempt records
`work_item_id` and the stage it started from. One card has at most one active
attempt. On success the card moves to the success target when it is still in the
starting stage, and the target may start another run; on failure the card retries
in place while the budget lasts, then stays marked failed. A manual move during
a run wins over both routing and retry. Manual starts and moves reset the budget.

Decision cards use the same `WorkItem` identity and board stage. They add a
kind, question, options, applied default, blocking level, audience, answer
state, current answer, answering member and time, dedupe key, and optional
link to an earlier answered decision. Evidence is stored separately with the
source attempt. Answer events are append-only. The inbox groups open decisions
by blocking level and kind.

Answers that request a spec change or code fix create ordinary work items in
the first non-auto-start stage. The item description records the source
decision and answer event. Answers without an action create clarification work
items, except for `direction` decisions, which record no propagation output
and remain owned by workflow gates. Answering never starts an attempt.

`AgentResult` contains required `decisions[]` and `spec_mismatches[]` arrays.
The strict parser rejects unknown and answer fields. The factory validates all
entries and work-item references before it files any of them. Invalid entries
stay in the attempt result and logs identify the array and index; they do not
fail a successful build. Open decisions dedupe within a project by kind and
subject: scenario id, discovery-record id, or normalized question. The stored
subject identity is a SHA-256 hex digest, prefixed by its subject type and kind.
A repeated filing appends evidence to the open decision. An answered decision
stays closed; a later filing links a new decision to the previous one.

Each member's inbox tracks the `updated_at` version seen for each decision.
Missing or unequal timestamps mark a decision as changed. The HTTP inbox read
marks the returned versions seen. MCP inbox reads do not. If a member previously
saw an open decision and it is answered later, the inbox reports it in
`answered_since_last_look`.

### Code workspaces

A conversation thread can open one **code workspace**: a checkout of its
project's repository under `$DATA/worktrees/ws-<workspace-id>/`, recorded in
the `workspaces` table. Opening is idempotent while the workspace is open; a
missing checkout is recreated from the repository on the next operation. The
thread must be scoped to a live project.

Workspace operations are registry operations, so they exist over HTTP and MCP:

- list files, read a UTF-8 text file, write a text file, delete a file or empty
  directory, and show the diff against the base commit;
- every path is relative to the checkout; absolute paths, `..`, `.git`, and
  symlinks that escape the checkout are rejected;
- reads cap at 256 KiB, writes at 1 MiB, diffs at 64 KiB, and listings at 1,000
  entries with a depth bound of eight;
- `fmt`, `clippy`, and `test` run with a fixed argv and a scrubbed environment;
  output is capped at 32 KiB and a check is killed after ten minutes;
- publishing commits the checkout, pushes a `workbench/ws-*` branch, and opens
  or reuses a Forgejo pull request against `main`; `main` is never pushed and
  nothing is deployed.

Workspaces are not attempts: they never enter the queue, never write attempt
rows, and never change a deployment. They are the interactive path for changing
real code; CI gates the published branch and the existing deploy pipeline
handles `main`. `CARGO_TARGET_DIR` and other check output live under
`$DATA/checks/`, outside the checkout, so build output cannot be committed.

### Product discovery

Each project has a working set of pinned personas, user stories, and jobs to be
done. Chat reads it with `get_discovery`, searches the org's persona library
with `search_personas`, and writes an ordered batch through `write_discovery`.
The batch is atomic. A successful write updates the working set immediately.

HTTP clients can apply the same ordered batch with the `write_discovery_batch`
operation at `POST /api/projects/:id/discovery/operations`.

The chat approval gate covers the `write_discovery` call. Allowing the call
applies the batch but does not approve the resulting product intent. A person
approves the working set in the console through
`POST /api/projects/:id/discovery/revisions`. Approval is an HTTP action and is
not an MCP tool, so an assistant cannot approve its own changes. Discovery shows
the current roster, stories, jobs, and approval state.

A decision answer may also carry typed persona, story, or job operations. Those
operations use the same atomic discovery batch validation and record the
authenticated answer subject as the actor. Applying them updates the working
set only; it does not approve a discovery revision. A member must still use
`POST /api/projects/:id/discovery/revisions` to approve the resulting product
intent.

Discovery limits are configured at startup. `WORKBENCH_MAX_PERSONAS_PER_ORG`
defaults to `50`, `WORKBENCH_MAX_STORIES_PER_PROJECT` to `100`, and
`WORKBENCH_MAX_JOBS_PER_PROJECT` to `40`. Each value must be a positive
integer. Reaching a limit rejects the write with `409` and names the configured
limit.

Postgres stores discovery in `personas`, `persona_versions`, `project_roster`,
`user_stories`, `jobs`, and `discovery_revisions`. `attempts.discovery_revision`
records the revision counter used by each attempt. Revisions store the
discovery snapshot, its digest, and the pinned persona versions.

### App contract

Every generated project contains `app.json`:

```json
{
  "name": "coffee-shop",
  "kind": "static",
  "entry": "index.html",
  "description": "A landing page for a coffee shop"
}
```

Builders and deployers validate the contract (entry exists, path stays inside
the project) instead of guessing from file names. New runtimes add a `kind`
(e.g. `server`) with their own builder.

### Sandboxed coding agent and model gateway

`WORKBENCH_CODING_AGENT_MODE` selects `TemplateAgent` by default or
`OpencodeAgent` when set to `sandboxed`. The opencode adapter uses one disposable
Docker container for an attempt. It transfers the checkout through bounded
archives, runs a fixed entrypoint, and returns files for validation. The
factory still owns checkout, commit, push, build, and deploy.

Sandboxed mode requires a Docker API endpoint, the configured runtime, a
digest-pinned opencode image, a pre-created dedicated network, and configured
egress destinations. Production uses `runsc`. Only explicit `development` or
`test` sandbox mode permits `runc`, and startup logs that gVisor isolation is
disabled. The sandbox wall-clock limit is 600 seconds. Its attempt credential
lasts 660 seconds, including a 60-second startup margin. The gateway rejects
that credential as soon as the attempt leaves `Generating`.

The gateway sends requests to one configured OpenAI-compatible provider and
model. It has no provider or model default. It reserves token budgets before
forwarding requests and records usage by organization, project, and attempt.
Budget periods use UTC calendar months. Each attempt's usage stays attributed
to the UTC month in which its reservation was created, including responses
that arrive later. Unset budget ceilings mean unlimited usage. Enabling the
gateway requires all three ceilings. Upstream requests time out after 300
seconds by default.

At startup, the Docker adapter removes running containers on its configured
host with the label `workbench.sandbox=true` and its own `workbench.instance`
id. It also removes all exited sandbox containers regardless of instance id;
the bounded `sleep` entrypoint exits when a sandbox reaches its lifetime limit.
The adapter labels each new container with its instance id. Factory instances
can share a Docker host when each has a unique `WORKBENCH_INSTANCE_ID`. The
default id is random per process. Configure a stable id per factory instance to
reap its still-running containers immediately after restart. An explicitly
empty instance id fails startup. The adapter attaches containers to the
configured network, but it does not enforce destination filtering. Apply the
gateway and Forge allowlist in a host firewall or egress proxy. See the [runtime
configuration](../README.md#configuration) and [sandbox deployment guide](deployment.md#deploying-sandbox-workers).

## Ports and adapters

Traits in `workbench-core::ports`:

```rust
#[async_trait]
pub trait Store: Send + Sync {
    // project + attempt CRUD, fail_non_terminal_attempts, counts
}

#[async_trait]
pub trait Repository: Send + Sync {
    fn name(&self) -> &'static str;
    async fn provision(&self, slug: &str) -> Result<String>; // clone URL
    fn validate_attached(&self, url: &str) -> Result<String>; // existing repo URL
    async fn checkout(&self, project: &Project, dir: &Path) -> Result<()>;
    async fn head(&self, dir: &Path) -> Result<String>;
    async fn diff(&self, dir: &Path) -> Result<RepoDiff>;
    // pushes HEAD to attempt/<id>; never the default branch, never forced
    async fn commit_and_push(&self, project: &Project, attempt: AttemptId, dir: &Path, summary: &str) -> Result<()>;
    async fn remove(&self, slug: &str) -> Result<()>; // rollback after a failed insert
}

#[async_trait]
pub trait Agent {
    fn name(&self) -> &'static str;
    async fn generate(&self, request: &GenerationRequest, dir: &Path) -> Result<GeneratedProject>;
}

#[async_trait]
pub trait SpecWriter: Send + Sync {
    fn name(&self) -> &'static str;
    async fn write_spec(
        &self,
        revision: &DiscoveryRevision,
        request: &GenerationRequest,
    ) -> Result<String>;
}

#[async_trait]
pub trait Reconciler: Send + Sync {
    fn name(&self) -> &'static str;
    async fn reconcile(
        &self,
        specification: &[SpecSignal],
        implementation: &[ImplementationSignal],
    ) -> Result<Vec<ReconciliationConflict>>;
}

#[async_trait]
pub trait Builder {
    fn name(&self) -> &'static str;
    async fn build(&self, project: &GeneratedProject) -> Result<Artifact>;
}

#[async_trait]
pub trait Deployer: Send + Sync {
    fn name(&self) -> &'static str;
    async fn stage(&self, artifact: &Artifact, project: &Project, attempt: AttemptId) -> Result<Deployment>;
    async fn activate(&self, project: &Project, attempt: AttemptId, deployment: &Deployment) -> Result<()>;
}

#[async_trait]
pub trait ChatModel: Send + Sync {
    fn name(&self) -> &'static str;
    async fn chat(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolDefinition>,
        deltas: mpsc::Sender<ChatDelta>,
    ) -> Result<ChatTurn>;
}
```

`Deployer` is two-phase: `stage` writes an immutable version tree and `activate`
switches the project's `current` pointer, so a failed or in-flight attempt can
never replace live content.

Current adapters:

| Port              | Adapter                           | Behavior                                                                   |
| ----------------- | --------------------------------- | -------------------------------------------------------------------------- |
| `Store`           | `PostgresStore`                   | Postgres at `$WORKBENCH_DATABASE_URL`; pooled `sqlx` connections.          |
| `Repository`      | `LocalRepository`                 | Bare repos under `$DATA/repos/`; no credentials or network.                |
| `Repository`      | `ForgejoRepository`               | Forgejo HTTP API for creation/delete, git CLI for clone/commit/push.       |
| `Agent`           | `TemplateAgent`                   | Writes a static page from the prompt. Deterministic, no API key.           |
| `Agent`           | `OpencodeAgent`                   | Runs opencode in a disposable Docker sandbox when sandboxed mode is enabled. |
| `SpecWriter`      | `ModelSpecWriter`                  | Uses the configured chat model to write requirements after Product intent. |
| `SpecWriter`      | `TemplateSpecWriter`               | Writes the request as requirements when no model is configured.            |
| `Reconciler`      | `DeterministicReconciler`          | Compares `workbench:required-file <relative-path>` markers in `SPEC.md` with the generated file inventory; semantic signal pairs are unsupported. |
| `Builder`         | `StaticBuilder`                   | Copies to a clean artifact tree, validates `app.json` + entry.             |
| `Deployer`        | `LocalDeployer`                   | Stages `$DATA/deployments/<project-id>/<attempt-id>/`, switches `current`. |
| `ChatModel`       | `OpenAiChatModel`                 | OpenAI-compatible streaming chat completions with tool calls.              |
| `AuthProvider`    | `OidcProvider`                    | Discovery, PKCE, code exchange, ID token validation, RP logout.            |
| `WebhookProvider` | `ForgejoWebhook`, `GithubWebhook` | HMAC verification and payload normalization for ingress.                   |
| `Workspace`       | `GitWorkspace`                    | Clones the event repository, fetches the PR ref or commit, returns a diff. |
| `ForgeClient`     | `ForgejoClient`, `GithubClient`   | Posts a comment on the triggering issue or pull request.                   |

Repository operations shell out to the `git` CLI. A shared `GitRunner` sets
`GIT_TERMINAL_PROMPT=0`, `GIT_CONFIG_NOSYSTEM=1`, strips `GIT_TRACE*`, and uses
an askpass script at `$DATA/git-askpass.sh` for Forgejo credentials, so the
token never appears in the remote URL, argv, or `.git/config`.

`ForgejoRepository::provision` always targets the configured organization:
repositories are created at `https://<host>/<organization>/<prefix><slug>`
using the Forgejo organization API. There is no user-namespace fallback, so
generated projects stay segregated from personal repositories. The organization
must already exist; a missing organization or a token without
`write:organization` fails project creation with a repository error rather than
falling back.

The stored `Project.repository_url` is the clone URL built from
`WORKBENCH_FORGEJO_HOST`, an address only the workbench needs. Clients never
see it. `PublicView` (`workbench-core`) is the one derivation: where a project
is serialized toward a client (HTTP project responses, MCP project payloads,
`project.*` event frames) `repository_url` carries
`<WORKBENCH_FORGEJO_PUBLIC_HOST>/<owner>/<repo>.git` when that optional host is
set, and the host-free `<owner>/<repo>` otherwise. `file://` URLs in local mode
pass through. The attempt log line is `committed and pushed attempt/<id> to <owner>/<repo>`.
As a last line of defense, log lines and errors stored before this rule also
lose the internal host and port: MCP results and `project.*` event frames are
redacted at the source by `PublicView` (`scrub_value`, `event_payload`), and an
HTTP middleware redacts every response whose content type starts with
`application/json`, so a `+json` type passes through untouched. The domain
`Project` is never rewritten, so the store keeps the clone URL.
`POST /api/orgs/:org_id/projects` still accepts `repository_url`; the Forgejo adapter takes
either the internal or the public host and stores the internal form.

A project can attach an existing repository (`repository_origin: "attached"`).
An attempt on any project commits on top of the repository's default branch and
pushes `attempt/<id>`; the default branch is never written, whatever it is
called, so an attached repository only changes through a branch a person can
review and merge. `commit_and_push` builds its push target in one place and
refuses any ref outside `refs/heads/attempt/`. A managed repository is
provisioned with its default branch (`DEFAULT_BRANCH`, `main`): Forgejo creates
it with `auto_init` and `default_branch`, and the local adapter points `main` at
an empty-tree commit. Pull requests and workspace checkouts name that branch, so
it exists before the first attempt, and no attempt moves it. The generated app
is still served from the local build artifact, so the push does not change what
is deployed.

The repository workbench is built from is the one repository that must never be
attached: an attempt's generated files would land in workbench's own source.
When `WORKBENCH_FACTORY_REPOSITORY` is set, `ForgejoRepository::validate_attached`
refuses a URL that normalises to it (scheme, host, trailing `.git`, and trailing
slashes stripped; lowercased) with `refusing to attach <owner/repo>: that is the
repository workbench is built from`. CI sets it to the workflow's repository.
Unset, nothing is refused.

Wiring lives in `workbench_server::Server::build`, the composition root. It
creates the data directories, opens the store, runs startup recovery and
pointer reconciliation, selects the repository adapter from configuration, and
returns the factory plus the deployment root. Replacing an adapter is a one-line
change there; no surface or pipeline code moves.

### Startup and recovery

1. Create `$WORKBENCH_DATA_DIR` and connect to `$WORKBENCH_DATABASE_URL`. A
   current `workbench_schema` marker skips DDL; a stale marker or existing
   application tables without a current marker fails startup with the found
   (or `unversioned`) and expected versions. Only an empty schema is created
   under an advisory lock, with its state re-checked under the lock. Then
   subscribe to the queue's notification channel.
2. Mark every attempt in `specifying`, `generating`, `building`, or `deploying`
   `failed` with "attempt interrupted by restart" and append a log line. Keep
   `queued` and `awaiting_*` attempts, including their gate checkpoints.
   Terminal attempts are untouched.
3. Point each live project's `current` at its newest `deployed` attempt, or
   delete the pointer when there is none. Soft-deleted projects are left alone.
4. Prune expired auth sessions when authentication is enabled.
5. Build adapters; fail fast on invalid configuration, a missing `git` binary,
   or an unreachable database.

There is no migration path. Drop and recreate a stale or unversioned database;
Workbench does not apply DDL to an existing application schema. A `workbench.db`
left in the data directory is ignored.

### Planned adapters

- **Agent:** model-backed generation, emitting projects that satisfy the same
  contract. (The console's `ChatModel` orchestrates the factory; it does not
  generate app code.)
- **Builder:** container image builds; per-kind buildpacks.
- **Repository:** other forges behind the same trait.
- **Deployer:** Docker/Podman local runtime, Kubernetes, Fly/Render-style PaaS.

Deployers return a URL the client can open. For remote adapters that URL is
absolute; the local adapter returns a path served by the factory itself.

## Surfaces

All surfaces share one `Factory` instance and the same adapters.

### Authentication

`Config::auth` is `None` unless `WORKBENCH_AUTH=oidc`. When it is set,
`Server::build` constructs an `AuthService` with:

- an `OidcProvider` selected by the composition root;
- a `SessionAuthenticator` backed by the `sessions` table in Postgres.

Bearer credentials are SHA-256 hashed and looked up in the `api_tokens` table;
the request actor is then resolved with the same stored memberships as a
browser session. A person who creates an organization becomes its owner.
Members can read the organization and work on its projects. Admins can invite
and remove members, rename the organization, and manage its projects. Owners
can grant roles, transfer ownership, and delete the organization.

`workbench-server/src/auth.rs` owns the flow and one router-wide middleware:

```
GET /auth/login     state + nonce + PKCE -> provider redirect
GET /auth/callback  state check -> code exchange -> ID token check -> cookie
GET /auth/logout    delete session -> provider end-session, or /
GET /auth/me        identity JSON (401 when anonymous)
```

Everything else requires a credential except `/api/health` and the login
routes. Browser navigation redirects to `/auth/login?return_to=<path>`; API,
MCP, and `/otlp/` requests get `401` with `WWW-Authenticate: Bearer` and a JSON
error. Both credential types run through the same middleware. Handlers receive
an `Actor` with the subject and memberships. Deployed apps under
`/apps/<org-slug>/<project-slug>/` require org membership and return `404` to
non-members. With auth disabled, `Actor::local()` keeps local app serving open.

After enabling OIDC, sign in and create a token with `POST /api/tokens`. Store
the returned value as a CI secret. This one-time token bootstrap replaces
`WORKBENCH_AUTH_API_TOKENS`; the server no longer reads that environment
variable. The raw value is returned only when the token is created.

Sessions are opaque 64-character tokens; only their SHA-256 digests are stored.
The cookie is `HttpOnly`, `SameSite=Lax`, and `Secure` by default. Pending login
state is in memory for ten minutes and consumed once. Return paths are stored
with the state and must be local absolute paths, so the login route cannot be
used as an open redirect.

The OIDC adapter uses discovery from the configured issuer and caches provider
metadata for five minutes (a callback rediscovers so key rotation is picked up).
It validates the ID token through the `openidconnect` crate's verifier:
signature, issuer, audience, expiry, and nonce. Kanidm's default ES256 signing
is read from discovery, so no vendor-specific code is needed.

Bearer tokens are named static secrets: `name=token` maps to
`Identity { subject: "api:name", groups: ["api"] }`. They do not create sessions
and are never logged. This is how CI and remote MCP agents authenticate.

Authorization is deliberately absent: every authenticated principal can read
and write every project. That remains on the roadmap.

### HTTP API + UI

| Method | Path                                                               | Purpose                                              |
| ------ | ------------------------------------------------------------------ | ---------------------------------------------------- |
| GET    | `/`                                                                | Console shell; Overview is the landing destination.  |
| GET    | `/auth/login`                                                      | Start OIDC login; redirects to the provider.         |
| GET    | `/auth/callback`                                                   | Validate state and ID token; set session cookie.     |
| GET    | `/auth/logout`                                                     | Delete the session; redirect to the provider or `/`. |
| GET    | `/auth/me`                                                         | Current identity, or anonymous local state.          |
| GET    | `/api/health`                                                      | Liveness plus project and attempt counts.            |
| POST   | `/api/chat`                                                        | `{ thread_id, messages }` → SSE stream.              |
| GET    | `/api/threads?project_id=`                                         | List threads, optionally for one project.            |
| POST   | `/api/threads`                                                     | `{ title?, project_id? }` → thread.                  |
| GET    | `/api/threads/:id`                                                 | One thread with its messages.                        |
| PATCH  | `/api/threads/:id`                                                 | `{ title?, project_id? }` → change title or project. |
| DELETE | `/api/threads/:id`                                                 | Delete a thread and its messages.                    |
| GET    | `/api/events`                                                      | Factory changes as an SSE stream.                    |
| GET    | `/openapi.json`                                                    | OpenAPI 3.1 document for the API.                    |
| POST   | `/api/orgs/:org_id/projects`                                       | `{ "name", "repository_url"? }` → `201` project; `repository_url` is the public reference. |
| GET    | `/api/orgs/:org_id/projects`                                       | That org's live projects, newest first.              |
| GET    | `/api/projects/:id`                                                | One live project.                                    |
| PATCH  | `/api/projects/:id`                                                | `{ "name" }` → renamed project.                      |
| DELETE | `/api/projects/:id`                                                | Soft-delete; returns the deleted project.            |
| POST   | `/api/projects/:id/attempts`                                       | `{ "prompt" }` → `201` queued attempt.               |
| GET    | `/api/projects/:id/attempts`                                       | That project's attempts, newest first.               |
| GET    | `/api/attempts/:id`                                                | One attempt with stage, logs, deployment.            |
| GET    | `/api/deliveries`                                                  | Webhook deliveries, newest first.                    |
| GET    | `/api/deliveries/:id`                                              | One delivery with status, reason, and run link.      |
| GET    | `/api/agents`, `/api/agents/:name`                                 | List, create, read, update, delete agents.           |
| GET    | `/api/skills`, `/api/skills/:name`                                 | List, create, read, update, delete skills.           |
| GET    | `/api/skills/:name/file?path=`                                     | One file of a skill: `{ path, media_type, text }`.   |
| GET    | `/api/triggers`, `/api/triggers/:id`                               | List, create, read, update, delete triggers.         |
| GET    | `/api/runs`, `/api/runs/:id`                                       | Event-agent runs with logs and output.               |
| POST   | `/webhooks/forgejo`                                                | Forgejo delivery ingress, authenticated by HMAC.     |
| POST   | `/webhooks/github`                                                 | GitHub delivery ingress, authenticated by HMAC.      |
| GET    | `/api/overview`                                                    | Cross-project stage counts and running/attention.    |
| GET    | `/api/projects/:id/board`                                          | Ordered stages, items, and latest attempts.          |
| POST   | `/api/projects/:id/stages`                                         | `{ name, auto_start?, on_success_stage_id?, ... }`.  |
| PATCH  | `/api/projects/:id/stages/:stage_id`                               | Rename, reorder, or change stage policy.             |
| DELETE | `/api/projects/:id/stages/:stage_id`                               | Delete an empty stage.                               |
| POST   | `/api/projects/:id/work-items`                                     | `{ board_stage_id, title, ... }` → card.             |
| GET    | `/api/projects/:id/work-items/:item_id`                            | Card plus its attempt history.                       |
| PATCH  | `/api/projects/:id/work-items/:item_id`                            | Edit card fields.                                    |
| POST   | `/api/projects/:id/work-items/:item_id/move`                       | Move to a stage and position.                        |
| DELETE | `/api/projects/:id/work-items/:item_id`                            | Delete a card with no active attempt.                |
| POST   | `/api/projects/:id/work-items/:item_id/start`                      | Start a linked attempt.                              |
| GET    | `/api/orgs/:org_id/decision-inbox`                                  | Open decisions and decisions answered since the member's last look; marks returned versions seen. |
| GET    | `/api/orgs/:org_id/decisions/:decision_id/history`                  | Decision detail and append-only answer events.      |
| POST   | `/api/orgs/:org_id/decisions/:decision_id/answer`                   | Answer one authorized open decision with `action`, `work_items`, or discovery `operations`; workflow gates use their verdict. |
| POST   | `/api/orgs/:org_id/decision-answers`                                | Approve wording drift or acknowledge defaults in one homogeneous batch of up to 50. |
| GET    | `/api/orgs/:org_id/workflow-policy`                                 | Read the organization's enabled and locked values for each gate. |
| PATCH  | `/api/orgs/:org_id/workflow-policy`                                 | Update policy with a gate key and `{ "enabled": true, "locked": false }`; keys include `operator-review`. |
| GET    | `/api/projects/:id/workflow-gates`                                  | Read policy, project overrides, locks, and effective values. |
| PATCH  | `/api/projects/:id/workflow-gates`                                  | Set boolean overrides or clear one with `null`, for example `{ "preview": null }`. |
| GET    | `/api/projects/{id}/customer-contacts`                              | List project customer contacts.                       |
| POST   | `/api/projects/{id}/customer-contacts`                              | Create a contact with optional `label` and `language_tag`. |
| PATCH  | `/api/projects/{id}/customer-contacts/{contact_id}`                  | Update a contact.                                      |
| GET    | `/api/projects/{id}/customer-sheets`                                | List sheet metadata without link tokens.               |
| POST   | `/api/projects/{id}/customer-sheets`                                | Issue a sheet link; returns its token once.            |
| GET    | `/api/projects/{id}/customer-sheets/{sheet_id}`                     | Read sheet metadata without its token.                 |
| POST   | `/api/projects/{id}/customer-sheets/{sheet_id}/link`                | Replace the link and return the new token once.        |
| POST   | `/api/projects/{id}/customer-sheets/{sheet_id}/revoke`              | Revoke the active link.                                |
| GET    | `/api/projects/{id}/customer-intake/profile`                        | Read the project's intake profile.                     |
| PUT    | `/api/projects/{id}/customer-intake/profile`                        | Set required CSV fields.                               |
| GET    | `/api/projects/{id}/customer-intakes`                               | List intake summaries.                                 |
| GET    | `/api/projects/{id}/customer-intakes/{intake_id}`                   | Read one intake summary.                               |
| GET    | `/customer/sheets/{token}`                                          | Publicly read a captured customer sheet.               |
| POST   | `/customer/sheets/{token}/decisions/{decision_id}/answer`            | Submit an external customer answer.                    |
| POST   | `/customer/sheets/{token}/intake`                                   | Submit a CSV intake with `text/csv`.                   |
| POST   | `/api/workspaces`                                                  | `{ thread_id }` → `201` open workspace.              |
| DELETE | `/api/workspaces/:id`                                              | Close a workspace and remove its checkout.           |
| GET    | `/api/workspaces/:id/files?path=`                                  | List files under a relative path.                    |
| GET    | `/api/workspaces/:id/file?path=`                                   | Read one UTF-8 text file.                            |
| PUT    | `/api/workspaces/:id/file`                                         | `{ path, content }` → write a text file.             |
| DELETE | `/api/workspaces/:id/file?path=`                                   | Delete a file or empty directory.                    |
| GET    | `/api/workspaces/:id/diff`                                         | Status and capped diff against the base commit.      |
| POST   | `/api/workspaces/:id/checks`                                       | `{ check }` → bounded check result.                  |
| POST   | `/api/workspaces/:id/publish`                                      | `{ title, body? }` → branch and pull-request URL.    |
| GET    | `/projects/:slug`, `/projects/:slug/board`, `/projects/:slug/chat` | Console routes served by the SPA shell.              |
| GET    | `/apps/:org_slug/:project_slug`                                    | `308` to the trailing-slash URL.                     |
| GET    | `/apps/:org_slug/:project_slug/`, `/apps/:org_slug/:project_slug/{*path}` | Serve the current deployment, or `404`.              |

There is no projectless request endpoint and no per-attempt app URL. Former
request-shaped routes and UUID app paths return `404`. A deleted project keeps
its row, attempts, repository, and deployments, but every read path hides it and
its app URL returns `404`.

### API contract

`workbench-core::api` holds one operation registry: HTTP method and path,
request and response schema names, MCP tool name and input schema, and a
read-only flag. `GET /openapi.json` publishes those operations as an OpenAPI 3.1
document, and the MCP `tools/list` response is built from the same registry.
`wait_for_attempt` is the only MCP-only tool; it is a client convenience over
`get_attempt` rather than a factory operation. Streaming transports such as
`GET /api/events` are deliberately outside the registry: they have no JSON
request/response pair and no MCP tool equivalent.

An integration test walks the registry, calls every HTTP route with real ids and
every MCP tool, and compares the JSON payload keys with the published component
schemas. Adding an operation without wiring both surfaces fails that test.

Customer link issuance requires `WORKBENCH_CUSTOMER_LINK_SECRET`, a secret of
at least 32 bytes. When it is unset, the server starts and link issuance and
replacement return `503`. The API returns raw tokens only on creation or
replacement. Stored links contain token digests, and HTTP telemetry redacts
tokens from customer paths. A link allows 60 requests per rolling hour. CSV
intake accepts 2 MiB, at most 10,000 rows and 128 columns, and headers of 1 to
100 bytes. Intake retains the digest, header, row count, and filed gaps; it
discards uploaded bytes. Without a configured translation adapter, customer
text passes through unchanged and is labeled `en`. MCP reads use
`read_customer_sheet` and `get_customer_intake`; customer tokens do not
authorize MCP requests, and MCP has no customer write tools.

Customer contact, sheet, and intake management routes require the normal
authenticated API credential. In OIDC mode, only `GET /customer/sheets/{token}`,
`POST /customer/sheets/{token}/decisions/{decision_id}/answer`, and
`POST /customer/sheets/{token}/intake` accept an unauthenticated customer link.

Serving resolves the slug through the store, reads the project's `current`
pointer, and only then serves files from that version directory. Absolute
paths, `..`, and symlinks that canonicalize outside the version directory are
rejected.

The console lives in `ui/` (Vite + React + assistant-ui). `pnpm build` writes
hashed assets into `crates/workbench-server/static/`, which `include_dir!`
embeds into the binary. A fresh checkout without a UI build serves a placeholder
shell; CI and the Docker image build it before Rust. Deployment links open
top-level rather than in a same-origin iframe.

### Conversation

`POST /api/chat` runs a model tool loop against the same MCP toolset. The body
is `{ thread_id, messages }`. The thread must already exist; create it with
`POST /api/threads`. The browser sends the thread's active message path, and
the server rewrites the thread's stored messages on each turn. The server streams
cumulative assistant content as server-sent events and ends with
`data: [DONE]`. Tool calls and results appear as message parts.

Threads, messages, and approvals live in Postgres. A thread without a title is
named from its first user message, up to 60 characters. Only the active branch
is stored; edited or regenerated alternatives are gone after a reload.

The run stores the turn before it starts and again after every tool result,
with the reply marked `incomplete`. It becomes `complete` when the run
finishes. A client disconnect or a server crash leaves an incomplete reply,
never a lost turn or an unrecorded write.

The loop is capped at eight model turns. A missing model configuration returns
`503`; an upstream failure before the first frame returns `502`; later failures
arrive as an `error` event. The model key stays server-side.

#### Write-tool approval

A tool whose MCP annotation is not read-only is not executed. The server stores
a pending approval, keyed by thread and tool call. The stream then ends with
status `requires_action` and an `approval` part on the tool call, without
`[DONE]`. The console shows Allow and Deny on the tool card, and a reloaded
thread keeps a pending approval answerable.

The client resumes by posting the history again with the paused assistant
message last and its approval part carrying `approved: true` or `false`.

- Allow: the approval is claimed with a conditional update, so the first
  decision wins, and then the tool runs.
- Deny, an unknown approval, a tool name or arguments mismatch, or an approval
  already decided: the call gets an error result and never runs.

The resumed run continues the same assistant message and streams only the tool
calls it settled plus new output. Before it asks the model again, it settles
every open tool call in order: read tools run, and the next write tool pauses
again. Each approval records the turns the reply had used, and a resume
continues from there, so the eight-turn cap spans resumes.

A tool call left undecided in an earlier message, because the user typed
instead of deciding, goes to the model with an error result. Model APIs reject
unanswered tool calls.

### Live updates

`Factory` publishes a domain event after every persisted project, attempt, and
deployment change. `GET /api/events` forwards those events to the console over
server-sent events:

| Event                  | Payload                                          |
| ---------------------- | ------------------------------------------------ |
| `project.created`      | project JSON                                     |
| `project.updated`      | project JSON                                     |
| `project.deleted`      | project JSON with `deleted_at` set               |
| `attempt.queued`       | attempt JSON                                     |
| `attempt.updated`      | attempt JSON with stage, logs, error, deployment |
| `board.updated`        | `{ project_id }`; refetch that board             |
| `deployment.activated` | `{ project_id, attempt_id, url }`                |

Each frame is `event: <type>`, `id: <sequence>`, `data: <JSON>`. The sequence is
process-local and resets on restart. Every connection starts with `resync`, and
a subscriber that falls behind the in-process broadcast gets another `resync`
instead of a silent gap. There is no event log or replay: `resync` tells the
client to refetch projects and the attempts it holds. A 15-second comment
keep-alive defeats idle proxy timeouts, and the route inherits the same auth
middleware and session cookie as the rest of `/api`.

Events exist only in process today. A later out-of-process worker can feed the
same publisher from `LISTEN/NOTIFY`; the endpoint and the console client do not
change. The console mounts one `LiveProvider` in `ui/src/main.tsx` and renders
live entities over assistant-ui tool snapshots, falling back to the snapshot
when no event has arrived.

### Webhooks

`POST /webhooks/forgejo` and `POST /webhooks/github` are public in the auth
middleware because each delivery carries its own credential: an HMAC-SHA256
signature over the raw body (`X-Forgejo-Signature`/`X-Gitea-Signature` in hex,
or `X-Hub-Signature-256` as `sha256=<hex>`). A missing or mismatched signature
returns `401`; a provider without a configured secret returns `404`; bodies over
1 MiB are rejected before verification.

`workbench-adapters` owns the provider headers and payload shapes; a
`WebhookProvider` returns a normalized event with the repository, number,
action, actor, head SHA, and base ref. `Factory::receive_webhook` enforces the
configured owner, stores the delivery idempotently by
`(provider, provider_delivery_id)`, and records `ignored` with a reason when
nothing matches. A retry returns `200` with the stored outcome; a first
acceptance returns `202`. The raw payload stays in Postgres and is never part of
the API response. Delivery reads are registry operations, so they exist over
HTTP and MCP; the ingress routes are deliberately not in the registry.

A matching trigger renders its prompt from the event and creates a durable run.
Runs are FIFO per agent and have their own in-memory queue; a restart fails
every non-terminal run instead of resuming it. `AgentRunner` clones the
repository into `$DATA/runs/<run-id>/`, composes the agent prompt with the event
summary and its skills, and runs a bounded model loop over the checkout. The
tools are `list_files`, `read_file`, `search`, `git_diff`, and `post_comment`;
there is no shell and no factory tool. Path traversal and symlink escapes are
rejected, and file, search, diff, and comment output are capped. The only write
is a comment on the triggering issue or pull request through `ForgeClient`; the
final answer is stored on the run but is never posted automatically.
`WORKBENCH_RUN_TIMEOUT` bounds the whole run.

Agents, skills, and triggers are rows in the shared Postgres database, reached
through the `EventStore` boundary that `PostgresStore` implements alongside
`Store` and `BoardStore`. Triggers match provider, event, action, and optional
repository globs, so one endpoint can route several repositories to different
agents.

### MCP (stdio and HTTP)

The MCP surface exposes 64 tools, generated from the operation registry plus
`wait_for_attempt`:

| Tool                    | Arguments                                              | Result                                                                |
| ----------------------- | ------------------------------------------------------ | --------------------------------------------------------------------- |
| `get_health`            | —                                                      | `status` plus live project and attempt counts.                        |
| `create_project`        | `name?`, `repository_url?`                             | Project JSON.                                                         |
| `list_projects`         | —                                                      | Live project array, newest first.                                     |
| `get_project`           | `id` or `slug`                                         | Project JSON.                                                         |
| `update_project`        | `id`, `name`                                           | Renamed project JSON; slug and URL unchanged.                         |
| `delete_project`        | `id`                                                   | Soft-deleted project JSON with `deleted_at`.                          |
| `submit_attempt`        | `project_id`, `prompt`                                 | Queued attempt JSON.                                                  |
| `list_attempts`         | `id` (project)                                         | Attempt array, newest first.                                          |
| `get_attempt`           | `id` (attempt)                                         | Attempt JSON with stage/logs.                                         |
| `get_workflow_gates`    | `project_id`                                           | Org policy, project overrides, locks, and effective gate settings.    |
| `wait_for_attempt`      | `id`, `timeout_ms?`                                    | Attempt when terminal or the timeout elapses (default 60s, max 300s). |
| `get_overview`          | —                                                      | Live project summaries with stage counts and attention.               |
| `get_board`             | `id` (project)                                         | Ordered stages, items, and latest attempts.                           |
| `create_stage`          | `project_id`, `name`, policy fields                    | Stage JSON.                                                           |
| `update_stage`          | `project_id`, `stage_id`, fields                       | Updated stage JSON; cycles refused.                                   |
| `delete_stage`          | `project_id`, `stage_id`                               | `{ "deleted": true }`; empty stages only.                             |
| `create_work_item`      | `project_id`, `board_stage_id`, `title`, fields        | Card JSON.                                                            |
| `get_work_item`         | `project_id`, `item_id`                                | Card plus attempt history.                                            |
| `update_work_item`      | `project_id`, `item_id`, fields                        | Updated card JSON.                                                    |
| `move_work_item`        | `project_id`, `item_id`, `board_stage_id`, `position?` | Moved card JSON.                                                      |
| `delete_work_item`      | `project_id`, `item_id`                                | `{ "deleted": true }`; no active attempt.                             |
| `start_work_item`       | `project_id`, `item_id`                                | Queued linked attempt JSON.                                           |
| `open_workspace`        | `thread_id`                                            | Open workspace JSON; idempotent while open.                           |
| `close_workspace`       | `id`                                                   | Closed workspace JSON; checkout removed.                              |
| `list_workspace_files`  | `id`, `path?`                                          | Relative entries, capped and sorted.                                  |
| `read_workspace_file`   | `id`, `path`                                           | `{ path, content }` for a UTF-8 text file.                            |
| `write_workspace_file`  | `id`, `path`, `content`                                | `{ path, bytes }`.                                                    |
| `delete_workspace_file` | `id`, `path`                                           | `{ deleted: true }`.                                                  |
| `get_workspace_diff`    | `id`                                                   | `{ status, diff, truncated }`.                                        |
| `run_workspace_check`   | `id`, `check`                                          | `{ check, exit_code, output, truncated, timed_out, duration_ms }`.    |
| `publish_workspace`     | `id`, `title`, `body?`                                 | `{ branch, pull_request_url }`.                                       |

Agent, skill, and trigger management (`list`, `create`, `get`, `update`,
`delete`), skill file reads (`read_skill_file`), and delivery/run reads
(`list_deliveries`, `get_delivery`, `list_runs`, `get_run`) are generated from
the same registry. Webhook ingress has no MCP tool.

`GET /.well-known/oauth-protected-resource` is public and always returns `404`; the route stays registered so a discovery probe gets a clean `404` instead of the login redirect. `GET /mcp/server-card` publishes the Server Card and `/.well-known/ai-catalog.json` points at it; both are public, cacheable, and derived from the request host. When a client declares `io.modelcontextprotocol/tasks`, `submit_attempt` and `start_work_item` materialize an in-process task backed by the durable attempt; `tasks/get` polls it, `tasks/cancel` is cooperative, and `wait_for_attempt` remains the fallback. Prompts (`ship_feature`, `fix_failed_attempt`, `triage_board`, `review_deployment`) are user-invoked workflows over the same tools and resources.

Resources mirror the same state without a tool call. `workbench://orgs`,
`workbench://deliveries`, `workbench://agents`, `workbench://triggers`, and
`workbench://runs` list the roots; templates cover an org's projects, one project, its board and
attempts, one attempt and its logs, and one of each other entity. Reads return
JSON, or Markdown for logs, with `cacheScope` `private`. Unknown resources are
`-32602`. Skills are not under `workbench://`; they are served by the Skills
extension below.

**Skills extension.** The server declares `io.modelcontextprotocol/skills` with
`directoryRead`. `skills/list` returns the factory catalog in order: the
built-in skills (`workbench-factory` first), then stored skills newest first.
Each entry is at `skill://<name>/SKILL.md`, with the frontmatter `name` and
`description` and a manifest of every file: its `skill://<name>/<path>` URI,
`sha256:` digest, and size. `skills/get` returns one entry. `resources/read` of
a manifest URI returns the same text and media type as `read_skill_file`, so a
client can verify each file against the manifest. `resources/directory/read`
lists the direct children of `skill://<name>/` or of a subdirectory such as
`skill://<name>/references/`, marking directories `inode/directory`. These
methods, and skill file reads, carry `ttlMs` of 30 seconds and `cacheScope`
`private`; an unknown skill or file is `-32602`.

The six built-in skills (`workbench-factory`, `shipping-attempts`,
`working-the-board`, `changing-code`, `diagnosing-failures`, `event-agents`) are
embedded in `workbench-core` and are never stored: creating, updating, or
deleting one returns `409`, and an agent cannot list one in `skills`. A stored
skill has one file, `SKILL.md`. A few references are generated from code:
`workbench-factory/references/tools.md` from the operation registry, and
`event-agents/references/agent-tools.md` and `placeholders.md` from the agent
tool and trigger placeholder lists.

The `server/discover` instructions are `workbench_core::skills::guidance()`: the
`workbench-factory` body, an index of the other built-in skills, and how to load
one. The console operator's system prompt is the same text plus a line about the
selected project, so both surfaces give agents the same advice. Each prompt
names the built-in skill for its workflow: `ship_feature` and
`review_deployment` name `shipping-attempts`, `fix_failed_attempt` names
`diagnosing-failures`, and `triage_board` names `working-the-board`.

Successful results carry the JSON as text content and the exact value as
`structuredContent`; arrays stay arrays. Every result includes
`resultType: "complete"`. Each tool advertises a `title`, `readOnlyHint`, a
correct `destructiveHint` (true for every delete), an `idempotentHint`, and a
self-contained `outputSchema`. Argument problems return a tool result with
`isError: true`; an unknown tool name is a JSON-RPC error `-32602`.

The same toolset is served over two transports by the official `rmcp` SDK:

- **stdio**, line-delimited JSON-RPC 2.0, for local MCP clients. Logs go to
  stderr so stdout stays protocol-clean.
- **Streamable HTTP** at `POST /mcp`, stateless: no `Mcp-Session-Id`, no
  server-initiated stream. Every request carries `MCP-Protocol-Version`,
  `Mcp-Method`, and (for tool calls) `Mcp-Name`; requests return
  `application/json`; notifications return `202`; `GET`/`DELETE` return `405`.
  A present `Origin` must match the request host or the server returns `403`.

The chat orchestrator calls this same toolset, so a capability added for
external agents is immediately available in the console. The server supports
protocol revision `2026-07-28` only; `server/discover` reports it and legacy
`initialize` handshakes are refused.

MCP exposes the read-only `get_decision_inbox`, `get_decision_history`, and
`get_workflow_gates` tools. An inbox read through MCP never marks a member's
decisions seen. Policy updates and single or bulk answers are HTTP-only. Any
organization member can answer a `member`-audience decision. An `operator`
decision can be answered only by an org admin or owner. Bulk answers contain
one decision kind: approve
`wording-drift` decisions or acknowledge `default-applied` decisions. A batch
contains at most 50 decisions.

Example MCP client config (stdio):

```json
{
  "mcpServers": {
    "workbench": {
      "command": "/path/to/workbench",
      "args": ["mcp"],
      "env": { "WORKBENCH_DATA_DIR": "/path/to/data" }
    }
  }
}
```

Remote clients can use `http://<host>:8787/mcp` with any Streamable HTTP MCP
client. When authentication is enabled, send `Authorization: Bearer <token>`
using a per-user API token created in Workbench, or share the browser session
cookie. The stdio transport (`workbench mcp`) uses the configured
`WORKBENCH_STDIO_SUBJECT` and that subject's stored memberships.

## On-disk layout

```
$WORKBENCH_DATA_DIR/                 file artifacts only; rows live in Postgres
  git-askpass.sh                   mode 0700, no secret
  repos/<slug>.git/                local bare repositories (default adapter)
  worktrees/<attempt-id>/          one fresh clone per attempt
  worktrees/ws-<workspace-id>/     one editable checkout per thread
  checks/<workspace-id>/target/    cargo output; never inside a checkout
  builds/<attempt-id>/             builder artifact
  deployments/<project-id>/<attempt-id>/   immutable staged version
  deployments/<project-id>/current         pointer file with an attempt id
  runs/<run-id>/                           event-agent checkout and workspace
```

Worktrees, builds, and deployments are siblings, never inside a worktree, so
`git add --all` cannot pick up build or deployment output. Old `jobs/` and
`apps/<uuid>/` trees are ignored and never read.

## Failure semantics

- Adapter errors are wrapped per stage and stored on the attempt; the attempt
  ends `failed` with `deployment` absent.
- A failed attempt never touches the project's `current` pointer, so the last
  deployed content stays live.
- Empty prompts are rejected before an attempt is created (HTTP `400`, MCP tool
  error).
- An attempt never writes a repository's default branch, whatever it is called:
  the push target is built in one place and refuses any ref outside
  `refs/heads/attempt/`. Integrating `attempt/<id>` is a human or merge step, and the
  provisioned `main` is never moved by an attempt.
- If the repository push fails, the attempt fails and the project stays
  readable and usable for later attempts.
- A soft-deleted project disappears from lists, lookups, attempt reads, health
  counts, and app serving while its rows and files stay on disk.
- Artifact and deployment paths are validated against traversal; symlinks are
  not followed outside the version directory.
- An attempt interrupted by a restart becomes `failed` with an interruption log
  line; a crash between recording `deployed` and switching the pointer is
  repaired at startup.

## Telemetry

`workbench_server::telemetry` exports traces, logs, and metrics over OTLP/HTTP.
`main` calls `telemetry::init` before anything else and `Telemetry::shutdown`
after the command returns, which flushes the providers.

**Enablement.** `TelemetryConfig::from_env` reads the standard `OTEL_*`
variables (listed in the README). A signal is active when it has an endpoint,
`OTEL_SDK_DISABLED` is not `true`, and its `OTEL_<SIGNAL>_EXPORTER` is not
`none`. A base `OTEL_EXPORTER_OTLP_ENDPOINT` gets `/v1/traces`, `/v1/logs`, or
`/v1/metrics` appended; a per-signal endpoint is used as given. The protocol is
`http/protobuf` or `http/json`. `grpc`, an unknown protocol, or an unknown
exporter value fails startup. With no active signal, `init` still installs the
stderr subscriber.

**Subscriber layers.** `init` builds one `tracing` registry:

- a `fmt` layer on stderr, filtered by `RUST_LOG` (default `info`). Stdout
  belongs to the MCP stdio transport.
- when traces are active, a `tracing-opentelemetry` layer: every `tracing` span
  becomes an OTel span.
- when logs are active, an OpenTelemetry log bridge: every `tracing` event
  becomes a log record correlated with the current span.

The two exporting layers use the same `RUST_LOG` filter and also switch off the
`opentelemetry`, `hyper`, `h2`, `reqwest`, and `tower` targets, so the
exporter's own HTTP traffic is never exported. `init` also installs the W3C
trace-context propagator and the global tracer and meter providers.

**HTTP.** `instrument_request` is the outermost layer on the router, outside
`auth::require_auth`, so requests that auth rejects are still traced. It opens
a server span named `<METHOD> <route template>` (the method alone when no route
matched) and continues an incoming `traceparent`. Attributes are
`http.request.method`, `http.route`, `url.path` (no query string), and
`http.response.status_code`. A `5xx` response sets the span status to error.
Paths under `/otlp/` are skipped.

**Pipeline.** `Factory::run_attempt` runs inside an `attempt` span with
`workbench.attempt.id` and `workbench.project.id`; a failed attempt sets the
span status to error. `execute` opens child spans `generating`, `building`,
and `deploying`, one per stage.

**Metrics.**

| Name                           | Unit | Attributes                                                       |
| ------------------------------ | ---- | ---------------------------------------------------------------- |
| `http.server.request.duration` | `s`  | `http.request.method`, `http.route`, `http.response.status_code` |
| `workbench.attempt.duration`   | `s`  | `workbench.attempt.outcome` (`deployed` or `failed`)             |

Both are histograms. `http.route` is omitted when no route matched.

### Browser relay

The console exports browser telemetry through the server so collector
credentials stay server-side. `relay::Relay` is built from the same
`TelemetryConfig` as backend export and installed by `Server::with_telemetry`.

`POST /otlp/v1/traces` and `POST /otlp/v1/logs` forward the request body and its
`Content-Type` (and `Content-Encoding`, if present) unchanged to that signal's
collector endpoint, resolved as for backend export. The server adds its export
headers, signal-specific or `OTEL_EXPORTER_OTLP_HEADERS`. Client cookies and
`Authorization` are not forwarded. The response carries the collector's status,
body, and content type.

| Status | Cause                                                               |
| ------ | ------------------------------------------------------------------- |
| `404`  | Signal not exported: no endpoint, exporter `none`, or SDK disabled. |
| `415`  | Content-Type is not `application/json` or `application/x-protobuf`. |
| `413`  | Body over 1 MiB (`MAX_RELAY_BODY`).                                 |
| `502`  | Collector unreachable, or no answer within 10 s.                    |
| `401`  | No session cookie or bearer token on the request.                   |

Neither route is in `auth::is_public`: with `WORKBENCH_AUTH=oidc` the browser's
same-origin export carries the session cookie. An unauthenticated request gets
`401` with a plain `WWW-Authenticate: Bearer`, not a redirect to login.
`instrument_request` skips `/otlp/`, so relayed exports are not server spans.

**Console handoff.** When traces or logs are exported, `web::console_html`
inserts `<script type="application/json" id="workbench-telemetry">` before
`</head>`. `TelemetryConfig::browser_settings` supplies the JSON:
`serviceName` (`<service name>-ui`), `serviceVersion`, `resourceAttributes`
(`OTEL_RESOURCE_ATTRIBUTES` without `service.name`), and the booleans `traces`
and `logs`. `<` is escaped as `\u003c`. No endpoint or header appears in the
page.

**Browser SDK.** `ui/src/main.tsx` calls `readTelemetrySettings`
(`ui/src/telemetry.ts`), which returns `null` when the element is missing,
malformed, or has both `traces` and `logs` false. Otherwise `main.tsx` awaits a
dynamic `import("./telemetry-sdk")` before the first render, so the initial
requests are traced. That module is its own chunk (about 35 kB gzip) and is
never fetched without settings. A failed start logs a `console.warn` and the
console still renders.

`startTelemetry` in `ui/src/telemetry-sdk.ts` calls `startBrowserSdk` with
fetch, document-load, navigation, errors, user-action, and web-vitals
instrumentations. Traces export to `<origin>/otlp/v1/traces` and logs to
`<origin>/otlp/v1/logs`. The SDK starts both signals, so a signal the server
does not export gets a processor that drops everything and nothing reaches its
relay route. The fetch instrumentation ignores `/otlp/` URLs, so exports are
not traced. It adds `traceparent` to same-origin requests only, which links
browser spans to the server spans from `instrument_request`. The SDK has no
metrics, so there is no browser metrics path.

Packages are pinned exactly in `ui/package.json`: `@opentelemetry/browser-sdk`
0.9.2, `@opentelemetry/browser-instrumentation` 0.13.0 (imported from its
`experimental/*` subpaths), and `@opentelemetry/api` 1.10.0.
`ui/e2e/telemetry.spec.ts` covers the no-settings case (no SDK chunk, no
`/otlp/` request) and the traced case (relay export and `traceparent`).

## Deploying workbench itself

Workbench is a container image built from the repository `Dockerfile`, served
by a TrueNAS SCALE custom app on hive. Hive no longer exposes the REST API, so
CI talks to the TrueNAS MCP server at `https://hive-mcp.58lab.org/mcp`
(JSON-RPC over HTTPS). On every push to `main`: tests, image build, push to the
Forgejo registry, `app_pull_images` for an existing app (or `app.create` with a
structured `custom_compose_config` for the first install), then a wait for the
job and for `RUNNING`.

This is deliberately separate from the `Deployer` port: the port deploys
_factory output_, while this pipeline deploys _the factory_. They share the same
principle — one standard path, configured in one place. Details and secrets are
in [deployment.md](deployment.md).

## Security posture

With `WORKBENCH_AUTH=oidc`, the HTTP surfaces require a session or bearer token.
Without it, the skeleton assumes trusted local use. Before exposing it:

- Sandbox the agent and build steps (no host credentials, resource limits).
- Turn on OIDC and create only the organization memberships that each account
  needs.
- Protect the Forgejo token; it grants repository write access and is kept out
  of logs, URLs, and argv. The internal Forgejo address is kept out of every
  client response.
- Protect the model API key; it is read from the environment, redacted from
  `Debug`, and never sent to the browser. `/api/chat` spends money and triggers
  builds.
- Protect bearer tokens and the OIDC client secret; both are redacted from
  `Debug`, never logged, and sent only to their configured endpoints.
- Terminate TLS at the edge. Session cookies are `Secure` by default, and OIDC
  redirect URLs must be HTTPS outside local development.
- There is no CSP yet. Generated apps are served from the same origin behind
  auth, so a malicious generated page can issue same-origin requests; treat
  generated content as untrusted and add a CSP before broad exposure.

## Roadmap

1. Model-backed agent emitting the standard contract.
2. Container builder + Docker deploy adapter.
3. Bounded and durable attempt queue with cancellation.
4. Per-user ownership, roles, quotas, and per-user namespaces.
5. Deployment history, rollback, and per-app logs.
