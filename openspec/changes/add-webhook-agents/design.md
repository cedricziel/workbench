# Design

## Context

See `proposal.md`. The relevant starting points:

- `workbench_core::Api` is the operation registry; `api-contract` requires every
  operation to exist over HTTP and MCP.
- `Factory` is the only facade surfaces use; it owns the store, the pipeline,
  and the per-project attempt queue.
- `ChatModel` is a provider-neutral streaming model with tool calls, already
  implemented by `OpenAiChatModel`.
- `PostgresStore` creates one additive schema at startup and keeps project,
  attempt, board, thread, and session state in one database.
- `ChatModel` is a provider-neutral streaming model with tool calls, already
  implemented by `OpenAiChatModel`.
- `auth::require_auth` middleware exempts a fixed list of routes.
- `GitRunner` already keeps tokens out of URLs, argv, and `.git/config`.
- Dependencies do not include an HTTP signature library; `sha2` is present.

The shaping constraints are: one facade, adapters at the edges, no
authorization model to extend, and no long-lived worker infrastructure.

## Goals / Non-Goals

**Goals:**

- Verified inbound events from Forgejo and GitHub with one normalized shape.
- Durable, idempotent deliveries and a readable audit trail.
- Agents, skills, and triggers managed through the same registry-driven
  HTTP/MCP surfaces as everything else.
- Durable runs with logs, output, and failure reasons.
- A pull-request review that checks out the change and posts a comment.
- No new credential type: existing Forgejo/GitHub tokens and a per-provider
  webhook secret.

**Non-Goals:**

- Outbound notifications, retries of failed runs, or replay of old deliveries.
- Code changes, commits, pushes, or pull requests authored by an event agent.
- A general workflow engine: one trigger maps one event to one agent run.
- Sandboxing beyond no shell, no network tools, path confinement, size caps,
  and a turn/time budget.
- A console UI for agents and runs; v1 exposes the API and MCP tools.

## Decisions

### 1. Ingress adapters in `workbench-adapters`, normalization in core

`workbench-core::webhook` defines the provider-neutral event model and the
boundary:

```rust
pub enum Forge { Forgejo, Github }

pub struct WebhookRequest {
    pub headers: Vec<(String, String)>, // lowercased names, duplicates preserved
    pub body: Vec<u8>,
}

pub trait WebhookProvider: Send + Sync {
    fn forge(&self) -> Forge;
    /// HMAC check over the raw body. Constant-time comparison.
    fn verify(&self, request: &WebhookRequest) -> Result<()>;
    /// Parsed, provider-neutral event; rejects a body that is not the declared kind.
    fn normalize(&self, request: &WebhookRequest) -> Result<WebhookEvent>;
}
```

Adapters own header names, signature encodings, and payload shapes. They build
the clone/API URLs from configuration, never from payload fields, so a signed
payload cannot redirect a clone to another host.

Alternatives: parse payloads in the route. Rejected: provider-specific branches
would spread into the surface. Put the whole ingress in an adapter trait that
does HTTP. Rejected: verification and persistence policy belong in the facade,
not in an adapter.

`WebhookEvent` carries `provider`, `kind`, `action`, `delivery_id`, `actor`,
`repository { owner, name, full_name, html_url }`, `number`, `title`, `body`,
`url`, `head_sha`, `base_ref`, and `ref`. Unknown or unsupported event kinds are
returned as `WebhookEventKind::Unsupported { event, action }` and stored as
ignored, not rejected: a valid signature should leave an audit row.

### 2. HMAC verification is exact and body-first

- GitHub: `X-Hub-Signature-256: sha256=<hex>`, HMAC-SHA256 over the raw body.
- Forgejo/Gitea: `X-Forgejo-Signature` or `X-Gitea-Signature` (hex), plus
  `X-Forgejo-Event`/`X-Gitea-Event` and `X-Forgejo-Delivery`/`X-Gitea-Delivery`.

