# Design

## Context

`Toolset` in `crates/workbench-server/src/mcp.rs` is shared by stdio, HTTP, and
the console. `crates/workbench-core/src/api.rs` is the single operation
registry; it already produces OpenAPI paths and the `tools/list` inventory.
The transport, lifecycle, and envelope code around `Toolset` is hand-written and
targets revision `2024-11-05`.

`rmcp` 3.x implements revision `2026-07-28`, including stateless Streamable
HTTP, `server/discover`, standard request headers, MRTR, subscriptions, tasks,
and cache hints. This change replaces our protocol plumbing with that crate and
keeps our registry and `Factory` dispatch.

See `proposal.md` for the observed gaps and
`docs/mcp-protocol-assessment.md` for the wider roadmap.

## Goals / Non-Goals

**Goals**

- Serve a modern-only MCP endpoint that any `2026-07-28` client can discover
  and drive without a handshake.
- Make tool definitions self-describing: title, input schema, output schema,
  safety annotations, and caching hints.
- Return results that match the tools' output schemas exactly.
- Keep one registry and one domain dispatcher for stdio, HTTP, and the console.

**Non-Goals**

- Resources, prompts, tasks, events, elicitation, apps, server cards, or
  authorization metadata.
- Dual-era (`initialize` plus per-request metadata) support.
- Reimplementing protocol validation that `rmcp` already provides.

## Decisions

### 1. `Toolset` stays; the protocol moves to `rmcp`

`Toolset` owns the 21 tool calls and the `wait_for_attempt` helper. It is the
only thing the console and the registry need. A new `WorkbenchHandler`
implements `rmcp::ServerHandler`:

- `get_info` returns `2026-07-28`, the `tools` capability, server identity, and
  instructions.
- `supported_protocol_versions` returns exactly `[V_2026_07_28]`.
- `list_tools` converts the registry inventory into `rmcp::model::Tool`.
- `call_tool` calls `Toolset::call` and maps the result into
  `CallToolResponse`.
- `get_tool` returns the same definition so rmcp can validate argument shape
  and `x-mcp-header` declarations when they exist.

The stdio binary uses `rmcp::transport::stdio`, and the HTTP router mounts
`rmcp::transport::streamable_http_server::StreamableHttpService` at `/mcp`.
`handle_line`/`handle_message`, our JSON-RPC parser, error mapping, and result
envelope are deleted.

Alternative: keep the hand-written transport and add each protocol feature
ourselves. Rejected. It would mean reimplementing discovery, per-request
metadata validation, header validation, MRTR, subscriptions, and tasks, with no
conformance suite behind it.

### 2. Modern-only, no dual era

`supported_protocol_versions` returns only `2026-07-28` and the HTTP service
runs with `legacy_session_mode: false`. rmcp rejects `initialize` on this
revision with method-not-found, and rejects unsupported versions with the
supported list. A legacy client cannot accidentally negotiate a weaker
contract.

Alternative: dual-era. Rejected for the same reason as before: it reintroduces
connection-scoped state in an otherwise stateless server and doubles the
lifecycle tests. The repository rule is to change contracts outright.

### 3. HTTP mounting and request policy

`web.rs` builds:

```rust
let service = StreamableHttpService::new(
    move || Ok(WorkbenchHandler::new(Arc::clone(&factory))),
    Arc::new(NeverSessionManager::default()),
    StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_stateless_protocol_metadata_required(true)
        .disable_allowed_hosts(),
);
```

and adds it with `route_service("/mcp", service)`. `json_response(true)` keeps
today's `application/json` responses for simple calls; rmcp falls back to SSE
only when a handler emits a notification or request first, which the core
surface does not. `NeverSessionManager` makes the sessionless intent explicit.

`disable_allowed_hosts()` matches the current deployment, where the public host
is configured outside the process and TLS terminates in front of the server.
The existing auth middleware still wraps every route, and the existing
same-origin check still rejects a browser `Origin` that does not match `Host`.
rmcp's own origin allowlist cannot express "match the request host", so the
dynamic check stays ours.

