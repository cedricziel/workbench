# Tasks

## 1. MCP toolset and HTTP transport (PR 1)

- [x] 1.1 Extract the tool schemas, argument validation, and dispatch from `crates/workbench-server/src/mcp.rs` into a `Toolset` value that holds `Arc<Factory>`, and make `serve_stdio` a thin framing layer over it; verify the existing `tests/mcp.rs` suite still passes unchanged.
- [x] 1.2 Add the `wait_for_attempt` tool with `id` and optional `timeout_ms` (default 60000, clamped to 0..=300000), polling the store every 250 ms; verify tests cover immediate terminal return, timeout with a non-terminal stage, zero timeout, clamping, and unknown id.
- [x] 1.3 Accept `slug` as an alternative to `id` in `get_project`, requiring exactly one and erroring on both or neither; verify tests cover slug lookup, both supplied, and neither supplied.
- [x] 1.4 Return `structuredContent` next to text content for successful tools, keep errors text-only, and advertise `readOnlyHint`/`destructiveHint`/`openWorldHint` per tool; verify tests assert the result shape and annotation values.
- [x] 1.5 Extend the `initialize` instructions to describe create/resolve project → submit → wait → report URL; verify the MCP test asserts the instruction text names all three tools.
- [x] 1.6 Add `POST /mcp` to `web.rs`: JSON-RPC request returns `application/json`, a notification returns `202` with an empty body, `GET`/`DELETE` return `405`, and a present `Origin` that does not match the request host returns `403`; verify integration tests cover all four cases.
- [x] 1.7 Add a contract test that lists tools over stdio and over `POST /mcp` and asserts identical names, descriptions, and input schemas; verify it fails if either transport skips a tool.
- [x] 1.8 Update the MCP section of `docs/architecture.md` with the HTTP endpoint, stateless behavior, and `wait_for_attempt`; verify the documented examples match the implemented routes.
- [x] 1.9 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`; verify all three pass.

## 2. Model adapter and chat endpoint (PR 2)

- [ ] 2.1 Add chat domain types (`ChatRole`, `ChatMessage`, `ChatPart`, `ToolDefinition`, `ToolCall`, `ChatTurn`, `ChatEvent`) to `workbench-core/src/domain.rs` and a `ChatModel` trait to `ports.rs` with a channel-based streaming signature; verify unit tests cover message/tool-call construction.
- [ ] 2.2 Add a scripted `ChatModel` implementation to `workbench-core/src/testing.rs` that replays text deltas and tool calls; verify a unit test drives a scripted turn through the channel.
- [ ] 2.3 Add `ModelConfig` to `crates/workbench-core/src/config.rs` reading `WORKBENCH_MODEL_BASE_URL`, `WORKBENCH_MODEL`, `WORKBENCH_MODEL_API_KEY`, and optional `WORKBENCH_MODEL_TIMEOUT`; require all-or-none, redact the key in `Debug`, and verify tests cover absent, complete, and partial configuration.
- [ ] 2.4 Add `workbench-adapters/src/openai.rs` implementing the OpenAI-compatible streaming chat completions request with `reqwest` + rustls, assembling indexed tool-call fragments and forwarding text deltas; verify tests against a local mock HTTP server cover text streaming, tool calls, and an upstream 500.
- [ ] 2.5 Add `crates/workbench-server/src/chat.rs` with the orchestrator: system prompt, optional project scope, cumulative content parts, tool execution through `Toolset`, an eight-turn bound, and cancellation between turns; verify scripted-model tests cover a build flow, a tool error, the turn bound, and cancellation.
- [ ] 2.6 Add `POST /api/chat` with body validation (`400`), unknown project (`404`), no model (`503`), pre-stream upstream failure (`502`), SSE frames with cumulative content and `[DONE]`, and cancellation on client disconnect; verify `tower::oneshot` tests assert the status codes and frame sequence.
- [ ] 2.7 Wire the model adapter and chat service in `Server::build`/`AppState`, add the dependencies to the workspace, and expose the chat service only when model config is present; verify startup succeeds with and without model config and `/api/chat` returns `503` in the latter case.
- [ ] 2.8 Document the model variables in `README.md` and the chat endpoint in `docs/architecture.md`; verify the env names match `config.rs` and the examples use placeholder secrets.
- [ ] 2.9 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`; verify all three pass.

## 3. assistant-ui frontend (PR 3)

- [ ] 3.1 Scaffold `ui/` as a Vite + React + TypeScript workspace with assistant-ui packages and a pnpm lockfile, configured to build into `crates/workbench-server/static/`; verify `pnpm install --frozen-lockfile` and `pnpm --filter ui build` succeed.
- [ ] 3.2 Keep a committed placeholder `index.html` in `static/` so Rust builds and tests do not require Node; verify `cargo test --workspace` passes with `ui/node_modules` removed.
- [ ] 3.3 Implement the runtime provider with a `ChatModelAdapter` that posts `messages` and `project_id` to `/api/chat`, parses SSE cumulative events, and surfaces errors and cancellation; verify a Vitest test covers text, tool-call, error, and `[DONE]` frames.
- [ ] 3.4 Build the thread, composer, cancel control, and project scope selector (reading `/api/projects`), with empty prompts disabled; verify the app renders a streamed reply and sends the selected project id.
- [ ] 3.5 Add tool renderers for `create_project`, `list_projects`, `get_project`, `submit_attempt`, `list_attempts`, `get_attempt`, and `wait_for_attempt`, including stage, logs, error, and a deployment link that opens top-level; verify a mocked tool-call thread renders every card without an iframe.
- [ ] 3.6 Add error and empty states for model-unavailable, stream failure, and no projects; verify each state is reachable in the app and shows a readable message.
- [ ] 3.7 Replace the static index with an SPA fallback in `web.rs` that serves embedded assets and still routes `/apps/projects/*` to deployments; verify tests assert `/` returns the app shell and a deployed file is still served.
- [ ] 3.8 Add a Node 22/pnpm `ui` job to CI that runs install, typecheck, tests, and build; verify the workflow runs the job on a pull request.
- [ ] 3.9 Add a Node builder stage to the `Dockerfile` that builds `ui/` before the Rust stage, and remove the old static page; verify `docker build` succeeds and the runtime image contains no Node.
- [ ] 3.10 Update `.opencode/skills/verify/SKILL.md` with the UI build, chat smoke test, and MCP HTTP checks; verify the skill runs end to end against a local instance.
- [ ] 3.11 Document the new console and the trusted-local exposure warning in `README.md` and `docs/architecture.md`; verify the docs name the required model variables and the auth prerequisite for public exposure.
