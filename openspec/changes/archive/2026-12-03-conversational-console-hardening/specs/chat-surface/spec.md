# Spec Delta

## MODIFIED Requirements

### Requirement: Conversation endpoint

The system SHALL expose `POST /api/chat` accepting a JSON object with a
`thread_id`, a `messages` array, and an optional `project_id`. Each message
SHALL have a `role` of `user` or `assistant` and a `content` array of text,
tool-call, or reasoning parts. The thread SHALL exist. A scoped thread's project
SHALL be authoritative: when `project_id` is omitted the thread's project is
used, and a supplied `project_id` that differs SHALL return `409`. An unscoped
thread MAY adopt the supplied project. The endpoint SHALL reject a malformed
body, an empty `messages` array, or a missing `thread_id` with `400`; an unknown
thread or project SHALL return `404`.

#### Scenario: Accept a user turn

- **WHEN** a client posts a valid `thread_id` and a user message with
  `{"type":"text","text":"build a coffee shop"}`
- **THEN** the response is `200` with `text/event-stream`
- **AND** the body streams assistant content until a `[DONE]` event

#### Scenario: Reject a malformed body

- **WHEN** a client posts `{"messages":[]}` or a message without a valid role
- **THEN** the response is `400` with a JSON `error`
- **AND** no model call is made

#### Scenario: Reject an unknown project scope

- **WHEN** a client posts a valid body with a `project_id` that does not exist
- **THEN** the response is `404` with a JSON `error`
- **AND** no model call is made

#### Scenario: Reject an unknown thread

- **WHEN** a client posts a valid body with a `thread_id` that does not exist
- **THEN** the response is `404` with a JSON `error`
- **AND** no model call is made

#### Scenario: Thread scope is authoritative

- **WHEN** a thread is associated with project A and a request omits
  `project_id`
- **THEN** the assistant uses project A

#### Scenario: A request cannot cross project scopes

- **WHEN** a thread is associated with project A and the request supplies
  project B
- **THEN** the response is `409`
- **AND** no model call is made

### Requirement: Streaming response contract

The response SHALL be server-sent events. Each `data:` payload SHALL be a JSON
object containing the cumulative assistant `content` array and a `status` of
`running`, `requires_action`, or `complete`; a completed stream SHALL end with
`data: [DONE]`. Tool-call parts SHALL carry `type`, `toolCallId`, `toolName`,
`args`, and, once executed, `result` plus `isError`. A tool-call part awaiting
permission SHALL carry `approval` with an `id`. Reasoning parts SHALL carry
`type: "reasoning"` and `text`. The stream SHALL end without `[DONE]` when the
client disconnects.

#### Scenario: Text streams cumulatively

- **WHEN** the model produces a reply in several chunks
- **THEN** each event contains all text produced so far
- **AND** the final event has status `complete` before `[DONE]`

#### Scenario: Tool calls appear in the message

- **WHEN** the model calls `list_projects`
- **THEN** the streamed content includes a `tool-call` part with its args
- **AND** a later event for the same `toolCallId` includes the result

#### Scenario: Reasoning streams when emitted

- **WHEN** the model emits a reasoning delta
- **THEN** the streamed content includes a `reasoning` part with the text so far

#### Scenario: Approval pauses the run

- **WHEN** the model calls a write tool
- **THEN** the stream emits a `tool-call` part with an `approval.id`
- **AND** its status is `requires_action`
- **AND** no write is performed before a decision

#### Scenario: Client disconnect cancels the run

- **WHEN** the client closes the connection mid-stream
- **THEN** the server aborts the upstream model request
- **AND** no further tool calls are started

### Requirement: Project-scoped conversation

A thread SHALL have an optional project association. When a thread is scoped,
the assistant's instructions SHALL name that project and its slug, and attempts
submitted in the thread SHALL target it. When no project is associated, the
assistant SHALL resolve a project with `list_projects` or `get_project`, or
create one, before submitting an attempt. A project created during the thread
SHALL become the thread's association.

#### Scenario: Scoped attempt targets the selected project

- **WHEN** a thread is associated with a valid project and the user says
  "add a contact page"
- **THEN** the resulting `submit_attempt` call uses that project id

