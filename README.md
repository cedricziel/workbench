# workbench

A software factory. You describe a project; workbench generates it, builds it,
and deploys it through one standard pipeline. Every project owns a git
repository and a stable URL, and every request is an **attempt** recorded as a
commit in that project's history.

Clients talk to it through a conversational console, an HTTP API, or an MCP
server. This is a walking skeleton: it runs end to end with local adapters, and
the adapter traits are where real infrastructure plugs in. See
[docs/architecture.md](docs/architecture.md).

## Quick start

```sh
cd ui && pnpm install && pnpm build && cd ..
cargo run -p workbench-server -- serve
# -> http://127.0.0.1:8787
```

The console needs a model to hold a conversation; set
`WORKBENCH_MODEL_BASE_URL`, `WORKBENCH_MODEL`, and `WORKBENCH_MODEL_API_KEY`
(see [Configuration](#configuration)). Without them the console still loads,
but `/api/chat` returns `503` and the HTTP/MCP surfaces keep working. Without a
built UI, `/` serves a placeholder with the build command above.

Authentication is off by default for local use. Set `WORKBENCH_AUTH=oidc` with
an issuer, client credentials, and a redirect URL to protect the console, API,
MCP, and deployed apps behind Kanidm or any OIDC provider. See
[Authentication](#authentication).

Or run the container, which builds the UI during the image build:

```sh
docker build -t workbench .
docker run --rm -p 8787:8787 -v workbench-data:/data workbench
```

Create an organization, create a project under it, then submit an attempt:

```sh
ORG=$(curl -sS -X POST http://127.0.0.1:8787/api/orgs \
  -H 'content-type: application/json' \
  -d '{"name":"Acme"}')
ORG_ID=$(printf '%s' "$ORG" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
PROJECT=$(curl -sS -X POST "http://127.0.0.1:8787/api/orgs/$ORG_ID/projects" \
  -H 'content-type: application/json' \
  -d '{"name":"Coffee Shop"}')
echo "$PROJECT"

PROJECT_ID=$(printf '%s' "$PROJECT" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
ATTEMPT=$(curl -sS -X POST "http://127.0.0.1:8787/api/projects/$PROJECT_ID/attempts" \
  -H 'content-type: application/json' \
  -d '{"prompt":"a landing page for a coffee shop"}')
ATTEMPT_ID=$(printf '%s' "$ATTEMPT" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
```

Poll the attempt until its `stage` is `deployed`, then open
the app URL returned in the project response (for this example,
`/apps/acme/coffee-shop/`):

```sh
curl -sS "http://127.0.0.1:8787/api/attempts/$ATTEMPT_ID"
```

Each project belongs to an organization. Its slug is unique within that org,
and its app URL includes both slugs. Rename with `PATCH /api/projects/<id>`;
delete with `DELETE /api/projects/<id>`, which hides the project without
erasing its data.

Without `WORKBENCH_FORGEJO_HOST`, repositories are bare git repositories under
`$WORKBENCH_DATA_DIR/repos/`, so development and tests need no credentials.

A project can also attach a repository that already exists instead of
provisioning one: `POST /api/orgs/<org-id>/projects` with `repository_url`. The active adapter
validates the URL — the configured forge host, or an absolute local path when no
forge is configured — and the project records `repository_origin: "attached"`.
Attempts never write the repository's default branch; each pushes `attempt/<id>`
for a person to review and merge. A repository workbench provisions starts with
its default branch (`main`), which no attempt moves.
Attaching never creates or deletes the repository, and deleting the project
leaves the repository in place.

A thread scoped to a project can open a code workspace: `POST /api/workspaces`
with its `thread_id` checks the repository out under
`$WORKBENCH_DATA_DIR/worktrees/ws-<id>/`. The workspace tools list, read, write,
delete, and diff files inside that checkout, run bounded `fmt`, `clippy`, and
`test` checks, and publish a `workbench/ws-*` branch as a pull request. Paths
stay inside the checkout and a publish never pushes `main` or deploys.
Workspaces never create attempts or deployments.

### MCP

Run `workbench mcp` as an MCP stdio server. Example client entry:

```json
{
  "mcpServers": {
    "workbench": {
      "command": "/absolute/path/to/workbench",
      "args": ["mcp"],
      "env": { "WORKBENCH_DATA_DIR": "/absolute/path/to/data" }
    }
  }
}
```

The server speaks MCP revision `2026-07-28` only. Call `server/discover` first;
every request then carries its protocol version and client capabilities in
`params._meta`. Tools are generated from the operation registry:
`get_health`, project CRUD, attempts, the board, code workspaces
(`open_workspace`, file tools, checks, and `publish_workspace`),
agent/skill/trigger management, skill file reads (`read_skill_file`), delivery
and run reads, and the `wait_for_attempt` helper. `submit_attempt`
requires a `project_id` and a non-empty `prompt`. `get_project` accepts a UUID
or a slug. Renaming changes only the display name; deleting is a soft delete
that hides the project and its app URL while keeping its records, repository,
and deployments.

`/.well-known/oauth-protected-resource` is public and always returns `404`: the server does not publish RFC 9728 metadata, and MCP `401` responses carry a plain `WWW-Authenticate: Bearer`.

`GET /mcp/server-card` publishes a Server Card (and `/.well-known/ai-catalog.json` an AI Catalog entry) so clients can discover the endpoint, protocol version, and repository before connecting.

When a client declares the `io.modelcontextprotocol/tasks` extension, `submit_attempt` and `start_work_item` return a task handle instead of blocking; poll it with `tasks/get` and cancel with `tasks/cancel`. `wait_for_attempt` stays for clients without the extension.

Four prompts encode the factory's workflows: `ship_feature`, `fix_failed_attempt`, `triage_board`, and `review_deployment`. Each names the built-in skill to load for that workflow.

Factory state is also exposed as MCP resources: `workbench://orgs`, org-scoped projects, boards and attempts, attempts and their logs, deliveries, agents, triggers, and runs. Templates describe the parameterized URIs, and unknown resources return `-32602`.

The server also implements the Skills extension (`io.modelcontextprotocol/skills`). `skills/list` returns six built-in skills (`workbench-factory`, `shipping-attempts`, `working-the-board`, `changing-code`, `diagnosing-failures`, and `event-agents`) followed by stored skills, each at `skill://<name>/SKILL.md` with a manifest of file digests and sizes. Read a file with `resources/read` and browse a skill with `resources/directory/read`. The `instructions` that `server/discover` returns are the `workbench-factory` skill plus an index of the others, the same text the console operator starts from. Clients without the extension load skills with the `get_skill` and `read_skill_file` tools. Built-in skills are read-only.

The HTTP API is described by OpenAPI 3.1 at `GET /openapi.json`. The MCP tool
inventory and that document are generated from one operation registry in
`workbench-core::api`, so a new project or attempt operation is published to
both surfaces. Each tool carries a title, safety annotations, a self-contained
`outputSchema`, and the exact value in `structuredContent` (arrays stay arrays).

The same toolset is served over Streamable HTTP at `POST /mcp`, so remote agents
can use `http://<host>:8787/mcp` instead of spawning the binary. The endpoint is
stateless and requires `MCP-Protocol-Version`, `Mcp-Method`, and, for tool
calls, `Mcp-Name`. When authentication is enabled it accepts the browser session
or a bearer token; without auth it is open like the rest of the local surfaces.

## Console

`/` is a console shell with `Overview`, `Board`, and `Chat` destinations next to
an organization switcher and project sidebar. The sidebar lists the selected
organization's live projects and lets you create, select, rename, and delete
them. The selected organization and project are remembered in the browser;
switching organizations clears the project selection.

Overview summarizes every live project's board: stage counts, items currently
running, items needing attention, and the deployment link. Board shows a
project's configurable stages as columns, lets you create and drag cards, and
opens a side panel with attempt history and logs. A new project starts with
`Backlog`, `In progress`, and `Done`; dropping a card into `In progress` starts
an attempt, success moves it to `Done`, and failure retries in place up to the
stage's budget.

Chat is the assistant-ui thread. The browser sends messages to `POST /api/chat`;
a server-side model tool loop calls the MCP tools and streams text, tool calls,
and build progress back. Threads are stored, optionally scoped to a project, and write tools ask for
approval in the chat before they run.

Do not expose the console publicly without auth: it spends model tokens and can
start builds.

## Authentication

Authentication is disabled unless `WORKBENCH_AUTH=oidc`. When enabled, every
HTTP route except `GET /api/health`, the `/auth/*` login routes, and the
[browser telemetry relay](#telemetry) requires a credential:

- **Browser** — OIDC authorization code with PKCE. `/auth/login` redirects to
  the provider, `/auth/callback` validates the state and ID token and sets an
  `HttpOnly`, `SameSite=Lax` session cookie. Sessions are stored in SQLite and
  survive restarts. `/auth/logout` deletes the session and, when the provider
  advertises an end-session endpoint, logs out of the provider too.
- **API, CI, MCP** — `Authorization: Bearer <token>` using per-user tokens
  stored hashed in Postgres. They never create a session cookie.

The provider is selected in the composition root and discovered from its
issuer, so Kanidm, Keycloak, Authentik, or a hosted provider all work by
configuration. There is no Kanidm-specific code. Every project belongs to an
organization and its URL is `/apps/<org-slug>/<project-slug>/`. A signed-in
person can create an organization and becomes its owner. Members can read the
organization and work on its projects; admins can also invite or remove
members, rename the organization, and manage its projects; owners can grant
roles, transfer ownership, and delete the organization. Non-members receive
`404` for organization, project, and app resources.

After enabling OIDC, sign in once and create an API token for CI or MCP clients
with `POST /api/tokens`, then store the returned value as a CI secret. This one-time
token bootstrap replaces the removed
`WORKBENCH_AUTH_API_TOKENS` environment variable. Token values are shown only
when created; create a replacement token if the value is lost.

Worker credentials are managed by an OIDC group. Set
`WORKBENCH_OPERATOR_GROUP` to the group name in the ID token's `groups` claim.
Surrounding whitespace is trimmed. An empty value fails startup. If auth is
disabled, the worker-management routes return `404`. Removing a person from the
group takes effect when their session expires. If the variable is unset, no
identity can manage workers.

An operator creates a worker with `POST /api/operators/workers` and issues its
token with `POST /api/operators/workers/{worker_id}/tokens`. Store the returned
`value` in that worker's secret store. The server returns it once.
`GET /api/operators/workers` lists worker and token metadata.
`DELETE /api/operators/workers/{worker_id}/tokens/{token_id}` revokes a token.
Person API tokens do not grant operator access.

See [the worker API contract](docs/worker-api.md) for lease, report, artifact
metadata, and release payloads.

With no auth configured, `/` and the API stay open for local development and
tests. Health checks use `/api/health`, which is always public. It also reports the build `version`, `commit`, and `built_at`.

Kanidm setup for the deployed instance is in
[docs/deployment.md](docs/deployment.md#4-authentication-with-kanidm).

## Webhooks

Webhook ingress is opt-in per source-control provider:

- **Forgejo** — set `WORKBENCH_FORGEJO_WEBHOOK_SECRET` and point the repository
  or organization hook at `/webhooks/forgejo`. The existing
  `WORKBENCH_FORGEJO_HOST`, `WORKBENCH_FORGEJO_OWNER`, and
  `WORKBENCH_FORGEJO_TOKEN` settings are required.
- **GitHub** — set `WORKBENCH_GITHUB_WEBHOOK_SECRET`, `WORKBENCH_GITHUB_OWNER`,
  and `WORKBENCH_GITHUB_TOKEN`, and point the hook at `/webhooks/github`.

Deliveries are authenticated with an HMAC-SHA256 signature over the raw body
(`X-Forgejo-Signature`/`X-Gitea-Signature`, or `X-Hub-Signature-256`), capped at
1 MiB, and accepted only for the configured owner. Every accepted delivery is
stored idempotently by provider delivery id and readable at
`GET /api/deliveries` and `GET /api/deliveries/:id`; the same reads are MCP
tools. A delivery that matches no trigger, or comes from outside the owner
scope, is stored as `ignored` with a reason. Unconfigured providers return
`404`.

To react to an event, define a skill, an agent, and a trigger through the API or
MCP (there is no console page yet):

- `POST /api/skills` with `{ name, description, body }`.
- `POST /api/agents` with `{ name, description, system_prompt, tools, skills,
max_turns? }`. Tools are limited to `list_files`, `read_file`, `search`,
  `git_diff`, and `post_comment`.
- `POST /api/triggers` with `{ name, agent, provider, event, actions?,
repositories?, prompt, enabled? }`. The prompt may use `{{full_name}}`,
  `{{number}}`, `{{actor}}`, and the other documented placeholders.

A matching event checks out the pull request head or pushed ref, runs the agent
with the listed skills, and stores the run at `GET /api/runs/:id`. The only
write is a comment on the triggering issue or pull request. Runs are FIFO per
agent and bounded by `WORKBENCH_RUN_TIMEOUT`. Definition CRUD and delivery/run
reads are also MCP tools.

Webhook routes are public in the auth middleware because the signature is the
credential. A session cookie or bearer token does not substitute for it.

## Product discovery

Project conversations maintain product discovery with three MCP tools:
`get_discovery` reads the project's roster, stories, jobs, and revision status;
`search_personas` finds personas in the organization's library; and
`write_discovery` applies a batch of changes to the working set. The chat
approval prompt applies to the write call. A person approves the resulting
working set in the console; there is no MCP approval tool. Approval uses
`POST /api/projects/<project-id>/discovery/revisions` and records an approved
revision. HTTP clients can apply batches with `write_discovery_batch` at
`POST /api/projects/<project-id>/discovery/operations`.

## Workflow gates

Organizations start with `spec`, `preview`, `operator-review`, and `promote`
disabled. Owners and admins can update organization settings with
`PATCH /api/orgs/:org_id/workflow-policy`; each gate value has `enabled` and
`locked` booleans. Any member can set an unlocked project override with
`PATCH /api/projects/:id/workflow-gates`. Send `true` or `false` to set an
override, or `null` to inherit the organization value. An organization lock
always wins over a project override. The matching `GET` routes return the
policy and effective values.

Enabled gates pause attempts in order: `spec`, `preview`, `operator-review`,
then `promote`. The attempt stages are `awaiting_spec`, `awaiting_preview`,
`awaiting_operator_review`, and `awaiting_promote`. Each gate appears as a
`direction` decision in the organization inbox with `proceed` and `stop`
options. Any member can answer member-audience gates. Only owners and admins
can answer `operator-review` decisions. Use the existing route:
`POST /api/orgs/:org_id/decisions/:decision_id/answer` with
`{"answer":"proceed"}` or `{"answer":"stop"}`. `proceed` resumes from the
saved checkpoint; `stop` ends the attempt as `failed`.

Gate waits and checkpoints survive a restart. Answers resume completed work
without repeating generation, build, or staging. An attempt interrupted during
active work still fails during recovery. The `preview` gate reviews a staged
candidate before activation, but has no preview URL or separate runtime yet. A
preview URL is planned with `oci-build-and-deploy`.

MCP clients can read effective settings with `get_workflow_gates`, passing
`project_id`. Policy updates and decision answers are HTTP-only.

## Configuration

`WORKBENCH_REGISTRY_URL`, `WORKBENCH_REGISTRY_USERNAME`, and
`WORKBENCH_REGISTRY_TOKEN` are not wired into factory startup until task group
7. `WORKBENCH_REGISTRY_INTEGRATION_TESTS` is read by the ignored integration
test.

| Variable                                       | Default                       | Purpose                                                                                                                                            |
| ---------------------------------------------- | ----------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| `WORKBENCH_ADDR`                               | `127.0.0.1:8787`              | HTTP bind address (`serve`).                                                                                                                       |
| `WORKBENCH_DATABASE_URL`                       | —                             | Postgres URL holding projects, attempts, threads, work items, deliveries, agents, triggers, and runs. Required.                                    |
| `WORKBENCH_MANAGED_SERVICES_POSTGRES_ADMIN_URL` | unset                         | Dedicated superuser Postgres URL for generated-app databases; also requires the encryption key below. Never logged. |
| `WORKBENCH_DATA_DIR`                           | `.workbench`                  | Repositories, worktrees, builds, deployments, and worker archives; no database.                                                                    |
| `WORKBENCH_ARTIFACT_MAX_BYTES`                 | `536870912`                   | Maximum compressed archive upload and expanded archive size, in bytes.                                                                             |
| `WORKBENCH_ARTIFACT_RETENTION_DAYS`            | `30`                          | Days to keep artifacts after an attempt reaches `deployed` or `failed`. Active and gate-waiting attempts keep their artifacts.                    |
| `WORKBENCH_CUSTOMER_LINK_SECRET`               | unset                         | HMAC key for customer sheet links; at least 32 bytes. When unset, link issuance and replacement return `503`. The key is never logged or returned. |
| `WORKBENCH_SECRET_ENCRYPTION_KEY`         | unset                         | Standard base64 encoding of exactly 32 random bytes. Required when managed services or stored secrets are enabled; never logged. Key rotation is not supported in v1. |
| `WORKBENCH_MAX_PERSONAS_PER_ORG`               | `50`                          | Maximum number of live personas in one org.                                                                                                        |
| `WORKBENCH_MAX_STORIES_PER_PROJECT`            | `100`                         | Maximum number of live stories in one project.                                                                                                     |
| `WORKBENCH_MAX_JOBS_PER_PROJECT`               | `40`                          | Maximum number of live jobs in one project.                                                                                                        |

| `WORKBENCH_FACTORY_REPOSITORY`                 | unset                         | `owner/repo` or URL of the repository workbench is built from; attaching it is refused. Unset refuses nothing.                                     |
| `WORKBENCH_FORGEJO_HOST`                       | unset                         | Forgejo base URL reachable for API and git; unset selects local bare repositories.                                                                 |
| `WORKBENCH_FORGEJO_PUBLIC_HOST`                | unset                         | Public Forgejo base URL shown to clients as the repository link; presentation only, never used for git or API.                                     |
| `WORKBENCH_FORGEJO_OWNER`                      | —                             | Organization that owns generated repositories; it must already exist. Required with host.                                                          |
| `WORKBENCH_FORGEJO_REPO_PREFIX`                | `workbench-`                  | Repository name prefix; the final name is `<prefix><slug>`.                                                                                        |
| `WORKBENCH_FORGEJO_TOKEN`                      | —                             | Forgejo API and push token. Required with host; never logged.                                                                                      |
| `WORKBENCH_REGISTRY_URL`                       | —                             | OCI registry base URL used by the Forgejo registry adapter, such as `https://forgejo.example`.                                                     |
| `WORKBENCH_REGISTRY_USERNAME`                  | —                             | Control-plane username for registry authentication. Required with registry URL and token.                                                          |
| `WORKBENCH_REGISTRY_TOKEN`                     | —                             | Control-plane OCI registry credential; never sent to builders or included in errors.                                                               |
| `WORKBENCH_REGISTRY_INTEGRATION_TESTS`         | unset                         | Set to `1` to opt in to the real Forgejo registry round-trip test.                                                                                 |
| `WORKBENCH_FORGEJO_WEBHOOK_SECRET`             | unset                         | Enables `/webhooks/forgejo`; requires the Forgejo host, owner, and token. Never logged.                                                            |
| `WORKBENCH_GITHUB_WEBHOOK_SECRET`              | unset                         | Enables `/webhooks/github`; requires `WORKBENCH_GITHUB_OWNER` and `WORKBENCH_GITHUB_TOKEN`.                                                        |
| `WORKBENCH_GITHUB_OWNER`                       | —                             | GitHub owner or organization whose deliveries are accepted.                                                                                        |
| `WORKBENCH_GITHUB_TOKEN`                       | —                             | GitHub API and clone token; never logged.                                                                                                          |
| `WORKBENCH_GITHUB_API_URL`                     | `https://api.github.com`      | GitHub API base URL, for GitHub Enterprise.                                                                                                        |
| `WORKBENCH_GITHUB_CLONE_URL`                   | `https://github.com`          | GitHub clone base URL, for GitHub Enterprise.                                                                                                      |
| `WORKBENCH_RUN_TIMEOUT`                        | `600`                         | Wall-clock budget for one event-agent run, in seconds.                                                                                             |
| `WORKBENCH_MODEL_BASE_URL`                     | unset                         | OpenAI-compatible base URL, e.g. `https://ai.example.com/v1`.                                                                                      |
| `WORKBENCH_MODEL`                              | —                             | Model ID that supports tool calling.                                                                                                               |
| `WORKBENCH_MODEL_API_KEY`                      | —                             | Model API key; kept server-side and never logged.                                                                                                  |
| `WORKBENCH_MODEL_TIMEOUT`                      | `60`                          | Model request timeout in seconds.                                                                                                                  |
| `WORKBENCH_MODEL_MAX_TOKENS_PER_ATTEMPT`       | unset                         | Maximum reserved input and output tokens for one attempt.                                                                                          |
| `WORKBENCH_MODEL_MAX_TOKENS_PER_PROJECT_MONTH` | unset                         | Maximum input and output tokens plus active reservations for one project in a UTC month.                                                           |
| `WORKBENCH_MODEL_MAX_TOKENS_PER_ORG_MONTH`     | unset                         | Maximum input and output tokens plus active reservations for one org in a UTC month.                                                               |
| `WORKBENCH_MODEL_GATEWAY_ENABLED`              | `false`                       | Enables `POST /model-gateway/v1/chat/completions`; gateway settings and all three budget ceilings then become required.                            |
| `WORKBENCH_MODEL_GATEWAY_PROVIDER`             | —                             | Operator label for the single upstream provider; no provider is selected by default.                                                               |
| `WORKBENCH_MODEL_GATEWAY_MODEL`                | —                             | Fixed model ID forwarded upstream; no model is selected by default.                                                                                |
| `WORKBENCH_MODEL_GATEWAY_BASE_URL`             | —                             | Absolute HTTP(S) OpenAI-compatible base URL, such as `https://api.example.com/v1`.                                                                 |
| `WORKBENCH_MODEL_GATEWAY_API_KEY`              | —                             | Upstream credential; held by the gateway and never returned or logged.                                                                             |
| `WORKBENCH_MODEL_GATEWAY_SIGNING_SECRET`       | —                             | HMAC key for attempt credentials; at least 32 bytes, held by the factory and never returned or logged.                                             |
| `WORKBENCH_MODEL_GATEWAY_TIMEOUT_SECS`         | `300`                         | Maximum duration of one upstream gateway request, in seconds.                                                                                      |
| `WORKBENCH_CODING_AGENT_MODE`                  | `template`                    | `template` or `sandboxed`; sandboxed mode requires gateway, Docker, runtime, image, network, and egress settings.                                  |
| `WORKBENCH_DOCKER_API_URL`                     | unset                         | Docker API endpoint for coding-agent sandboxes. Required when sandboxed generation is enabled.                                                     |
| `WORKBENCH_SANDBOX_RUNTIME`                    | unset                         | Docker runtime name, normally `runsc`. Production requires `runsc`.                                                                                |
| `WORKBENCH_SANDBOX_MODE`                       | `production`                  | `production`, `development`, or `test`. Only development and test modes permit `runc`.                                                             |
| `WORKBENCH_SANDBOX_IMAGE`                      | unset                         | Digest-pinned opencode image used for sandbox sessions.                                                                                            |
| `WORKBENCH_SANDBOX_NETWORK`                    | unset                         | Pre-created dedicated Docker network attached to each sandbox.                                                                                     |
| `WORKBENCH_SANDBOX_ALLOWED_DESTINATIONS`       | unset                         | Comma-separated gateway and Forge hosts allowed by the Docker host's egress policy.                                                                |
| `WORKBENCH_INSTANCE_ID`                        | random per process            | Optional unique factory instance label. An explicitly empty value fails startup.                                                                   |
| `WORKBENCH_AUTH`                               | `disabled`                    | `disabled` or `oidc`. Any other auth variable requires `oidc`.                                                                                     |
| `WORKBENCH_AUTH_ISSUER`                        | —                             | OIDC issuer, e.g. `https://idm.example.com/oauth2/openid/workbench`. Do not append the discovery path.                                             |
| `WORKBENCH_AUTH_CLIENT_ID`                     | —                             | OIDC client id.                                                                                                                                    |
| `WORKBENCH_AUTH_CLIENT_SECRET`                 | —                             | OIDC client secret; kept server-side and never logged.                                                                                             |
| `WORKBENCH_AUTH_REDIRECT_URL`                  | —                             | Callback URL registered with the provider, e.g. `https://workbench.example.com/auth/callback`.                                                     |
| `WORKBENCH_AUTH_POST_LOGOUT_REDIRECT_URL`      | —                             | Optional post-logout URL registered with the provider.                                                                                             |
| `WORKBENCH_AUTH_SCOPES`                        | `openid profile email groups` | Space- or comma-separated scopes.                                                                                                                  |
| `WORKBENCH_AUTH_SESSION_TTL`                   | `28800`                       | Session lifetime in seconds.                                                                                                                       |
| `WORKBENCH_AUTH_COOKIE_SECURE`                 | `true`                        | Set `false` only for plain-HTTP development; production must keep `Secure`.                                                                        |
| `WORKBENCH_OPERATOR_GROUP`                     | unset                         | OIDC `groups` claim allowed to manage workers. Unset disables worker management.                                                                   |
| `OTEL_EXPORTER_OTLP_ENDPOINT`                  | unset                         | OTLP/HTTP base URL. Setting it turns telemetry on; `/v1/traces`, `/v1/logs`, `/v1/metrics` are appended.                                           |
| `OTEL_EXPORTER_OTLP_PROTOCOL`                  | `http/protobuf`               | `http/protobuf` or `http/json`. `grpc` and anything else fail startup.                                                                             |
| `OTEL_EXPORTER_OTLP_HEADERS`                   | unset                         | `key=value` pairs, comma-separated, percent-decoded, e.g. `authorization=Bearer%20token`.                                                          |
| `OTEL_{TRACES,LOGS,METRICS}_EXPORTER`          | `otlp`                        | `otlp` or `none`, per signal. Any other value fails startup.                                                                                       |
| `OTEL_SDK_DISABLED`                            | `false`                       | `true` turns every signal off even when an endpoint is set.                                                                                        |
| `OTEL_SERVICE_NAME`                            | `workbench`                   | `service.name`; falls back to `service.name` in `OTEL_RESOURCE_ATTRIBUTES`.                                                                        |
| `OTEL_RESOURCE_ATTRIBUTES`                     | unset                         | Extra resource attributes as `key=value` pairs. `service.version` is the crate version.                                                            |
| `RUST_LOG`                                     | `info`                        | Log filter for stderr and exported logs and spans.                                                                                                 |

Worker source and build archives live under
`$WORKBENCH_DATA_DIR/artifacts/<attempt-id>/<sha256>.tar.gz`. The archive byte
limit applies independently to the compressed upload and its expanded tar
contents. The control plane checks for expired terminal attempts at startup
and hourly; active attempts and attempts waiting at a workflow gate keep their
archives regardless of age.

When `WORKBENCH_MODEL_GATEWAY_ENABLED=true` while
`WORKBENCH_CODING_AGENT_MODE=template` (the default), the template agent makes
no gateway calls and receives no gateway credentials. Token ceilings reserve
budget at queue admission only in `sandboxed` mode; template mode ignores them.

The Forgejo registry adapter accepts its URL, username, and token from the
control plane, but factory startup does not wire those settings until task
group 7. Its integration test is ignored by default with a message that names
the required settings. Run it with
`WORKBENCH_REGISTRY_INTEGRATION_TESTS=1`, all three registry settings, and
`cargo test -p workbench-adapters --test forgejo_registry_integration -- --ignored`.
If the opt-in flag or credentials are missing, it prints a skip reason and
returns without contacting a registry.

### Sandboxed coding agent and gateway settings

The following settings control the sandbox and coding-agent model gateway.
Unset token ceilings mean unlimited usage. The gateway requires all three
ceilings when enabled.

| Variable | Default | Required when |
| --- | --- | --- |
| `WORKBENCH_MODEL_MAX_TOKENS_PER_ATTEMPT` | unset | Gateway enabled. |
| `WORKBENCH_MODEL_MAX_TOKENS_PER_PROJECT_MONTH` | unset | Gateway enabled. |
| `WORKBENCH_MODEL_MAX_TOKENS_PER_ORG_MONTH` | unset | Gateway enabled. |
| `WORKBENCH_MODEL_GATEWAY_ENABLED` | `false` | Must be `true` for sandboxed generation. |
| `WORKBENCH_MODEL_GATEWAY_PROVIDER` | unset | Gateway enabled. No provider default exists. |
| `WORKBENCH_MODEL_GATEWAY_MODEL` | unset | Gateway enabled. No model default exists. |
| `WORKBENCH_MODEL_GATEWAY_BASE_URL` | unset | Gateway enabled. |
| `WORKBENCH_MODEL_GATEWAY_API_KEY` | unset | Gateway enabled. |
| `WORKBENCH_MODEL_GATEWAY_SIGNING_SECRET` | unset | Gateway enabled. Must contain at least 32 bytes. |
| `WORKBENCH_MODEL_GATEWAY_TIMEOUT_SECS` | `300` | Never. It is optional. |
| `WORKBENCH_MODEL_GATEWAY_AGENT_URL` | unset | Sandboxed generation enabled. |
| `WORKBENCH_CODING_AGENT_MODE` | `template` | Never. Set to `sandboxed` to select the Docker agent. |
| `WORKBENCH_DOCKER_API_URL` | unset | Sandboxed generation enabled. |
| `WORKBENCH_SANDBOX_RUNTIME` | unset | Sandboxed generation enabled. Use `runsc` in production. |
| `WORKBENCH_SANDBOX_MODE` | `production` | Never. Only `development` and `test` permit `runc`. |
| `WORKBENCH_SANDBOX_IMAGE` | unset | Sandboxed generation enabled. Use a digest-pinned image. |
| `WORKBENCH_SANDBOX_NETWORK` | unset | Sandboxed generation enabled. It must name a pre-created dedicated network. |
| `WORKBENCH_SANDBOX_ALLOWED_DESTINATIONS` | unset | Sandboxed generation enabled. List gateway and Forge hosts for host egress rules. |
| `WORKBENCH_INSTANCE_ID` | random per process | Never. An explicitly empty value fails startup. Set a stable unique value per factory instance to reap its running containers after restart. |
| `WORKBENCH_DOCKER_INTEGRATION` | unset | Set to `1` when running the opt-in Docker and `runsc` integration test. |

Sandboxed generation also requires the gateway enabled and configured, all three
token ceilings, `WORKBENCH_MODEL_GATEWAY_AGENT_URL`, and every sandbox setting
above except `WORKBENCH_SANDBOX_MODE`. Startup reports missing settings.

The three `WORKBENCH_MODEL_*` credentials must be set together or not at all. With
no model configured, the console still loads but `POST /api/chat` returns `503`.
The model must implement OpenAI-compatible chat completions with tool calls.

Customer sheets require `WORKBENCH_CUSTOMER_LINK_SECRET`. The secret must contain
at least 32 bytes. When it is unset, the server still starts, but sheet link
issuance and replacement are disabled. The secret signs scoped links and stays
server-side. Only create and replacement responses return the raw token. Logs,
traces, other API responses, and stored link records contain no raw token.

Customer links allow at most 60 requests per link in a rolling hour. CSV intake
accepts up to 2 MiB, 10,000 data rows, and 128 columns. Header names must contain
1 to 100 bytes and remain unique after normalization. Intake checks the header
against the project's required fields and files one `data-gap` decision for
each missing field. It retains only the CSV digest, header, row count, and gap
details. It never stores file bytes or data rows. Without a configured
translation adapter, customer text passes through unchanged and is labeled
`en`.

The gateway is disabled unless `WORKBENCH_MODEL_GATEWAY_ENABLED=true`. When it
is enabled, startup requires the provider, model, base URL, upstream key,
signing secret, and all three `WORKBENCH_MODEL_MAX_TOKENS_*` ceilings above;
all missing settings are listed in one startup error. There is no default
provider or model. The route accepts an HMAC attempt credential with a
660-second maximum lifetime. The sandbox wall-clock limit is 600 seconds, with
a 60-second margin for credential startup. The gateway rejects the credential
as soon as its attempt leaves `Generating`, which revokes it before
expiration. It caps request bodies at 1 MiB and rejects streaming. Upstream
calls time out after 300 seconds by default; set
`WORKBENCH_MODEL_GATEWAY_TIMEOUT_SECS` to change that limit. Before dispatch,
it estimates input tokens as the ceiling of the
serialized request JSON byte length divided by three, then reserves that
estimate plus the requested maximum output tokens. This estimate is a budget
guard, not provider-reported usage; completed responses use the provider's
reported counts. Dispatched calls that fail before usage is available record
the full reservation as estimated input usage, marked by the `estimated`
column, keeping monthly totals intact.

Model usage is stored in `model_usage` with the org, project, attempt, provider,
model, request id, estimated flag, input and output token counts, event time,
and UTC month.
`model_reservations` stores each attempt's ceiling, recorded use, remaining
reservation, overrun, and release time. The UTC month starts at midnight on
the first calendar day of the attempt's creation time. Provider usage is
charged to that reservation month even when a response arrives in a later
month. An unset budget ceiling is unlimited.
In `sandboxed` mode, whenever
`WORKBENCH_MODEL_MAX_TOKENS_PER_ATTEMPT` is set, queue admission reserves that
amount before it creates the attempt. Set the attempt ceiling when either
monthly ceiling is set; queue admission reserves that amount against both
configured monthly ceilings too.

The sandbox adapter reads these settings when sandboxed generation is selected.
It uses a 600-second wall-clock limit. Attempt credentials last 660 seconds,
including a 60-second startup margin, and the gateway revokes them when the
attempt leaves `Generating`. At startup, the adapter removes running containers
labelled `workbench.sandbox=true` and carrying the current `workbench.instance`
label. It also removes all exited sandbox containers, regardless of instance
label; the bounded `sleep` entrypoint exits when a sandbox reaches its lifetime
limit. The default instance id is random per process. Set a stable unique id to
reap that instance's still-running containers immediately after restart. An
empty `WORKBENCH_INSTANCE_ID` fails startup. Give every factory instance a
different id before sharing a Docker host. Configure the dedicated Linux Docker
host and its network firewall as described in the
[sandbox deployment guide](docs/deployment.md#deploying-sandbox-workers).
Docker network membership alone does not restrict destination hosts.

Generate a bearer token with `openssl rand -hex 32` and register it as
`name=<token>`. Rotate by replacing the entry and restarting. The token is
compared in constant time and never appears in logs or responses.

`WORKBENCH_DATABASE_URL` is required; serving without a database fails at
startup. For local development:

```sh
docker run -d --name workbench-db -p 5432:5432 \
  -e POSTGRES_USER=workbench -e POSTGRES_PASSWORD=workbench \
  -e POSTGRES_DB=workbench postgres:17-alpine
export WORKBENCH_DATABASE_URL=postgres://workbench:workbench@127.0.0.1:5432/workbench
```

Setting `WORKBENCH_FORGEJO_HOST` without an organization or token fails startup
rather than silently falling back to local repositories. Repositories are
created as `https://<host>/<organization>/<prefix><slug>`, so generated projects
are segregated from personal namespaces and the organization must exist before
the first project is created.

## Telemetry

Telemetry is off until you set an OTLP endpoint. Workbench then exports
traces, logs, and metrics over OTLP/HTTP:

```sh
export OTEL_EXPORTER_OTLP_ENDPOINT=https://collector.example.com:4318
export OTEL_EXPORTER_OTLP_HEADERS='authorization=Bearer%20token'
export OTEL_SERVICE_NAME=workbench
```

To send one signal elsewhere, set `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT`,
`OTEL_EXPORTER_OTLP_LOGS_ENDPOINT`, or `OTEL_EXPORTER_OTLP_METRICS_ENDPOINT`.
A signal endpoint is used as given, with no path appended. Each signal also
accepts its own `_PROTOCOL` and `_HEADERS` variable, and the signal-specific
headers replace the generic ones. Other `OTEL_*` variables, such as timeouts,
compression, `OTEL_TRACES_SAMPLER`, and batch or metric export intervals, apply
as the Rust OpenTelemetry SDK reads them. Workbench flushes on a normal exit; a
kill can lose up to one batch interval of data. See
[Telemetry](docs/architecture.md#telemetry) for the spans and metrics.

When traces or logs are exported, the console page also carries the settings
for browser telemetry in a `workbench-telemetry` JSON script element. The
browser never sees the collector endpoint or its headers. It posts to
`POST /otlp/v1/traces` and `POST /otlp/v1/logs`, and the server forwards each
body to that signal's collector endpoint with the server's export headers. A
signal that is not exported returns `404`; a Content-Type other than
`application/json` or `application/x-protobuf` returns `415`; a body over
1 MiB returns `413`; an unreachable or slow (10 s) collector returns `502`.
Otherwise the collector's status and body come back unchanged.

The console reads that element before its first render. With traces or logs on,
it loads the OpenTelemetry browser SDK (a separate chunk, about 35 kB gzip) and
waits for it to start, so the initial requests are traced. With no element, the
chunk is never downloaded. If the SDK fails to start, the console logs a
warning and renders anyway. The SDK records fetch requests, document load,
navigation (including route changes), unhandled errors, clicks, and web vitals.
Fetch requests to the console origin carry a W3C `traceparent` header, so a
browser span and the server's request span share one trace. Cross-origin
requests do not, and `/otlp/` requests are not traced. Resource attributes are
`service.name` (the backend name plus `-ui`, default `workbench-ui`),
`service.version`, and `OTEL_RESOURCE_ATTRIBUTES` without `service.name`. The
browser SDK has no metrics support, so browser metrics are not exported.

With `WORKBENCH_AUTH=oidc`, these two routes require a credential. The browser's
same-origin export carries the session cookie, so a signed-in console exports
without extra setup. An unauthenticated POST gets `401` with a plain
`WWW-Authenticate: Bearer`, not a redirect to a login page. Each request may
carry up to 1 MiB, and there is no rate limit.

## Deployment

Every push to `main` runs tests, builds an image, pushes it to the Forgejo
registry, and deploys the `workbench` custom app on hive (TrueNAS SCALE) over
the hive MCP server. See [docs/deployment.md](docs/deployment.md) for the
setup, secrets, and manual deploy command.

## Layout

```
crates/
  workbench-core/      domain, ports, pipeline, Postgres store
  workbench-adapters/  template agent, builder, repository, webhook, forge, workspace adapters
  workbench-server/    HTTP API + chat, MCP stdio/HTTP, binary, embedded UI assets
ui/                    Vite + React + assistant-ui console
deploy/truenas/        TrueNAS SCALE compose template
scripts/               hive MCP deploy script + mock-server test
docs/architecture.md   design, contracts, roadmap
docs/deployment.md     CI/CD to hive
openspec/              specs and planned changes
```

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 scripts/test_deploy_truenas.py
python3 scripts/test_registry_digest.py
python3 scripts/test_release_check.py
python3 scripts/test_registry_retag.py
python3 scripts/test_release_notes.py
python3 scripts/test_forgejo_release.py
```

Releases are tags; see [docs/releasing.md](docs/releasing.md).

Behavioral smoke test (server, HTTP pipeline, deployed page, MCP handshake) is
described in `.opencode/skills/verify/SKILL.md`.

Workbench has no database migration path: startup refuses stale or unversioned
application schemas with the found and expected versions; drop and recreate
the database to upgrade. `WORKBENCH_DATA_DIR` keeps only file artifacts. Tests
share one Postgres container per test binary, so `cargo test` needs Docker. To
use a running server instead, set `WORKBENCH_TEST_POSTGRES_URL` to a database
URL, for example `postgres://workbench@127.0.0.1:5432/postgres`; the role needs
`CREATEDB`.
