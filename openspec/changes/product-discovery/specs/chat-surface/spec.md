# Spec Delta

## MODIFIED Requirements

### Requirement: Conversation UI

`GET /` SHALL serve a chat application with a thread, a message composer, a
cancel control, a project scope selector, and a thread list scoped to the
selected project. Assistant text SHALL render as Markdown with code blocks and
links that open top-level. It SHALL render a card for every tool call: project
cards for `create_project`, `list_projects`, and `get_project`; attempt cards
for `submit_attempt`, `list_attempts`, `get_attempt`, and `wait_for_attempt`,
showing stage, logs, error, and the deployment URL when present; and discovery
cards for `get_discovery`, `search_personas` and `write_discovery`.

A discovery write card SHALL list each operation in the batch with its target,
SHALL present the tool's approval decision under the write-tool approval gate,
and SHALL state that the records become unapproved working set. A failed tool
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

#### Scenario: A discovery batch is visible

- **WHEN** the assistant calls `write_discovery` with two personas and one story
- **THEN** the thread shows one discovery card listing the three operations and
  their targets
- **AND** the card asks the person to allow or deny the batch

#### Scenario: A failed batch is not reported as saved

- **WHEN** `write_discovery` returns an error
- **THEN** the card shows the failed operation and its error
- **AND** the assistant's reply does not say the records were saved

## ADDED Requirements

### Requirement: Discovery maintenance in conversation

The assistant SHALL maintain discovery records through `get_discovery`,
`search_personas` and `write_discovery`, and SHALL NOT claim that a persona,
story or job was recorded without a successful tool result.

The system prompt SHALL name those tools, SHALL describe the loop of reading the
working set and writing changes in one batch, and SHALL carry a roster summary
for the selected project rather than the whole org library. The assistant SHALL
use `search_personas` when it needs a persona that is not on the roster.

#### Scenario: One batch per turn

- **WHEN** a conversation turn reveals a new persona and a new story
- **THEN** the assistant calls `write_discovery` once with both operations
- **AND** the thread shows one discovery card

#### Scenario: The roster summary is scoped

- **WHEN** a conversation runs with a selected project
- **THEN** the prompt names the personas on that project's roster
- **AND** it does not carry personas from other projects
