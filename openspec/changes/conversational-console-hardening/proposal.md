# Proposal

## Why

The conversational console works, but real use exposed gaps between "streams a
reply" and a usable assistant-ui surface. A failed tool result is cast to a
success shape, so an error can crash or misreport a card. Replies are Markdown
rendered as plain text. There is no copy, edit, branch, or message queue. A
refresh discards the conversation. Write tools run without confirmation. A
project created in chat is not selected in the header. Reasoning and mobile and
accessibility behavior are unhandled, and the React path has no component
tests.

This change closes those gaps without changing the pipeline or the MCP tool
inventory.

## What Changes

- **Tool rendering:** honor `isError`, validate result shapes, render a dedicated
  error card, and isolate a failing renderer so one bad tool result cannot blank
  the thread.
- **Markdown:** render assistant text as Markdown with code blocks and safe
  links.
- **Conversation controls:** copy, regenerate, edit-and-resend, branch
  navigation, queued steering messages, grouped tool calls, scroll-to-bottom,
  and explicit running/disabled states.
- **Durable history:** store threads and messages in additive tables in the
  existing `$DATA/workbench.db`, expose a thread API, show a per-project thread
  list, rehydrate on reload, associate a thread with a project, and delete
  threads.
- **Per-project threads:** a thread is created inside a project scope, the
  thread list is filtered by the selected project, and switching projects
  switches threads rather than reassigning the active one.
- **Write approvals:** pause before `create_project` and `submit_attempt`,
  stream an approval request, resume on allow, and return a tool error on deny.
- **Scope sync:** refresh the project selector and select a project created by
  the assistant; keep a thread's project association.
- **Reasoning:** stream and render provider reasoning parts when the model
  emits them.
- **Accessibility and mobile:** live-region streaming, labeled controls,
  `aria-busy`, touch-friendly Enter behavior, and light/dark theme support.
- **Type safety and tests:** remove the `as never` casts, add component tests
  for tool cards/actions/Markdown, add a browser smoke test, and update the
  verify skill.

## Capabilities

### New Capabilities

- `conversation-history`: durable threads and messages in `workbench.db`,
  per-project thread lists, thread list and CRUD, project association,
  rehydration, and pending-approval persistence.

### Modified Capabilities

- `chat-surface`: tool result rendering, Markdown, message actions and
  branching, queued messages, approval gates, scope synchronization,
  reasoning, accessibility/mobile/theme, and the removal of the
  "conversations are not persisted" behavior.

## Impact

- **Code:** `ui/` (Markdown package, action/branch/queue primitives, thread
  list, error boundary, context for project sync, tests), `workbench-server`
  (`chat.rs`, `web.rs`, new conversation store and thread routes, approval
  resume), `workbench-core` (chat/thread/approval types), `workbench-adapters`
  (reasoning deltas).
- **Storage:** additive `threads`, `messages`, and `approvals` tables in
  `workbench.db`; existing project and attempt rows are preserved and no data
  is rewritten.
- **Dependencies:** `@assistant-ui/react-markdown`, UI test dependencies.
- **Docs:** architecture, README, verify skill.
- **Non-goals:** browser-side MCP, attachments/voice, auth/multi-tenancy, and a
  model-backed build agent remain out of scope. Approvals reduce write risk but
  do not replace auth.
