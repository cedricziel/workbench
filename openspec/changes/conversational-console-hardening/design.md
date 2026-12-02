# Design

## Context

The baseline console from `conversational-factory` streams replies and renders
tool cards, but it stops at the happy path. See `proposal.md` for the observed
gaps. The pipeline and MCP inventory stay unchanged; this design covers the
console and its persistence.

## Goals / Non-Goals

**Goals:**

- Make tool cards correct and non-fatal for every `isError` result.
- Use assistant-ui's Markdown, action, branch, queue, and thread primitives
  instead of bespoke partial versions.
- Persist conversations without touching `workbench.db` or its data.
- Pause write tools for an explicit decision and resume the same thread.
- Keep the UI type-checked and covered by component tests.

**Non-Goals:**

- Browser-side MCP, attachments, voice, auth, or a model-backed build agent.
- Persisting every branch alternative; the active path is durable, branches are
  session-local.
- Cross-device live sync of an in-flight run.

## Decisions

### 1. One `workbench.db`, additive conversation tables

Conversation tables live in the existing `$DATA/workbench.db`. `SqliteStore`
already applies its `CREATE TABLE IF NOT EXISTS` schema on open for
`user_version = 1`, so adding `threads`, `messages`, and `approvals` there
creates them on existing databases without rewriting rows or bumping the
version. One connection keeps one backup/restore story and lets
`threads.project_id REFERENCES projects(id) ON DELETE SET NULL` enforce the
per-project relationship in SQLite.

`ConversationStore` is a separate port implemented by the same `SqliteStore`,
so the chat service gets thread methods without widening the project/attempt
`Store` trait. Both traits share the same mutexed connection.

Alternative: a separate `conversations.db`. Rejected: two files to back up, no
cross-database foreign key for project association, and more wiring. The write
contention argument is weak because chat writes one row per turn and the store
already serializes low-volume writes.

### 2. The active path is client-authoritative

`POST /api/chat` receives the full `messages` array for the active path. The
server replaces the thread's stored messages with that array, appends the
assistant reply, and bumps `updated_at`. This makes edit-and-resend,
regenerate, and branch navigation work without a message-tree protocol: the
client sends whichever path is active.

Trade-off: alternative branches are not durable. The active branch survives a
reload; the branch picker can switch among branches created in the current
session. Persisting a full tree is a later change if needed.

### 3. Per-project thread API and UI

`GET/POST /api/threads`, `GET/PATCH/DELETE /api/threads/:id`. `GET` accepts a
`project_id` filter. A thread carries `title`, optional `project_id`,
`created_at`, `updated_at`, and its messages.

A thread's project is set when it is created or when an unscoped thread adopts a
project created in it. Once scoped, `PATCH` cannot move it to another project
(`409`); the selector switches threads instead.

The UI implements assistant-ui's `RemoteThreadListAdapter` and renders
`ThreadListPrimitive` in a sidebar keyed by the selected project. Creating a
thread uses the selected project; switching projects reloads the list and opens
that project's most recent thread or a new one. The `history` adapter loads the
active thread's messages into `useLocalRuntime`.

The thread title comes from the first user message (60 characters,
`New conversation` fallback) and is editable.

### 4. Approval protocol

Write tools are identified from their MCP annotations (`readOnlyHint: false`),
not a hardcoded list. Before executing one, the chat loop:

1. stores the pending call in the thread (`approvals.id`, tool, args);
2. appends a tool-call part with `approval: { id }` and no result;
3. sends a cumulative frame with status `requires_action`;
4. ends the SSE stream without `[DONE]`.

The adapter yields `status: { type: "requires-action", reason: "tool-calls" }`
for that frame, so `LocalRuntime` pauses. The custom tool card renders
`Allow`/`Deny` through `respondToApproval({ approved })`.

The runtime re-invokes the adapter with the approval state in the message. The
adapter forwards the messages and `thread_id` to `/api/chat`. The server looks
up the approval by id in that thread:

- approved: execute the tool, append its result, continue the model loop;
- denied: append a tool error result, continue the model loop;
- unknown or already-decided: reject with a tool error; never execute.

The approval and the pending tool-call part are persisted, so a reload shows the
same decision card. A server restart marks in-flight assistant messages
`incomplete`; a pending approval remains pending.

This reuses assistant-ui's approval gate rather than inventing a second modal.
The client is trusted-local; the server still verifies the approval id against
its own thread store so a fabricated message cannot execute a write.

### 5. Tool rendering and error isolation