The route reads `Bytes`, never `Json`, so the signature covers the exact bytes.
The body limit is 1 MiB via `DefaultBodyLimit` on the two routes. A duplicate
signature header is rejected. Comparison uses `hmac` + `subtle`'s constant-time
equality; no hand-rolled comparison. A missing signature, wrong secret, tampered
body, or unsupported signature scheme returns `401`. The secret never appears in
errors or logs.

Use the `hmac` crate rather than `sha2` composition by hand: one dependency,
constant-time by construction, and no opportunity to reintroduce a short-circuit
compare.

### 3. Routes are public but signature-authenticated

```
POST /webhooks/forgejo
POST /webhooks/github
```

When a provider has no configured secret, its route returns `404`; the route is
still mounted so the response is uniform. With a secret configured, no session
or bearer token is required — the signature is the credential. `auth::require_auth`
gains these two paths to its exempt set. All management and read endpoints stay
behind the existing middleware.

Response:

```json
{
  "id": "…",
  "delivery_id": "…",
  "status": "queued",
  "run_id": "…",
  "reason": null
}
```

`202` on first acceptance (whether queued or ignored), `200` for a duplicate
provider delivery id with the recorded outcome, `400` for a signed but unparsable
body, `401` for a failed signature, `404` for an unconfigured provider.

### 4. Deliveries and idempotency

`webhook_deliveries` has a workbench UUID `id` and a unique
`(provider, provider_delivery_id)`. When the provider sends no delivery id, the
adapter derives one from `sha256(provider + event + body)`. The insert is
`INSERT … ON CONFLICT DO NOTHING`; a conflict returns the stored row, so a forge
retry cannot create a second run.

The delivery stores metadata and the raw payload, not headers. Status values:

- `received` — stored, not yet dispatched (transient within a request)
- `ignored` — no trigger, unsupported event, or repository outside the owner scope
- `queued` — a matching trigger created a run
- `failed` — a trigger matched but dispatch could not start a run

`reason` explains `ignored`/`failed` in one line. The raw payload is capped by
the 1 MiB body limit.

### 5. Owner scope is checked before triggers

A delivery is accepted only when `repository.owner` equals the configured
`WORKBENCH_FORGEJO_OWNER` or `WORKBENCH_GITHUB_OWNER` for its provider. A valid
signature from outside that scope is stored as `ignored` with reason
`repository outside configured owner`. Without this, one leaked hook secret
would let any repository spend model tokens.

The scope check is a string equality on the normalized owner, which is parsed
from a signed payload. It is not a suffix or substring match.

### 6. Definitions, skills, and triggers are rows, not files

Postgres tables (`agents`, `skills`, `triggers`) with HTTP/MCP CRUD:

```
GET/POST        /api/agents            GET/PATCH/DELETE /api/agents/{name}
GET/POST        /api/skills            GET/PATCH/DELETE /api/skills/{name}
GET/POST        /api/triggers          GET/PATCH/DELETE /api/triggers/{id}
```

Names are lowercase, hyphen-separated, at most 48 characters, and immutable;
`PATCH` edits the rest. Validation:

- An agent's `tools` must be a non-empty subset of the runtime's built-ins and
  its `skills` must exist. `max_turns` is 1–16 (default 8).
- A skill's body is capped at 64 KiB.
- A trigger names an existing agent, `provider` in `forgejo|github`, `event` in
  `pull_request|issues|issue_comment|pull_request_comment|push`, and `actions`
  (empty means any action). Its `repositories` list holds at most 16
  case-insensitive glob patterns matched against `owner/name`; an empty list
  means any repository in the owner scope. Its `prompt` is capped at 8 KiB and
  may only use the placeholders `{{repository}}`, `{{full_name}}`, `{{number}}`,
  `{{title}}`, `{{body}}`, `{{actor}}`, `{{url}}`, `{{action}}`, `{{head_sha}}`,
  and `{{ref}}`. Unknown placeholders are rejected on save.
- Deleting an agent or skill still referenced by another row returns `409`.

