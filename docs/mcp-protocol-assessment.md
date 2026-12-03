# MCP protocol assessment and proposals

Status: P0–P3, P6, P7, and P9 are implemented. P4, P5, and P8 remain proposals.

The factory's MCP server is a 2024-era tools-only server. The protocol has moved
twice since then, and the current revision (`2026-07-28`) is a good match for a
durable software factory: it is stateless, it has a first-class discovery call,
long-running work is an extension with durable handles, and live factory events
map onto the Events extension. This document scans the revision, records the
gaps, and proposes a sequenced set of changes.

Protocol reference: [MCP specification 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28)
and the [extensions registry](https://modelcontextprotocol.io/extensions/overview).

## What the server speaks today

| Area                           | Current behavior                                                  | Gap                                                                                         |
| ------------------------------ | ----------------------------------------------------------------- | ------------------------------------------------------------------------------------------- |
| Version                        | Advertises `2024-11-05` from `initialize`                         | Revision is two generations old                                                             |
| Lifecycle                      | `initialize`, `notifications/initialized`, `ping`                 | Removed in 2025-03-26 and 2026-07-28 respectively                                           |
| Discovery                      | None                                                              | `server/discover` is mandatory                                                              |
| Request metadata               | None                                                              | `_meta` protocol version and client capabilities are mandatory per request                  |
| Results                        | `content` plus `structuredContent`, no `resultType`               | `resultType: "complete"` is required                                                        |
| Tool schemas                   | `inputSchema` only                                                | No `title`, `outputSchema`, or caching hints                                                |
| Annotations                    | `readOnlyHint`, `destructiveHint` (always false), `openWorldHint` | Delete tools are mislabeled non-destructive; no `idempotentHint`                            |
| Structured output              | Arrays wrapped as `{"items": [...]}`                              | `structuredContent` may be any JSON value since `2026-07-28`                                |
| Resources                      | None                                                              | No resources, templates, links, or subscriptions                                            |
| Prompts                        | None                                                              | No prompt templates or argument completion                                                  |
| Long-running work              | `wait_for_attempt` blocks up to 5 minutes                         | Tasks extension provides durable handles, polling, and cancellation                         |
| Change feed                    | Process-local SSE at `GET /api/events`                            | No MCP subscriptions or Events extension; no cursor or replay                               |
| Input requests                 | None                                                              | MRTR and elicitation are the supported pattern                                              |
| HTTP transport                 | Stateless `POST /mcp`, JSON only, no request headers              | Missing `MCP-Protocol-Version`, `Mcp-Method`, `Mcp-Name`, status mapping, and SSE responses |
| Discovery outside the protocol | None                                                              | No Server Card and no protected-resource metadata                                           |
| Auth                           | Session cookie or bearer token                                    | No RFC 9728 metadata, resource indicator, or scope challenge                                |

Two things already fit the target revision: the HTTP endpoint is stateless, and
the operation registry is the single source for HTTP and MCP. Both make the
migration smaller than it looks.

## Use the official Rust SDK

The server hand-rolls JSON-RPC today, which was reasonable for four methods on
one revision. It is not reasonable for the current surface: discovery,
per-request metadata, `resultType`, caching hints, request headers, MRTR,
subscriptions, tasks, resources, prompts, and skills each carry parsing and
validation rules that the official [`rmcp`](https://crates.io/crates/rmcp) crate
already implements and conformance-tests.

`rmcp` 3.x implements revision `2026-07-28` (and is compatible with earlier
revisions), including `server/discover`, stateless Streamable HTTP, standard
request headers, MRTR, `subscriptions/listen`, the Tasks extension
(`TaskManager`), Skills (`SkillCatalog`), and resources/prompts. It does **not**
implement the Events extension yet
([rust-sdk#1488](https://github.com/modelcontextprotocol/rust-sdk/issues/1488)),
MCP Apps, or Server Cards; those remain our code on top of its request hooks.

Adopting it is the first proposal. The factory keeps its operation registry,
its `Factory` dispatch, and its console: `Toolset` stays the domain dispatcher,
and a thin `ServerHandler` adapts it to rmcp for stdio and HTTP. That keeps the
single-registry rule and deletes the protocol plumbing that is easy to get
wrong.

## Target

Serve one era: protocol revision `2026-07-28`, no `initialize` fallback. The
repository rule is "no backwards compatibility", and supporting both eras would
double the transport, metadata, and test surface for clients that can upgrade.
Legacy clients get an error that names the supported version, which the
specification recommends for modern-only servers.

## Proposal catalogue

| #   | Change                       | Type                  | Value                                                                  | Effort | Depends on |
| --- | ---------------------------- | --------------------- | ---------------------------------------------------------------------- | ------ | ---------- |
| P0  | `mcp-protocol-2026-07-28`    | Core                  | Correct, discoverable, typed server                                    | M      | —          |
| P1  | `mcp-resources`              | Core                  | Projects, boards, attempts, and logs as addressable context            | M      | P0         |
| P2  | `mcp-prompts`                | Core                  | Reusable ship/fix/triage workflows as slash commands                   | S      | P0, P1     |
| P3  | `mcp-tasks`                  | Extension (Beta→Core) | Durable build handles instead of blocking calls                        | M      | P0         |
| P4  | `mcp-events`                 | Extension (Beta)      | Unattended agents woken by attempt and deployment events               | L      | P0         |
| P5  | `mcp-elicitation`            | Core (MRTR)           | Confirm destructive work and resolve ambiguity                         | S      | P0         |
| P6  | `mcp-server-card`            | Extension (Beta)      | Pre-connection discovery of the factory                                | S      | P0         |
| P7  | `mcp-authorization-metadata` | Core auth             | Standard client discovery of the OIDC issuer and scopes                | M      | P0         |
| P8  | `mcp-apps-board`             | Extension (Stable)    | Interactive board and attempt progress inside the chat                 | L      | P0, P1     |
| P9  | `mcp-skills`                 | Extension (Beta)      | Built-in factory skills with digest manifests, shared with the console | M      | P2         |

P0 was archived as `openspec/changes/archive/2026-12-03-mcp-protocol-2026-07-28/`.
The P1–P3, P6, P7, and P9 slices are implemented in the same surface; P4, P5,
and P8 remain proposals.

## P0 — Protocol 2026-07-28 on `rmcp` (implemented)

**What changes**

- Add `rmcp` with the `server`, stdio, and Streamable HTTP server features. One
  `ServerHandler` wraps the existing `Toolset` and is used by both transports.
- Serve only `2026-07-28`. Remove `initialize`, `notifications/initialized`, and
  `ping`. Answer `initialize` with a method-not-found error that names the
  supported revision; rmcp already restricts legacy methods when the negotiated
  set excludes them.
- `server/discover` comes from rmcp. Supply the revision list, the `tools`
  capability, server identity, instructions, and caching hints.
- Mount `StreamableHttpService` at `/mcp` with sessionless mode and JSON
  responses. rmcp validates `MCP-Protocol-Version`, `Mcp-Method`, `Mcp-Name`,
  `_meta`, and the error/status mapping. Keep the existing auth middleware and
  same-origin check in front of it.
- Add `resultType: "complete"` (rmcp constructors do this) and server identity
  `_meta` to every result.
- Rebuild `tools/list` from the registry with `title`, full annotations, an
  `outputSchema` inlined from the registry's response schema, `ttlMs`, and
  `cacheScope`. Return tools deterministically.
- Return `structuredContent` as the exact tool value, including arrays. Drop the
  `{"items": ...}` wrapper; rmcp models structured content as any JSON value.
- Update the console's tool definitions to ignore the new fields, and update
  the README, architecture notes, and the `verify` skill.

**Why this first**

Every extension below is negotiated through capabilities that only exist in this
revision, and the current annotation set mislabels every delete tool. The SDK
also removes the hand-written transport, header, and lifecycle code that the
rest of this roadmap would otherwise keep extending.

**Acceptance sketch**

- A stdio client that sends only `server/discover` gets the revision,
  capabilities, instructions, and caching hints.
- A request without `_meta` fails with `-32602`; a request with `2025-06-18`
  fails with `-32022` and lists `2026-07-28`.
- `tools/list` has one `outputSchema` per tool, no `$ref` outside the tool's own
  document, and `destructiveHint:true` for every delete tool.
- `list_projects` returns an array in `structuredContent`, not an object with
  `items`.
- `POST /mcp` without `Mcp-Method` fails with `400` and `-32020`; a correct
  request succeeds; an unknown method is `404` with `-32601`.

## P1 — Resources (implemented)

**What**

Expose factory state as resources with templates and links, and push updates
through `subscriptions/listen`.

| URI                                    | Content                      |
| -------------------------------------- | ---------------------------- |
| `workbench://projects`                 | Project list                 |
| `workbench://projects/{slug}`          | Project                      |
| `workbench://projects/{slug}/board`    | Board                        |
| `workbench://projects/{slug}/attempts` | Attempt list                 |
| `workbench://attempts/{id}`            | Attempt                      |
| `workbench://attempts/{id}/logs`       | Log lines as `text/markdown` |
| `workbench://attempts/{id}/manifest`   | `app.json`                   |

- Declare `resources` with `subscribe: true` and `listChanged: true`.
- Add a resource template per parameterized URI so clients can construct URIs
  without listing.
- Return `resource_link` content from `get_attempt`, `get_board`, and
  `create_project` so a client can follow up without a second tool call.
- Deliver `notifications/resources/updated` for board and attempt URIs on a
  `subscriptions/listen` stream. This reuses the existing event bus but scopes
  it to the URIs the client asked for.
- `resources/read` on an unknown URI is `-32602`, never an empty `contents`.
- Cache hints: `private` for per-user reads, `public` for the tool/resource
  catalog.
- Errors: a deleted project's resources are gone, not empty.

**Deferred**: binary resources (screenshots, artifacts) and directory reads.

## P2 — Prompts (implemented)

**What**

Three user-invoked prompts that encode the factory's own workflows, plus
argument completion.

- `ship_feature(project_slug?, description)` — resolve or create the project,
  submit an attempt, wait with Tasks when available, report the URL.
- `fix_failed_attempt(attempt_id)` — read the attempt and its logs, explain the
  failure, and resubmit with a corrected prompt.
- `triage_board(project_slug)` — read the board and overview, summarize what is
  running and what needs attention, recommend moves.
- `prompts/list` returns arguments and descriptions; `prompts/get` returns user
  messages that reference resource URIs instead of inlining large payloads.
- `completion/complete` for project slugs and stage names is deferred.

**Why prompts and not only tools**: prompts are user-controlled. They are the
right place for "how this factory expects work to be done" without spending
model turns rediscovering it.

## P3 — Tasks (implemented)

**What**

Advertise `io.modelcontextprotocol/tasks` and return a `CreateTaskResult`
(`resultType: "task"`) from `submit_attempt` and `start_work_item` when the
client advertised the extension.

- `taskId` is the attempt UUID. Status maps `queued`, `generating`,
  `building`, `deploying` to `working`; `deployed` to `completed` with the
  attempt JSON as the result; `failed` to `failed` with the attempt error.
- `ttlMs` is 24 hours for the handle; `pollIntervalMs` is 1000 while running
  and 5000 while queued.
- `tasks/get` reads the attempt and returns the current task state.
- `tasks/cancel` is cooperative. The proposal adds a `cancel_attempt` operation
  so a queued attempt can be marked cancelled and a running one is asked to
  stop at the next stage boundary.
- `tasks/update` is accepted and ignored until a task can reach
  `input_required` (see P5).
- `notifications/tasks` is emitted on a `subscriptions/listen` stream when the
  client requested it. Polling remains the fallback.
- Keep `wait_for_attempt` as the fallback for clients without the extension.

**Why this is the highest-value extension**: attempts are already durable rows
with a stage and logs. The current blocking helper ties up a connection for up to
five minutes and loses the handle on disconnect. Tasks make the existing
durability visible to the protocol.

## P4 — Events

**What**

Advertise `io.modelcontextprotocol/events` with one event type per published
domain event: `project.created`, `project.updated`, `project.deleted`,
`attempt.queued`, `attempt.updated`, `board.updated`, and
`deployment.activated`.

- `events/list` returns each name with an `inputSchema` for subscription
  arguments (for example `project_id`, `stage`) and a `payloadSchema` matching
  the existing JSON payload.
- `events/poll` with `name`, `arguments`, and an opaque `cursor` returns
  occurrences `{eventId, name, timestamp, data, cursor}` and `nextPollMs`.
- Delivery modes: `poll` first; `push` through `events/stream` once the
  subscriptions stream exists. Webhook delivery is out of scope.
- Add a durable `events` table (sequence, name, payload, created_at) so cursors
  survive restarts. The existing SSE endpoint can then replay from
  `Last-Event-ID` too.
- Cursors encode the sequence; resumption returns `truncated: true` when the
  requested position has aged out.
- Payloads stay minimal: IDs, stage, and URL. Full content is fetched through
  tools or resources.

**Why**: an unattended agent should ask "wake me when this project's build
fails" instead of polling. The factory already publishes exactly these events;
what is missing is durability and a protocol shape.

**Risk**: the event log is new infrastructure with retention and ordering
rules. Keep the first version poll-only and bounded (for example 7 days).

## P5 — Elicitation and MRTR

**What**

Use `InputRequiredResult` with `requestState` only where the tool genuinely
cannot proceed:

- `delete_project` and `delete_work_item` when the client supports form-mode
  elicitation: confirm the destructive action.
- `create_project` when the slug collides: ask for a different name.
- `move_work_item` without `board_stage_id`: offer the project's stages.

`requestState` is HMAC-protected, bound to the authenticated principal and a
TTL, and carries the original request digest. It is never trusted as
authorization. Declining returns a tool-execution result, not a protocol error.

**Why**: the console already pauses write tools for approval in its own UI.
MCP clients that cannot see that UI need the protocol-level equivalent.

**Non-goal**: URL-mode elicitation and third-party OAuth. The factory does not
hold third-party secrets on behalf of users.

## P6 — Server Card (implemented)

**What**

Serve a public, cacheable card at `GET /mcp/server-card`, the recommended
`<streamable-http-url>/server-card` location.

- Identity, title, description, version, repository, and website.
- The Streamable HTTP endpoint and `supportedProtocolVersions: ["2026-07-28"]`.
- No primitives and no capabilities, as the extension requires.
- `Access-Control-Allow-Origin: *`; no credentials; short cache TTL.
- Optionally publish `/.well-known/ai-catalog.json` pointing at the card.

**Why**: a client or registry can discover the factory before connecting.
Cheap, additive, and independent of the rest.

## P7 — Authorization metadata (implemented)

**What**

Align the existing OIDC setup with the MCP authorization framework:

- Serve `/.well-known/oauth-protected-resource` (RFC 9728) with `resource`,
  `authorization_servers`, `scopes_supported`, and
  `bearer_methods_supported`.
- Return `401` with
  `WWW-Authenticate: Bearer resource_metadata="…", scope="workbench.read"`, and
  add `insufficient_scope` challenges for writes.
- Map roles to scopes: `workbench.read`, `workbench.write`,
  `workbench.admin`. Enforce on `tools/call` and filter `tools/list` per
  request scope (the revision explicitly allows per-credential tool sets).
- Validate the resource indicator on tokens if the issuer supports it.

**Why**: remote MCP clients should not need out-of-band knowledge of the issuer
and scopes. This is also the prerequisite for multi-tenant work.

**Non-goal**: dynamic client registration and the machine-to-machine client
credentials extension. The existing bearer token path is enough until a machine
client needs it.

## P8 — MCP Apps

**What**

Ship one app: an interactive board at `ui://workbench/board.html`.

- `get_board` declares `_meta.ui.resourceUri` and the resource is served by
  `resources/read`.
- The app renders the existing board columns and cards, calls `move_work_item`
  and `start_work_item` through the host, and updates from pushed tool results.
- Reuse the React board components; build a second Vite entry that inlines its
  assets into one HTML document.
- Declare `io.modelcontextprotocol/ui` in discovery and a restrictive CSP in
  the resource `_meta`.

**Why**: the console already has the board; this puts it where the conversation
is. It is the largest effort in this list and should follow resources, which it
depends on.

**Fallback**: clients without the extension still get the JSON board from
`get_board`.

## P9 — Skills (implemented)

**What changes**

- The server declares `io.modelcontextprotocol/skills` with `directoryRead`.
  `skills/list` and `skills/get` return each skill at `skill://<name>/SKILL.md`
  with a manifest of every file (URI, `sha256:` digest, size).
  `resources/read` serves the files and `resources/directory/read` lists a
  skill's directories. All three carry `ttlMs` and `cacheScope: private`.
- The factory ships six built-in skills, embedded in `workbench-core`:
  `workbench-factory` (the entry point), `shipping-attempts`,
  `working-the-board`, `changing-code`, `diagnosing-failures`, and
  `event-agents`. Stored skills appear in the same catalog after them.
  Built-ins are read-only.
- The `server/discover` instructions are the shared factory guidance, the same
  text the console operator receives. Prompts stay as slash-command entry
  points and name the skill to load.
- `read_skill_file` (`GET /api/skills/{name}/file`) gives clients without the
  extension, and the console, the same files.
- `workbench://skills` and `workbench://skills/{name}` are removed;
  `skill://` replaces them. This is the breaking MCP change in v0.2.0.

**Migrating from v0.1.x**

| Before (v0.1.x)             | Now (v0.2.0)                                                                                      |
| --------------------------- | ------------------------------------------------------------------------------------------------- |
| `workbench://skills`        | The `skill://` resources (`skills/list`), or the `list_skills` tool                               |
| `workbench://skills/{name}` | `skill://{name}/SKILL.md` (`skills/get`), or the `get_skill` tool                                 |
| Files inside a skill        | `read_skill_file` (`name`, `path`), or `resources/read` of the file's `skill://{name}/{path}` URI |

**Why**: the first version of this proposal deferred skills in favor of
prompts. What changed is the guidance problem: an agent that connected over MCP
got a one-line `instructions` string and no way to learn how to use the board,
read a failure, or change code. Skills fit that: a short entry file, with
references loaded on demand, and digests so a host can check what it loaded.
Prompts alone cannot carry that.

**Fallback**: clients without the extension call the `get_skill` and
`read_skill_file` tools, and the instructions name both.

## Non-goals

- Roots, sampling, and logging: deprecated in `2026-07-28`. Do not add them.
- HTTP+SSE: deprecated. Do not add it.
- Dual-era (`initialize` plus per-request metadata) support.
- A generic MCP gateway or multi-server aggregation.
- Persisting MCP transport sessions: the revision removed them.

## Sequencing

1. P0 alone, so the transport and registry changes land reviewable.
2. P3 next: it removes `wait_for_attempt`, the largest protocol deviation users
   feel.
3. P1 then P4: resources give events something to notify about, and both reuse
   the event bus.
4. P2, P5, P6 in parallel: small, independent.
5. P7 when a remote client needs standard discovery; P8 last.