`ToolProps` gains `isError` and `approval`/`respondToApproval`. Each card
validates the shape and chooses:

- error card: tool name, message, args summary;
- typed success card when the shape is valid;
- generic JSON card otherwise;
- a React error boundary wraps every custom part so a renderer bug shows a
  fallback, not a blank thread.

The server already returns `{ error }` with `isError: true`; no tool contract
change is needed.

### 6. Markdown, actions, queue, and grouping

Add `@assistant-ui/react-markdown` with `MarkdownTextPrimitive`, a small code
block component, and safe links (`target="_blank"`/`rel="noreferrer"`). Use
`MessagePrimitive.GroupedParts` to group consecutive tool calls into one
"factory run" card.

Add `ActionBarPrimitive.Copy`, `Reload`, and `Edit`, with `EditComposer` and
`BranchPickerPrimitive`. Enable `unstable_enableMessageQueue` on
`useLocalRuntime` and render `ComposerPrimitive.Queue`/`QueueItemPrimitive`.
Add `ThreadPrimitive.ScrollToBottom` and `AuiIf` running/disabled states.

### 7. Reasoning

The OpenAI adapter parses both `delta.reasoning_content` and `delta.reasoning`,
accumulating a reasoning string and emitting a `reasoning` part. The server
persists and streams it; the UI renders a collapsed `Reasoning` disclosure.
Reasoning never replaces the answer text.

### 8. Scope synchronization

A React context exposes `refreshProjects`, `selectProject`, and
`selectThread`. The `create_project` card calls `selectProject` when it first
receives a successful project result in an unscoped thread, and the runtime's
`onFinish` refreshes the selector. The thread PATCH is used only for unscoped
adoption; selecting another project reloads the per-project thread list and
opens that project's most recent thread or a new one. It never moves the
currently active thread.

The selector continues to use `/api/projects` (the same `Factory`); the
conversation itself stays MCP-driven.

### 9. Accessibility, mobile, and theme

The viewport is a live log (`role="log"`, `aria-live="polite"`) with
`aria-busy` while running. Controls have labels. `ComposerPrimitive.Input` uses
`unstable_insertNewlineOnTouchEnter` and an explicit Send button on touch.
CSS moves to `light-dark()`/`prefers-color-scheme` with both palettes. Tool
status text is not color-only.

### 10. Type safety and tests

Replace `as never` with the library's `ChatModelRunResult` and tool component
types. Add a runtime shape guard for `ChatPart`. Tests:

- **Rust:** conversation store CRUD, thread API, replace-on-turn, restart,
  approval allow/deny/unknown, reasoning parts, no cross-thread leakage.
- **UI:** Vitest + jsdom + Testing Library for tool success/error cards,
  Markdown, approval buttons, queue rendering, and thread list. A Playwright
  smoke test mocks `/api/projects` and `/api/chat` and checks the console.
- **Verify skill:** start a server, create a thread, chat, reload, delete.

## Risks / Trade-offs

- **Approval resumption duplicates messages** → replace-on-turn is idempotent
  and keyed by thread; tests assert one final assistant message per turn.
- **Chat writes share the SQLite mutex** → low volume, WAL, and a bounded
  `busy_timeout`; conversation writes are tested alongside attempt writes.
- **Client-authoritative history can be rewritten** → accepted for trusted
  local use; the approval id is still verified server-side. Auth remains a
  prerequisite for exposure.
- **Branch alternatives are session-only** → documented; the active path is
  durable. A message-tree store is a later change.
- **Markdown XSS** → use the markdown package's sanitized pipeline, no raw HTML,
  and test a `<script>` payload.
- **Thread list adapter API churn** → pin `@assistant-ui/react` and cover the
  adapter with a component test.
- **Separate SQLite connection** → one mutexed connection like `SqliteStore`;
  conversation writes never block the attempt pipeline beyond SQLite's own
  serialization.
- **Playwright in CI** → keep it to one mocked smoke test and cache browsers; if
  the runner cannot install browsers, the component tests remain the gate.

## Migration Plan

The conversation tables are created additively in `workbench.db` on first start
through the existing `CREATE TABLE IF NOT EXISTS` schema. Existing projects and
attempts are not copied or rewritten, and `user_version` stays valid. This is
additive schema creation, not a data migration. Rolling back the image leaves
the unused tables in place; deleting threads removes only conversation rows.

## Open Questions

- Whether to persist branch alternatives after the active-path version ships.
- Whether approval requests need a timeout; none in this change.
- Whether thread titles should use the model instead of the first message; the
  deterministic title is enough for now.