#### Scenario: Unscoped request resolves a project first

- **WHEN** no project is associated and the user asks to build something
- **THEN** the assistant creates or finds a project before submitting an
  attempt

#### Scenario: Created project becomes the thread scope

- **WHEN** the assistant creates a project in an unscoped thread
- **THEN** the thread's project association is set to that project

### Requirement: Conversation UI

`GET /` SHALL serve a chat application with a thread, a message composer, a
cancel control, a project scope selector, and a thread list scoped to the
selected project. Assistant text SHALL render as Markdown with code blocks and
links that open top-level. It SHALL render a card for every tool call: project
cards for `create_project`, `list_projects`, and `get_project`; attempt cards
for `submit_attempt`, `list_attempts`, `get_attempt`, and `wait_for_attempt`,
showing stage, logs, error, and the deployment URL when present. A failed tool
call SHALL render an error card instead of a success card. Empty prompts SHALL
be disabled, endpoint or stream errors SHALL be shown in the thread, and a
failing tool renderer SHALL NOT blank the rest of the thread.

#### Scenario: Chat is a destination

- **WHEN** a user opens the console root
- **THEN** the Overview destination is active
- **WHEN** the user activates Chat
- **THEN** the conversation thread and composer are shown
- **AND** the selected project is unchanged

#### Scenario: Build from chat

- **WHEN** a user sends "build a coffee shop" and the assistant creates a
  project and submits an attempt
- **THEN** the thread shows a project card and an attempt card
- **AND** the attempt card updates to show the terminal stage and deployment URL

#### Scenario: Failed tool call is readable

- **WHEN** `get_project` returns `isError` true
- **THEN** the thread shows an error card with the tool's message
- **AND** no blank project card or undefined URL is shown

#### Scenario: Cancel a run

- **WHEN** a user presses cancel while the assistant is streaming
- **THEN** the client closes the request
- **AND** the thread stops updating and remains usable

#### Scenario: Project scope selector

- **WHEN** a user selects a project in the scope selector and sends a prompt
- **THEN** the thread is associated with that project

#### Scenario: Thread list follows the project

- **WHEN** a project is selected
- **THEN** the thread list shows that project's threads
- **AND** a thread started from the list is associated with that project

### Requirement: Bounded tool loop

The assistant SHALL run at most eight model turns per user turn, counting each
round of tool calls and each approval resumption across requests. On reaching
the limit the stream SHALL end with a text part explaining that the run stopped,
rather than starting another turn. A tool error SHALL be returned to the model
as an error result and SHALL NOT abort the run.

#### Scenario: Tool errors are recoverable

- **WHEN** a tool call returns `isError` true
- **THEN** the error result is added to the conversation
- **AND** the model gets another turn

#### Scenario: Loop is bounded

- **WHEN** the model keeps calling tools for eight rounds
- **THEN** the stream ends with an explanatory text part
- **AND** no ninth model turn is requested

#### Scenario: Approval resumptions count

- **WHEN** a run pauses for approval and resumes
- **THEN** the resumption counts toward the eight-turn limit

## REMOVED Requirements

### Requirement: Conversations are not persisted

**Reason**: Threads and messages are now durable so a refresh, restart, or
thread switch does not lose the conversation, and pending approvals survive.

**Migration**: Existing in-memory conversations are discarded. Persistence adds
conversation tables to the existing Postgres schema; its projects and attempts
are preserved and no data is rewritten.

## ADDED Requirements

### Requirement: Tool result rendering

The UI SHALL inspect a tool call's `isError` and validate the result shape
before rendering a typed card. A failed write or read SHALL render an error card
containing the tool's message, argument summary, and tool name. An unrecognized
success shape SHALL render the generic JSON card rather than a partial typed
card.

#### Scenario: Failed submit is an error card

- **WHEN** `submit_attempt` returns `isError` true
- **THEN** the attempt card is replaced by an error card
- **AND** the error text is visible

#### Scenario: Unexpected success shape falls back

- **WHEN** a tool returns an object that does not match its card's expected
  fields
- **THEN** the generic JSON card renders
- **AND** no renderer throws

### Requirement: Renderer isolation

A custom tool or message renderer that throws SHALL be contained by an error
boundary that renders a fallback card for that part and leaves the rest of the
thread usable.