Skills are composed into the run's system prompt (`## Skills`, then each name,
description, and body). There is no separate retrieval step: an agent sees
exactly the skills it lists, which keeps behavior reproducible and auditable.

Alternatives: files under `$DATA`. Rejected by the chosen scope: remote
management and audit are wanted, and the existing JSON API is the natural
surface. A dedicated `agents` directory would also need reload and consistency
rules that rows get for free.

### 7. Trigger matching and dispatch order

On a normalized event:

1. Owner scope check.
2. Insert the delivery (or return the existing one).
3. First enabled trigger matching provider, event, action, and repository
   pattern (in creation order) wins. No match → `ignored`, reason
   `no matching trigger`.
4. Render the prompt. A missing value for a referenced placeholder →
   `failed`, reason `trigger requires <field>`; no run.
5. If no model is configured → `failed`, reason `model not configured`; no run.
6. Create the run `queued`, set the delivery `queued`, enqueue, return `202`.

Dispatch happens after the durable insert and before the HTTP response only in
the sense of enqueueing; the model loop never blocks the webhook response.

### 8. Runs are durable and per-agent FIFO

`agent_runs` rows carry `id`, `delivery_id`, `agent`, `trigger`, `status`,
`repository`, `number`, `head_sha`, `prompt`, `logs`, `output`, `error`, and
timestamps. Statuses are `queued → running → succeeded | failed`.

A `RunQueue` mirrors `Factory`'s attempt queue: one worker per agent name,
FIFO within an agent, concurrent across agents. There is no durable queue; like
attempts, a restart marks non-terminal runs `failed` with
"run interrupted by restart" and appends a log line. Startup recovery runs in
`Factory::recover`.

### 9. The executor is a core pipeline variant

`workbench-core::runs::AgentRunner` drives the loop:

```rust
pub struct RunInput {
    pub run: Run,
    pub agent: AgentDefinition,
    pub skills: Vec<Skill>,
    pub event: WebhookEvent,
    pub prompt: String,
}

pub trait RunExecutor: Send + Sync {
    async fn execute(&self, input: RunInput, log: LogSink) -> Result<RunOutcome>;
}
```

It uses `ChatModel`, `Workspace`, and `ForgeClient` ports plus the configured
time budget. It is not an `Agent`: `Agent` produces a project tree for the
build/deploy pipeline, while an event agent inspects an existing tree and
produces a comment. Keeping them separate prevents `attempt` rows from
pretending to be reviews.

The system prompt is the agent's `system_prompt`, then the event summary, then
the skills. The trigger prompt is the user message. The loop stops on no tool
calls, `max_turns`, an overall timeout (`WORKBENCH_RUN_TIMEOUT`, default 600s),
or a model error. The final assistant text is stored as the run output; only an
explicit `post_comment` call writes to the forge.

Tools (inside the checkout, path-confined):

| Tool           | Args                        | Behavior                                                     |
| -------------- | --------------------------- | ------------------------------------------------------------ |
| `list_files`   | `path?`                     | Up to 400 relative paths, `.git` excluded.                   |
| `read_file`    | `path`, `offset?`, `limit?` | UTF-8 text, 256 KiB / 4000 lines max.                        |
| `search`       | `query`, `glob?`            | Literal, case-sensitive matches, 200 max, `path:line: text`. |
| `git_diff`     | —                           | Base-to-head patch from the workspace, 256 KiB cap.          |
| `post_comment` | `body`                      | Comment on the event's issue/PR; 64 KiB cap.                 |

No shell and no factory MCP tools are exposed. A path that is absolute, escapes
the checkout, or reaches through a symlink to outside is rejected. Every tool
result is truncated with an explicit marker rather than silently cut.

### 10. Workspace and forge clients are separate ports

