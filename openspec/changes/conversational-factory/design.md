# Design

## Context

See `proposal.md` for motivation. The current MCP implementation is a single
module that owns both the JSON-RPC framing and the six tool handlers
(`crates/workbench-server/src/mcp.rs`). The HTTP surface (`web.rs`) calls
`Factory` directly, and the UI is a static polling page. This change adds a
second transport, a model-backed orchestrator, and a real frontend without
giving the UI a private tool layer.

## Goals / Non-Goals

**Goals:**

- One tool inventory and one dispatch path, shared by stdio, HTTP, and chat.
- A stateless HTTP MCP endpoint that any remote agent can use.
- A chat loop that is robust to slow builds, client disconnects, and model
  failures.
- A single deployable unit: Rust binary plus embedded UI assets, with Node only
  in the build.

**Non-Goals:**

- Chat persistence, thread history, or resuming a run after refresh.
- Human-in-the-loop tool approvals in this change.
- Browser-executed MCP tools (`@assistant-ui/react-mcp`).
- Replacing `TemplateAgent` with a model-backed build agent.
- Auth and multi-tenancy.

## Decisions

### 1. Shared `Toolset`, two transports

Extract the tool schemas, argument validation, and dispatch from `mcp.rs` into a
`Toolset` that holds `Arc<Factory>`. `serve_stdio` and the new HTTP handler are
thin framing layers over it; the chat orchestrator calls the same `Toolset`.

Alternative: have the chat orchestrator be an HTTP MCP client of `/mcp`.
Rejected for the first cut: a loopback HTTP hop adds configuration and failure
modes without changing behavior. The invariant that matters is one inventory
and one dispatch, which the shared `Toolset` enforces and a contract test
checks. If a literal socket is wanted later, only the orchestrator's tool
handle changes.

Alternative: keep `handle_message` as the only entry point and have the chat
orchestrator fabricate JSON-RPC messages. Rejected: it couples the chat loop to
wire framing for no benefit.

### 2. Stateless Streamable HTTP

`POST /mcp` accepts one JSON-RPC message and returns `application/json`
(requests) or `202` (notifications). No `Mcp-Session-Id`, no `GET` stream,
`GET`/`DELETE` return `405`. This is sufficient for `initialize`, `tools/list`,
and `tools/call`, and avoids session state and server-initiated messages.

Origin validation: if an `Origin` header is present, its host must equal the
request's host; otherwise `403`. This blocks DNS-rebinding style access while
leaving non-browser clients (no `Origin`) unaffected. No CORS headers are
added, so cross-origin browser reads stay blocked at the preflight.

Alternatives: legacy HTTP+SSE (deprecated, sessionful); session-based Streamable
HTTP (needed only for server-initiated messages and resumability, neither of
which this change uses).

### 3. `wait_for_attempt` instead of progress notifications

The tool polls the store every 250 ms until the attempt is terminal or the
timeout expires, then returns the attempt. `timeout_ms` defaults to 60000 and
is clamped to `0..=300000`. This keeps the model's tool loop simple and works
over both transports and with every MCP client. Progress notifications would
require `progressToken` plumbing, SSE, and client support for little gain.

The wait happens in the request's task, not a pipeline worker, so it cannot
block builds. A 60 s default keeps proxy idle timeouts comfortable; the model
can call it again for a longer build.

### 4. Server-side orchestrator in Rust

The chat loop lives in `workbench-server/src/chat.rs`:

```
POST /api/chat
  → parse request, resolve scope
  → build system prompt + messages
  → loop up to 8 turns:
       model.stream(request, delta_tx)  → text deltas forwarded to client
       collect tool calls
       for each call: Toolset::call(...) → append result part
  → end stream
```

A `ChatModel` port is added to `workbench-core::ports` (next to `Agent`), with
request/response types in `domain.rs`. The OpenAI-compatible adapter lives in
`workbench-adapters` and streams text deltas through a `tokio::sync::mpsc`
channel, returning the complete assistant turn (text + tool calls) so the
orchestrator can execute calls. This avoids a `futures::Stream` dependency and
keeps cancellation explicit.

Alternatives considered:

- **Node/Next route with `AISDKToolkit`**: fastest to the assistant-ui happy
  path, but adds a second runtime, a second language, and a second deployment
  unit.
- **`LocalRuntime` with a Next.js `/api/chat`**: same objection.
- **Browser MCP (`react-mcp`)**: tool execution dies with the tab; write tools
  run in the page; needs CORS. Kept as a possible later connector mode.

### 5. SSE contract shaped for `LocalRuntime`