#### Scenario: One bad card does not blank the thread

- **WHEN** a tool renderer throws for one part
- **THEN** a fallback card is shown for that part
- **AND** subsequent messages and the composer remain usable

### Requirement: Markdown and safe rich text

Assistant text SHALL render as Markdown with paragraphs, lists, emphasis,
inline code, fenced code blocks, and links. Raw HTML in model text SHALL NOT be
executed. Links SHALL open as top-level navigation.

#### Scenario: Markdown reply renders

- **WHEN** the model replies with `**live**` and a fenced code block
- **THEN** the emphasis and code block render as formatted content

#### Scenario: Raw HTML is inert

- **WHEN** model text contains a `<script>` element
- **THEN** no script executes
- **AND** the text is shown as content

### Requirement: Message actions and branching

Assistant messages SHALL offer copy, regenerate, and edit controls. Editing a
user message SHALL resend from that point. Regenerating SHALL create a branch,
and the UI SHALL allow navigating between branches.

#### Scenario: Copy a deployment URL

- **WHEN** a user activates copy on an assistant message
- **THEN** the message text is copied to the clipboard

#### Scenario: Regenerate creates a branch

- **WHEN** a user regenerates an assistant reply
- **THEN** a new reply is generated
- **AND** the previous reply remains reachable through branch navigation

### Requirement: Queued messages

The composer SHALL remain usable while a run is active. A message sent during a
run SHALL be queued and sent when the run settles, unless the user explicitly
cancels it.

#### Scenario: Queued follow-up is sent

- **WHEN** a user sends a second message while the assistant is streaming
- **THEN** the message appears as queued
- **AND** it is sent after the current run completes

### Requirement: Write-tool approval gates

Before executing a tool whose MCP annotations mark it as a write, the server
SHALL pause the run and request approval. The request SHALL identify the
approval, tool, and arguments. The server SHALL execute the tool only after an
allow decision and SHALL return a tool error to the model on deny. A pending
approval SHALL be persisted with its thread and SHALL survive a reload.

#### Scenario: Allow a project creation

- **WHEN** the model calls `create_project` and the user allows it
- **THEN** the project is created
- **AND** the run continues after the project result

#### Scenario: Deny a build

- **WHEN** the model calls `submit_attempt` and the user denies it
- **THEN** no attempt is created
- **AND** the model receives a declined tool result and may respond

#### Scenario: Pending approval survives reload

- **WHEN** a thread with a pending approval is reloaded
- **THEN** the approval is still shown
- **AND** no write has been performed

### Requirement: Project scope synchronization

The project selector SHALL refresh after a run that changes projects. A project
created by the assistant in an unscoped thread SHALL become selected and
associated with that thread without a manual refresh. Selecting a different
project SHALL filter the thread list to that project and open its most recent
thread or a new one; it SHALL NOT reassign the active thread.

#### Scenario: Created project is selected

- **WHEN** the assistant creates a project from an unscoped thread
- **THEN** the selector lists it
- **AND** the thread is associated with it

#### Scenario: Switching projects switches threads

- **WHEN** the user selects project B while an A-scoped thread is active
- **THEN** the A thread remains associated with A
- **AND** the console shows B's threads and opens a B-scoped thread

### Requirement: Accessible, responsive console

The console SHALL announce streaming updates to assistive technology, label its
controls, expose a busy state while a run is active, and provide a scroll-to-
bottom control. The composer SHALL insert a newline on Enter on touch-primary
devices and submit on a button. The console SHALL support light and dark color
schemes.

#### Scenario: Streaming is announced

- **WHEN** the assistant streams a reply
- **THEN** the message region is marked live and busy
- **AND** the busy state clears when the run completes

#### Scenario: Touch Enter inserts a newline

- **WHEN** a touch-primary device user presses Enter in the composer
- **THEN** a newline is inserted rather than sending

### Requirement: Reasoning display

When the model emits reasoning, the UI SHALL render it in a collapsed
disclosure separate from the answer text.

#### Scenario: Reasoning is available but collapsed

- **WHEN** a message contains a reasoning part
- **THEN** a reasoning disclosure is shown
- **AND** the answer text remains the primary content
