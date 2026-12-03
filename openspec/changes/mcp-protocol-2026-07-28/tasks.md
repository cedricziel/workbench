# Tasks

## 1. Registry: titles, annotations, output schemas

- [ ] 1.1 Extend `McpTool` in `crates/workbench-core/src/api.rs` with `title`, `destructive`, and `idempotent`, and fill every registry entry; verify `delete_project`, `delete_stage`, and `delete_work_item` are destructive, and reads, renames, stage edits, moves, and deletes are idempotent.
- [ ] 1.2 Make the component schema map reusable and add `inline_schema(name)` that moves referenced components into `$defs`, rewrites `$ref` to `#/$defs/<Name>`, and refuses cycles; verify a schema with a synthetic cycle returns an error instead of looping.
- [ ] 1.3 Add `outputSchema` to every tool in `mcp_tools()`, derived from the operation's response component, and add `title` plus `destructiveHint`/`idempotentHint`/`openWorldHint` annotations; verify every `$ref` in every tool schema starts with `#/$defs/` and resolves.
- [ ] 1.4 Add `ttlMs: 300000` and `cacheScope: "public"` to the registry payload for tests of the derived catalog; the server sets the same values on `ListToolsResult`.
- [ ] 1.5 Update the registry unit tests: ids/routes/tool names stay unique, every operation has a title and output schema, and annotations match the declared flags.

## 2. Adopt rmcp

- [ ] 2.1 Add `rmcp` with default features off and `server`, `transport-io`, `transport-streamable-http-server`, and `transport-streamable-http-server-session`; verify `cargo tree -p workbench-server` shows one `http` major version.
- [ ] 2.2 Add `WorkbenchHandler` implementing `ServerHandler` with `get_info` (revision `2026-07-28`, `tools` capability, identity, instructions) and `supported_protocol_versions` returning only `V_2026_07_28`; verify `server/discover` reports exactly that version and the instructions.
- [ ] 2.3 Implement `list_tools` from the registry and `get_tool` from the same catalog; verify every registry tool is returned in a stable order with its title, input schema, output schema, and annotations.
- [ ] 2.4 Implement `call_tool` by delegating to `Toolset::call` and mapping success, tool errors, and the unknown-tool protocol error; verify a successful call has `structuredContent` and `resultType: "complete"`.
- [ ] 2.5 Replace `mcp::serve_stdio` with an rmcp stdio service using the same handler; verify stdout carries only JSON-RPC, logs stay on stderr, and the process exits on stdin EOF.
- [ ] 2.6 Delete the hand-written JSON-RPC parser, `handle_line`, `handle_message`, `tool_result`, and `error_response`; verify no module references remain.

## 3. Results and tool behavior

- [ ] 3.1 Remove the `{"items": ...}` wrapper by building results with `CallToolResult::structured`; verify `list_projects` and `list_attempts` return arrays in `structuredContent`.
- [ ] 3.2 Keep invalid tool arguments as `isError: true` results and unknown tools as a JSON-RPC `-32602` error; verify one case of each.
- [ ] 3.3 Add a test that a full registry entry deserializes into `rmcp::model::Tool` and that `ToolDefinition` still ignores `title`, `outputSchema`, and the new annotations.

## 4. HTTP transport

- [ ] 4.1 Mount `StreamableHttpService` at `/mcp` with `NeverSessionManager`, `legacy_session_mode: false`, `json_response: true`, and stateless metadata required; verify a `tools/call` POST with `MCP-Protocol-Version`, `Mcp-Method`, and `Mcp-Name` succeeds with JSON.
- [ ] 4.2 Keep the auth middleware in front of the service; verify an unauthenticated request still returns `401` with `WWW-Authenticate: Bearer` when auth is enabled.
- [ ] 4.3 Keep the same-origin guard; verify a request with a foreign `Origin` returns `403` and no tool runs.
- [ ] 4.4 Verify a request missing `Mcp-Method` or with a mismatched version header returns `400` with the rmcp header error, and an unknown method returns `404`.
- [ ] 4.5 Verify `GET /mcp` and `DELETE /mcp` still return `405`.

## 5. Tests and cleanup

- [ ] 5.1 Rewrite the MCP tests to drive `Toolset` for domain behavior and an rmcp in-memory pair (`serve_directly`) for discovery and result envelopes.
- [ ] 5.2 Update the contract test to list tools through the handler and to call every registry tool over HTTP; keep the parity assertion between HTTP, MCP, and OpenAPI.
- [ ] 5.3 Add rmcp as a dev-dependency with `client` for the in-memory pair; verify the test binary builds without enabling client code in the server binary.
- [ ] 5.4 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `python3 scripts/test_deploy_truenas.py`.

## 6. Docs and verification

- [ ] 6.1 Update `README.md` with the revision, `server/discover`, required HTTP headers, and the array-shaped `structuredContent`; verify the commands still match the binary.
- [ ] 6.2 Update `docs/architecture.md` and `docs/mcp-protocol-assessment.md` to mark P0 as implemented and remove the stale `initialize` description.
- [ ] 6.3 Extend `.opencode/skills/verify/SKILL.md` with a `server/discover` probe and a header-rejection check.