```rust
pub struct CheckoutRequest {
    pub forge: Forge,
    pub repository: RepoRef,
    pub number: Option<u64>,
    pub head_sha: Option<String>,
    pub base_ref: Option<String>,
    pub kind: WebhookEventKind,
}

pub trait Workspace: Send + Sync {
    async fn prepare(&self, request: &CheckoutRequest, dir: &Path) -> Result<Checkout>;
}

pub trait ForgeClient: Send + Sync {
    fn forge(&self) -> Forge;
    async fn comment(&self, repository: &RepoRef, number: u64, body: &str) -> Result<()>;
}
```

`Workspace` clones the base repository, fetches `refs/pull/<n>/head` and the
base branch, checks out the head, and returns the head SHA plus a capped diff.
Issue/comment events check out the default branch; push events check out the
pushed commit. `ForgeClient` posts to the provider's issue-comment endpoint.
Forgejo reuses `WORKBENCH_FORGEJO_*`; GitHub uses `WORKBENCH_GITHUB_TOKEN` and
`WORKBENCH_GITHUB_API_URL` (default `https://api.github.com`).

Clone URLs are constructed from configuration and owner/name, not from payload
`clone_url` fields. Forgejo uses the existing askpass credentials; GitHub writes
a second askpass script with its token, so neither token lands in a remote URL.

### 11. One facade, more methods

`Factory` keeps its role as the only surface-facing facade. It gains:

- `receive_webhook(event) -> Receipt`
- agent/skill/trigger CRUD delegating to the store
- `list_deliveries` / `get_delivery`
- `list_runs` / `get_run`
- run recovery in `recover`

The executor, workspace, and forge clients are injected through a
`Factory::with_events(event_store, runner)` builder so existing project/attempt
construction in tests stays untouched. The webhook route verifies with a
provider from a map in `AppState`, then calls `Factory::receive_webhook`.

### 12. Schema and restart behavior

The event tables are added to the existing single Postgres DDL statement as
additive `CREATE TABLE IF NOT EXISTS` entries:

- `webhook_deliveries`, keyed by a UUID id with a unique
  `(provider, provider_delivery_id)` and a nullable `run_id`.
- `agents`, `skills`, `triggers`, and `agent_runs`, with the trigger-to-agent
  foreign key and the run-to-delivery link.

There is no schema version and no migration step; schema creation is idempotent
alongside the project, board, thread, and session tables. The two PR layers each
add their tables, so the second layer applies on top of the first.

## Risks / Trade-offs

- **Model cost from events.** Owner scope, trigger opt-in (a row must exist),
  `max_turns`, and `WORKBENCH_RUN_TIMEOUT` bound spend. A forge can still retry;
  delivery ids make retries idempotent.
- **Prompt injection from repository content and event bodies.** Treated as
  untrusted data in the prompt; the agent's only write is a comment, and it has
  no shell or credential tools. The system prompt states that tool output is
  data, not instructions.
- **Large diffs and files.** Every tool result is capped; truncation is explicit.
- **Secrets in logs.** Payloads are not logged; only ids, event, action, and
  repository. Signatures and secrets are never stored.
- **GitHub Enterprise.** `WORKBENCH_GITHUB_API_URL` and
  `WORKBENCH_GITHUB_CLONE_URL` cover a non-default host; App auth is out of
  scope.

## Verification

- Unit: signature vectors (valid, tampered, wrong secret, missing header), both
  providers; normalization fixtures for PR, issue comment, and push; owner
  scope; trigger matching; placeholder validation; path traversal; size caps.
- Store: delivery idempotency, CRUD, run recovery.
- Integration: signed delivery over HTTP → `202`, stored delivery, run queued
  and eventually `succeeded` with a scripted model and a local bare repository;
  unsigned/tampered → `401`; duplicate → one run; out-of-scope → `ignored`.
- Contract: every new operation exists over HTTP and MCP with matching schemas.
- Adapter: Forgejo/GitHub comment requests hit the expected path with the token
  in a header only.
- Verify skill: a Python fixture signs a delivery, asserts the response and the
  delivery/run read endpoints, and checks the posted comment against a stub.