`/api/chat` streams cumulative assistant content, matching what
`ChatModelAdapter.run` yields. Each event is `data: {"content":[...],"status":"running"}`,
terminated by `data: [DONE]`. Parts are `text` and `tool-call` (with `result`
once executed). The browser adapter parses the SSE and yields the payload; it
does not execute tools. `maxSteps` is left at 1 because the server completes
the whole tool loop in one run.

Alternative: Vercel AI SDK DataStream protocol. Rejected: more protocol
surface, and `LocalRuntime` already gives us the adapter seam.

### 6. Model configuration is all-or-nothing

`WORKBENCH_MODEL_BASE_URL`, `WORKBENCH_MODEL`, and `WORKBENCH_MODEL_API_KEY`
must all be set or all be absent. Partial configuration fails startup, matching
the Forgejo adapter's behavior. The key is held in a field whose `Debug`
implementation redacts it and is never logged or serialized. No model means the
UI still loads but `/api/chat` returns `503`.

The adapter uses an OpenAI-compatible `POST {base}/chat/completions` with
`stream: true`, `tools`, and `tool_choice: "auto"`. Text arrives as deltas;
tool calls arrive as indexed fragments and are assembled by index. Requests use
`rustls` so the slim runtime image needs no OpenSSL.

### 7. UI built from `ui/`, embedded at compile time

`ui/` is a Vite + React + TypeScript workspace using assistant-ui primitives
and `useLocalRuntime`. Vite writes to `crates/workbench-server/static/`;
`include_dir!` embeds the tree. A committed placeholder `index.html` keeps
`cargo test`/`cargo run` working without Node; CI and Docker run
`pnpm build` before `cargo build` and overwrite it. The old polling page is
deleted.

Alternatives: serve `ui/dist` from disk at runtime (more moving parts in the
image, runtime config for assets); keep the static page (does not meet the
goal).

The scope selector reads `/api/projects` because it is an existing read
surface over the same `Factory`; all conversational actions go through MCP.
Moving the selector to an MCP read later is a UI-only change.

### 8. Prompt and context

The system prompt states: resolve or create a project first; use
`submit_attempt` once per requested change; call `wait_for_attempt` until
terminal; report the deployment URL; never invent ids; do not retry a write
without checking state. When `project_id` is supplied, the prompt includes the
project id and slug and tells the model to target it. Conversation history is
the request's `messages` array; the server adds nothing across requests.

### 9. Cancellation

The SSE response owns a cancellation token. Dropping the response body (client
disconnect or cancel button) cancels the token; the orchestrator checks it
between model turns, aborts the in-flight `reqwest` request via `abort`, and
stops before the next tool call. A tool already running is allowed to finish
(`submit_attempt` is fast and the build is asynchronous).

## Risks / Trade-offs

- **Long-lived SSE behind proxies** → 60 s default wait, heartbeat comments
  every 15 s, and a documented max. The attempt keeps running regardless.
- **Model tool-call reliability** → explicit tool descriptions, bounded loop,
  tool errors returned to the model, and a final explanatory message instead of
  silent failure.
- **Duplicate projects/attempts on retry** → prompt instructs listing before
  creating; idempotency keys are a later change.
- **API key leakage** → env only, redacted `Debug`, no logging of request
  headers; error messages carry provider status, not the key.
- **Public exposure of write tools and a paid chat endpoint** → this stays a
  trusted-local deployment. Add auth or bind to loopback before exposing it;
  note this in `docs/deployment.md` and the security posture.
- **Same-origin generated apps** → deployment links open top-level; no iframe.
- **UI build in CI** → separate `ui` job with Node 22; Rust tests do not depend
  on the UI build because of the committed placeholder.
- **Tool call parts disappear while streaming** → the orchestrator owns the
  cumulative content array and only appends; the UI adapter yields whole
  payloads.

## Migration Plan

1. Ship the HTTP transport and tool additions; `workbench mcp` and `/api/*` are
   unchanged. External clients can adopt `/mcp` immediately.
2. Ship the model adapter and `/api/chat`; without model config the endpoint
   returns `503` and the existing UI still works.
3. Ship the React UI, which replaces `/`. No data migration; the store layout
   is unchanged. Rollback is the previous image; `/mcp` and `/api` remain
   compatible.

## Open Questions

- Which provider/model to run in production; configuration is provider-neutral,
  so this can be decided at deploy time.
- Whether to add approvals for `create_project`/`submit_attempt`; deferred until
  the instance is exposed beyond trusted local use.
- Whether to persist threads; deferred, and independent of the tool contract.
