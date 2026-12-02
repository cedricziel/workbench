# chat-surface Specification

## Purpose
Turns the factory console into a conversation: a model-driven assistant that
creates projects, submits builds, and reports deployments by calling the same
MCP tools external agents use.

## Requirements

### Requirement: Conversation endpoint

The system SHALL expose `POST /api/chat` accepting a JSON object with a
`messages` array and an optional `project_id`. Each message SHALL have a `role`
of `user` or `assistant` and a `content` array of text or tool-call parts. The
endpoint SHALL reject a malformed body or an empty `messages` array with `400`
and a JSON `error`, and an unknown `project_id` with `404`.

#### Scenario: Accept a user turn

- **WHEN** a client posts `{"messages":[{"role":"user","content":[{"type":"text","text":"build a coffee shop"}]}]}`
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

### Requirement: Streaming response contract

The response SHALL be server-sent events. Each `data:` payload SHALL be a JSON
object containing the cumulative assistant `content` array and a `status` of
`running` or `complete`; the stream SHALL end with `data: [DONE]`. Tool-call
parts SHALL carry `type`, `toolCallId`, `toolName`, `args`, and, once executed,
`result` plus `isError`. The stream SHALL end without `[DONE]` when the client
disconnects.

#### Scenario: Text streams cumulatively

- **WHEN** the model produces a reply in several chunks
- **THEN** each event contains all text produced so far
- **AND** the final event has status `complete` before `[DONE]`

#### Scenario: Tool calls appear in the message

- **WHEN** the model calls `create_project`
- **THEN** the streamed content includes a `tool-call` part with its args
- **AND** a later event for the same `toolCallId` includes the result

#### Scenario: Client disconnect cancels the run

- **WHEN** the client closes the connection mid-stream
- **THEN** the server aborts the upstream model request
- **AND** no further tool calls are started

### Requirement: One MCP tool inventory

The assistant SHALL be offered exactly the tools returned by the MCP
`tools/list` response and SHALL execute every tool call through the same MCP
tool dispatch as the stdio and HTTP transports. The endpoint SHALL NOT accept
tool definitions, tool names, or tool arguments from the request body beyond
the model's own calls, and SHALL NOT define chat-only tools.

#### Scenario: Inventory comes from MCP

- **WHEN** a conversation run starts
- **THEN** the tool schemas given to the model equal the MCP `tools/list`
  inventory

#### Scenario: Tool effects match external agents

- **WHEN** the model calls `create_project` from the chat and an external MCP
  client calls `create_project` with the same arguments
- **THEN** both calls produce the same project shape and storage effect

#### Scenario: Client cannot inject tools

- **WHEN** a client adds a `tools` field or an unknown tool-call part to the
  request body
- **THEN** the server ignores it
- **AND** the model still sees only the MCP inventory

### Requirement: Bounded tool loop

The assistant SHALL run at most eight model turns per request, counting each
round of tool calls. On reaching the limit the stream SHALL end with a text
part explaining that the run stopped, rather than starting another turn. A tool
error SHALL be returned to the model as an error result and SHALL NOT abort the
run.

#### Scenario: Tool errors are recoverable

- **WHEN** a tool call returns `isError` true
- **THEN** the error result is added to the conversation
- **AND** the model gets another turn

#### Scenario: Loop is bounded

- **WHEN** the model keeps calling tools for eight rounds
- **THEN** the stream ends with an explanatory text part
- **AND** no ninth model turn is requested

### Requirement: Project-scoped conversation

When `project_id` is present, the assistant's instructions SHALL name that
project and its slug, and attempts submitted in the conversation SHALL target
it. When absent, the assistant SHALL resolve a project with `list_projects` or
`get_project`, or create one, before submitting an attempt.

#### Scenario: Scoped attempt targets the selected project

- **WHEN** a conversation is started with a valid `project_id` and the user
  says "add a contact page"
- **THEN** the resulting `submit_attempt` call uses that project id

#### Scenario: Unscoped request resolves a project first

- **WHEN** no `project_id` is supplied and the user asks to build something
- **THEN** the assistant creates or finds a project before submitting an
  attempt

### Requirement: Model configuration and failure

The system SHALL read the model base URL, model name, and API key from the
environment. With no model configured, `POST /api/chat` SHALL return `503` and
a JSON `error` without calling any tool. If the model is unreachable before any
content streams, the endpoint SHALL return `502`; a failure after streaming
starts SHALL send an `error` event and end the stream. The API key SHALL NOT
appear in any response, log line, or streamed event.

#### Scenario: No model configured

- **WHEN** the server runs without model configuration
- **THEN** `POST /api/chat` returns `503` with a JSON `error`

#### Scenario: Upstream model failure

- **WHEN** the model provider returns an error after the stream has started
- **THEN** the client receives an `error` event
- **AND** the stream ends without `[DONE]`

### Requirement: Conversation UI

`GET /` SHALL serve the console shell with `Overview`, `Board`, and `Chat`
destinations, with `Overview` active on load. The `Chat` destination SHALL
render a thread, a composer, a cancel control, and use the shell's selected
project as its scope. It SHALL render streamed text and a card for every tool
call: project cards for `create_project`, `list_projects`, and `get_project`;
attempt cards for `submit_attempt`, `list_attempts`, `get_attempt`, and
`wait_for_attempt`, showing stage, logs, error, and the deployment URL when
present. Submitting an empty prompt SHALL be disabled, and endpoint or stream
errors SHALL be shown in the thread.

#### Scenario: Build from chat

- **WHEN** a user selects the Chat destination, sends "build a coffee shop", and
  the assistant creates a project and submits an attempt
- **THEN** the thread shows a project card and an attempt card
- **AND** the attempt card updates to show the terminal stage and deployment URL

#### Scenario: Chat is a destination

- **WHEN** a user opens the console root
- **THEN** the Overview destination is active
- **WHEN** the user activates Chat
- **THEN** the conversation thread and composer are shown
- **AND** the selected project is unchanged

#### Scenario: Cancel a run

- **WHEN** a user presses cancel while the assistant is streaming
- **THEN** the client closes the request
- **AND** the thread stops updating and remains usable

#### Scenario: Project scope selector

- **WHEN** a user selects a project in the shared sidebar and sends a prompt in
  Chat
- **THEN** the request includes that project's id

### Requirement: Deployed apps are linked, not embedded

The UI SHALL open a deployment URL as a separate navigation target and SHALL
NOT embed a deployed app in a same-origin iframe.

#### Scenario: Deployment link opens separately

- **WHEN** an attempt card shows a deployment URL and the user activates it
- **THEN** the app opens as a top-level navigation
- **AND** no generated app runs inside the console document

### Requirement: Conversations are not persisted

The server SHALL NOT store conversation messages. Refreshing the page SHALL
clear the thread while projects and attempts remain available through the MCP
tools.

#### Scenario: Refresh loses chat, keeps factory state

- **WHEN** a user refreshes after a conversation created a project and an
  attempt
- **THEN** the thread is empty
- **AND** `list_projects` and `list_attempts` still return the created records
