# Proposal

## Why

The MCP server still speaks revision `2024-11-05`: an `initialize` handshake,
`ping`, a tools-only capability set, and results without `resultType`. The
current revision (`2026-07-28`) is stateless and request-scoped, which the HTTP
endpoint already is, and it makes discovery and typed tool output mandatory.
Until the server speaks it, none of the newer protocol surface — tasks,
resources, prompts, events, or apps — can be negotiated at all.

The current tool catalog also misdescribes the factory. Every delete tool
advertises `destructiveHint:false`, no tool has a title or an output schema, and
array results are wrapped as `{"items": [...]}` even though structured content
may be any JSON value. Clients cannot validate what a tool returns, and safety
awareness in a host is wrong for the three operations that destroy data.

## What Changes

- **Adopt the official Rust SDK.** Add `rmcp` (3.x) and implement one
  `ServerHandler` that wraps the existing `Toolset`. Both stdio and Streamable
  HTTP go through it, and the hand-written JSON-RPC framing, header validation,
  and result envelopes are deleted. `Toolset` stays the single domain dispatcher
  shared with the console.
- **One era.** Serve protocol revision `2026-07-28` only. Remove `initialize`,
  `notifications/initialized`, and `ping`. An `initialize` request gets a
  method-not-found error naming the supported revision, as the specification
  recommends for modern-only servers.
- **Discovery.** `server/discover` comes from rmcp with the supported versions,
  `tools` capability, server identity, instructions, and caching hints. Move the
  workflow instructions there from `initialize`.
- **Per-request metadata.** rmcp requires `params._meta` protocol version and
  client capabilities on every request and maps missing metadata, unsupported
  versions, and header mismatches to the specified errors and statuses.
- **Typed results.** Add `resultType: "complete"` and server identity `_meta` to
  every result. Return `structuredContent` exactly as produced, including array
  roots, and stop wrapping arrays in an `items` object.
- **Complete tool definitions.** Derive a title, `outputSchema`, and full
  annotations from the operation registry. Delete tools become
  `destructiveHint:true`; reads and idempotent writes become
  `idempotentHint:true`. `tools/list` gains caching hints and deterministic
  order.
- **Transport conformance.** Mount `StreamableHttpService` at `/mcp` with
  sessionless mode and JSON responses, in front of the existing auth middleware
  and same-origin check.
- **Docs and verification.** Update the README, architecture notes, contract
  tests, and the `verify` skill to exercise discovery and header validation.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `mcp-surface`: modern protocol lifecycle, discovery, per-request metadata,
  result envelope, tool definition completeness, HTTP request metadata, and
  trace propagation. The `initialize`-based transport contract and its
  instruction requirement are removed.
- `api-contract`: the registry becomes the source for tool titles, output
  schemas, and safety annotations, and response schemas are reused as
  self-contained tool output schemas.

## Impact

- `crates/workbench-core/src/api.rs`: registry fields, output-schema inlining,
  caching hints, tool titles and annotations.
- `crates/workbench-server/src/mcp.rs`: the rmcp `ServerHandler`, tool model
  conversion, and the `Toolset` domain dispatcher.
- `crates/workbench-server/src/web.rs`: mount the rmcp Streamable HTTP service
  and keep the auth and same-origin guards.
- `crates/workbench-server/Cargo.toml`: `rmcp` with the server, stdio, and
  Streamable HTTP features.
- Tests: `crates/workbench-server/tests/mcp.rs`, `contract.rs`, `auth.rs`;
  registry unit tests in `api.rs`.
- Docs: `README.md`, `docs/architecture.md`, `docs/mcp-protocol-assessment.md`,
  and `.opencode/skills/verify/SKILL.md`.

Existing MCP clients that only implement `initialize` stop working. That is
intended under the repository's no-backwards-compatibility rule; the server
reports the revision they need instead of silently accepting a weaker contract.

## Non-goals

- Resources, prompts, tasks, events, elicitation, server cards, MCP Apps, and
  authorization metadata. Each is a separate change and its own protocol
  capability.
- Dual-era support and the deprecated `initialize` handshake.
- SSE response streams for server-initiated notifications.
- Tool icons and `x-mcp-header` parameter mirroring.
