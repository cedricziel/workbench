# Proposal

## Why

The factory is driven by a polling form: pick a project, paste a prompt, watch a
list refresh. That is a poor fit for the work, which is iterative and
conversational ("build a coffee shop", "add opening hours", "is it live yet?").

assistant-ui provides the chat surface, but a chat UI needs a model and tools.
The factory already has a tool surface — its MCP server — used by external
agents. Building a second, chat-only tool layer would fork the contract. This
change makes the UI another client of the same MCP inventory, so a capability
added for external agents is immediately available in the UI and vice versa.

## What Changes

- Add a **Streamable HTTP MCP transport** at `/mcp` alongside the existing
  stdio transport. Both expose the same tools and dispatch through the same
  implementation.
- Extend the MCP tool inventory with `wait_for_attempt`, a bounded long-poll
  that returns an attempt when it reaches a terminal stage or the timeout
  elapses. `get_project` also accepts a slug as an alternative to a UUID.
- Return `structuredContent` next to the existing JSON text content, and
  advertise tool annotations (read-only vs. write).
- Add a **conversation endpoint** (`POST /api/chat`) that runs an
  OpenAI-compatible model tool loop over the MCP toolset and streams cumulative
  assistant message parts as server-sent events.
- Add a `ChatModel` port and an OpenAI-compatible adapter; the API key stays
  server-side and the endpoint reports `503` when no model is configured.
- Replace the static polling page with an **assistant-ui** application built
  from a new `ui/` Vite workspace and embedded into the server binary. It
  renders thread/composer, project scope, tool calls, build progress, and
  deployment links.
- Add Node/pnpm to the image build and CI. Node is a build-time dependency
  only; the runtime image stays a single Rust binary.
- Update architecture and configuration docs, and the `verify` skill.

**BREAKING**: the static HTML console is removed; `/` serves the React app.
No legacy UI or dual tool paths are kept.

## Capabilities

### New Capabilities

- `chat-surface`: the conversational control plane — chat endpoint contract,
  model adapter behavior, MCP-backed tool loop, and the UI's rendering and
  project-scope rules.

### Modified Capabilities

- `mcp-surface`: adds the HTTP transport, the `wait_for_attempt` tool, slug
  lookup in `get_project`, structured results, annotations, and updated
  initialize instructions. The stdio transport keeps its line-delimited
  JSON-RPC contract.

## Impact

- **Code**: `workbench-server` (`mcp.rs` becomes a shared toolset plus two
  transports, new `chat.rs`, `web.rs` routes and static serving), a new `ui/`
  workspace, `workbench-core` (new `ChatModel` port and request/response types),
  `workbench-adapters` (OpenAI-compatible chat adapter), composition root in
  `lib.rs`.
- **Config**: `WORKBENCH_MODEL_BASE_URL`, `WORKBENCH_MODEL`,
  `WORKBENCH_MODEL_API_KEY`, optional `WORKBENCH_MODEL_TIMEOUT`.
- **Dependencies**: Rust HTTP client + SSE support; Node 22/pnpm for the UI
  build; assistant-ui and React packages.
- **Infrastructure**: multi-stage Dockerfile, CI Node step, embedded-asset
  serving. Deployment secrets gain the model key.
- **Docs**: `docs/architecture.md`, `README.md` configuration, `verify` skill.
- **Out of scope**: chat persistence and resume, approvals/HITL, browser-side
  MCP, a model-backed build agent, auth/multi-tenancy.
