# Spec Delta

## MODIFIED Requirements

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