Alternative: populate `allowed_hosts` from configuration. Rejected for this
change because the address and public URL are read in `main.rs`, not `Config`,
and adding a config surface for one check expands the change. A follow-up can
derive the list once `WORKBENCH_PUBLIC_URL` lands in `Config`.

### 4. Registry-derived output schemas

The registry already names a response component per operation
(`Project`, `AttemptList`, `Board`, …). Tool `outputSchema` must be
self-contained: a `$ref` to `#/components/schemas/X` is meaningless outside the
OpenAPI document, and the specification forbids automatic network `$ref`
resolution.

`api.rs` gains:

- `pub fn component_schema(name: &str) -> Option<Value>`.
- `fn inline_schema(name: &str) -> Value` — walks a component, moves every
  referenced component into `$defs`, rewrites `$ref` to `#/$defs/<Name>`, and
  guards against cycles with a visited set. The registry's components are
  acyclic; the guard makes a future self-referential schema fail loudly in a
  test instead of looping.

List responses are array-rooted schemas. `CallToolResult::structured` accepts
any JSON value, so array results are valid without a wrapper. `$defs` is
emitted next to `type`/`items` as JSON Schema 2020-12 allows.

Alternative: a hand-written `output_schema` literal per tool. Rejected: a second
copy of every response shape.

### 5. Annotations are declared, not inferred

`McpTool` gains `title`, `destructive`, and `idempotent`. Inference from the
HTTP method would be wrong for soft deletes, moves, and retries, so each
registry entry states its own booleans. Delete tools become destructive; reads,
deletes, renames, stage edits, and moves become idempotent; creates, attempt
submission, and starting a card are not.

`readOnlyHint` keeps its current meaning. `openWorldHint` stays false: every
tool operates on the factory's own store.

### 6. Structured content passes through

The tool result is built with `CallToolResult::structured(value)` for success
and `CallToolResult::error(...)` for a tool-level failure. Arrays are passed
through unchanged, and the text block keeps a JSON rendering for text-only
clients. This is a breaking shape change for clients that parse
`structuredContent.items`; the text payload still parses to the same value.

### 7. Cache hints are explicit

`list_tools` returns
`ListToolsResult::with_all_items(tools).with_ttl_ms(300_000).with_cache_scope(CacheScope::Public)`.
`server/discover` comes from rmcp's default `DiscoverResult`; `get_info`
supplies the identity and instructions. Explicit hints keep the wire contract
stable if rmcp's defaults change.

### 8. Trace context is rmcp's job

rmcp extracts W3C trace context from `_meta` and attaches it to request spans
when the server uses its tracing integration. We do not duplicate the parser.
If rmcp's span does not include the factory's fields, a follow-up adds them.

### 9. The console is a consumer, not a special case

`ToolDefinition` deserializes only `name`, `description`, and `inputSchema`, so
the added fields are ignored without a type change. The console continues to
call through `Toolset::call`, which is unchanged. A unit test proves a full
`tools/list` entry still deserializes.

## Risks and Mitigations

- **SDK upgrade churn.** Pin `rmcp` to the 3.x minor in `Cargo.toml` and rely on
  its workspace lock. The adapter surface is one `ServerHandler`, so a breaking
  minor is a bounded change.
- **Breaking legacy clients.** Intended. The error names the supported revision,
  the README says so, and the verify skill probes discovery first.
- **Schema inlining mistakes.** Tests assert every `$ref` in every tool
  `outputSchema` resolves inside that schema and that each tool result conforms
  at the top level.
- **Host validation regression.** `disable_allowed_hosts` is compensated by the
  existing same-origin middleware and auth. A test posts a cross-origin request
  and asserts `403`.
- **Protocol errors that should be tool errors.** Invalid tool arguments keep
  returning `isError:true`; a test pins the distinction so model self-correction
  keeps working.

## Migration

No data migration. The change is wire-level and registry-level. Update
`README.md`, `docs/architecture.md`, and the `verify` skill in the same change
so the documented contract never lags the server.
