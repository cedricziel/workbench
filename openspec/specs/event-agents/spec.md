# event-agents Specification

## Purpose
Defines event-driven agents: named agent definitions with packaged skills,
triggers that map a normalized webhook event to an agent and prompt, durable
runs, the run executor and its tools, and the forge comment action.

## Requirements

### Requirement: Agent definitions

The system SHALL store named agent definitions. An agent SHALL have a name, a
description, a system prompt, a non-empty list of built-in tool names, a list of
skill names, and a maximum turn count. Names SHALL be lowercase ASCII,
hyphen-separated, at most 48 characters, unique, and immutable after creation.
The tool list SHALL contain only supported tool names and no duplicates. The
skill list SHALL contain at most 16 existing skill names. The maximum turn count
SHALL be between 1 and 16 and SHALL default to 8. Referenced skills SHALL exist.
The system prompt SHALL be at most 64 KiB.

#### Scenario: Create an agent

- **WHEN** an authenticated client posts a valid agent definition
- **THEN** the response is `201` with the agent including its timestamps
- **AND** `GET /api/agents` lists it

#### Scenario: Invalid agent definitions are rejected

- **WHEN** a definition has an empty name, an unknown tool, a missing skill, or a
  turn count outside 1–16
- **THEN** the response is `400` with a JSON error
- **AND** no agent is stored

#### Scenario: Names are immutable

- **WHEN** a client patches an agent at `/api/agents/{name}`
- **THEN** the name, creation time, and idempotent identity fields are unchanged
- **AND** only the mutable fields are updated

### Requirement: Skill definitions

The system SHALL store named skills. A skill SHALL have a lowercase
hyphen-separated name of at most 48 characters, a non-empty description, and a
non-empty Markdown body of at most 64 KiB. Names SHALL be unique and immutable.
Deleting a skill that an agent references SHALL return `409`.

#### Scenario: Create a skill

- **WHEN** an authenticated client posts a valid skill
- **THEN** the response is `201` with the skill including its timestamps
- **AND** an agent that lists the skill can be created

#### Scenario: A referenced skill cannot be deleted

- **WHEN** an agent references a skill and the client deletes that skill
- **THEN** the response is `409` with a JSON error
- **AND** the skill remains readable

#### Scenario: Oversized skill bodies are rejected

- **WHEN** a skill body exceeds 64 KiB
- **THEN** the response is `400`
- **AND** no skill is stored

### Requirement: Triggers

The system SHALL store triggers. A trigger SHALL have a UUID, a unique name, an
existing agent name, a provider of `forgejo` or `github`, an event kind of
`pull_request`, `issue`, `issue_comment`, `pull_request_comment`, or `push`, a
list of actions, a list of repository patterns, a prompt template, and an enabled
flag. An empty action list SHALL match any action. An empty repository list SHALL
match any repository in the owner scope; otherwise at most 16 case-insensitive
glob patterns SHALL be matched against the repository's `owner/name`, with `*`
matching any run of characters. The prompt template SHALL be at most 8 KiB and
SHALL only use the placeholders `{{repository}}`, `{{full_name}}`, `{{number}}`,
`{{title}}`, `{{body}}`, `{{actor}}`, `{{url}}`, `{{action}}`, `{{head_sha}}`,
and `{{ref}}`. An unknown placeholder SHALL be rejected when the trigger is
saved. Deleting an agent that a trigger references SHALL return `409`.

#### Scenario: Create a trigger

- **WHEN** an authenticated client posts a trigger naming an existing agent and
  a supported provider and event
- **THEN** the response is `201` with the trigger
- **AND** `GET /api/triggers` lists it

#### Scenario: A trigger scopes to repositories

- **WHEN** a trigger lists `acme/app-*`
- **THEN** deliveries for `acme/app-web` and `acme/app-api` match
- **AND** a delivery for `acme/docs` does not match

#### Scenario: Invalid repository patterns are rejected

- **WHEN** a trigger lists more than 16 patterns or a pattern containing
  whitespace
- **THEN** the response is `400`
- **AND** no trigger is stored

#### Scenario: Unknown placeholders are rejected

- **WHEN** a trigger prompt contains `{{secret}}` or a misspelled placeholder
- **THEN** the response is `400` with an error naming the placeholder
- **AND** no trigger is stored

#### Scenario: An unknown agent is rejected

- **WHEN** a trigger names an agent that does not exist
- **THEN** the response is `400`
- **AND** no trigger is stored

#### Scenario: A referenced agent cannot be deleted

- **WHEN** a trigger references an agent and the client deletes that agent
- **THEN** the response is `409`
- **AND** the agent remains readable

#### Scenario: Disabled triggers do not match

- **WHEN** a matching disabled trigger and no matching enabled trigger exist
- **THEN** the delivery is ignored

### Requirement: Trigger matching and prompt rendering

For each normalized event the system SHALL select the first enabled trigger, in
creation order, whose provider, event, action, and repository pattern match; an
empty action list matches any action and an empty repository list matches any
repository. It SHALL render the prompt template with the event values.
A placeholder that resolves to a missing value SHALL fail dispatch with
`trigger requires <field>` and SHALL NOT create a run.

#### Scenario: The first matching trigger wins

- **WHEN** two enabled triggers match an event
- **THEN** only the earlier one creates a run

#### Scenario: A missing value fails dispatch

- **WHEN** a trigger for `issues` uses `{{head_sha}}` and the event has no head SHA
- **THEN** the delivery is stored as `failed` with a reason naming the field
- **AND** no run is created

#### Scenario: Rendering uses event values

- **WHEN** a trigger prompt uses `{{full_name}}`, `{{number}}`, and `{{actor}}`
- **THEN** the run prompt contains the repository full name, the number, and the
  actor from the delivery

### Requirement: Durable agent runs

The system SHALL store agent runs with an id, delivery id, agent, trigger name,
status, repository, number, head SHA, prompt, logs, output, error, and
timestamps. Statuses SHALL be `queued`, `running`, `succeeded`, and `failed`.
A run SHALL be created `queued` with a log line when dispatch succeeds, move to
`running` when the executor starts, and end in `succeeded` or `failed`. Runs
SHALL be listed newest first and readable by id. Non-terminal runs SHALL NOT
count as successful work.

#### Scenario: A run records its lifecycle

- **WHEN** a delivery matches a trigger and the model is configured
- **THEN** a run is created with status `queued`
- **AND** it becomes `running` and then `succeeded` or `failed`
- **AND** its logs record each transition

#### Scenario: Runs survive a restart

- **WHEN** a run reaches `succeeded` and the server restarts on the same data
  directory
- **THEN** `GET /api/runs/:id` returns the same status, output, and logs

#### Scenario: An unsupported event kind cannot start a run

- **WHEN** a delivery normalizes to an unsupported kind
- **THEN** no run is created

### Requirement: Runs can be read but not started directly

The system SHALL expose `GET /api/runs` and `GET /api/runs/:id`. It SHALL NOT
expose an endpoint that starts a run from arbitrary input; runs are created only
by a matching webhook delivery. Unknown run ids SHALL return `404`.

#### Scenario: List runs

- **WHEN** two runs exist for different agents
- **THEN** `GET /api/runs` returns both newest first

#### Scenario: Read an unknown run

- **WHEN** a client requests a run id that does not exist
- **THEN** the response is `404` with a JSON error

### Requirement: Run recovery after restart

On startup the system SHALL mark every run in `queued` or `running` as `failed`
with an error stating that the run was interrupted by a restart, and SHALL
append a log line recording the interruption. Terminal runs SHALL be unchanged.

#### Scenario: An interrupted run becomes failed

- **WHEN** a run is stored in `running` and the server restarts
- **THEN** its status is `failed`
- **AND** its error states that it was interrupted by a restart
- **AND** its log contains an interruption entry

#### Scenario: Terminal runs are untouched

- **WHEN** a run is already `succeeded` or `failed` and the server restarts
- **THEN** its status, output, error, and logs are unchanged

### Requirement: Run executor tools

The run executor SHALL expose only the tools named by the agent definition,
drawn from `list_files`, `read_file`, `search`, `git_diff`, and `post_comment`.
`list_files` SHALL return at most 400 relative paths and SHALL exclude `.git`.
`read_file` SHALL return at most 256 KiB and 4000 lines. `search` SHALL perform a
literal, case-sensitive match and return at most 200 matches. `git_diff` SHALL
return at most 256 KiB of the base-to-head patch. `post_comment` SHALL accept a
body of at most 64 KiB and SHALL post it to the event's issue or pull request.
Truncation SHALL be marked in the result. `post_comment` SHALL be unavailable
when the event has no issue or pull-request number.

#### Scenario: Only allowed tools are advertised

- **WHEN** an agent lists `read_file` and `post_comment`
- **THEN** the model is offered exactly those two tools
- **AND** a call to any other tool is rejected

#### Scenario: File content is confined

- **WHEN** a tool path is absolute, contains `..`, or resolves through a symlink
  outside the run checkout
- **THEN** the tool returns an error
- **AND** no file outside the checkout is read

#### Scenario: Tool output is capped

- **WHEN** a file or diff exceeds its limit
- **THEN** the result is truncated with an explicit marker
- **AND** the run continues

#### Scenario: The agent posts a review comment

- **WHEN** the model calls `post_comment` with review text on a pull-request
  event
- **THEN** the comment is posted to that pull request
- **AND** the run logs the action

#### Scenario: A push event cannot be commented on

- **WHEN** the event is a push and the model calls `post_comment`
- **THEN** the tool returns an error
- **AND** the run remains free to finish without a comment

### Requirement: Prompt composition and budgets

The run's system prompt SHALL contain the agent's system prompt, a summary of
the event, and the body of each listed skill. The rendered trigger prompt SHALL
be the user message. The executor SHALL stop at the agent's maximum turn count,
at the configured wall-clock budget (`WORKBENCH_RUN_TIMEOUT`, default 600
seconds), or when the model requests no tool calls. The final assistant text
SHALL be stored as the run output and SHALL NOT be posted automatically.

#### Scenario: Skills are included

- **WHEN** an agent lists a skill with a body
- **THEN** the body appears in the system prompt for that run
- **AND** a skill not listed by the agent does not appear

#### Scenario: The turn budget is enforced

- **WHEN** the model requests tool calls on every turn
- **THEN** the executor stops after the agent's maximum turn count
- **AND** the run records that the budget was reached

#### Scenario: The wall-clock budget is enforced

- **WHEN** a model turn exceeds `WORKBENCH_RUN_TIMEOUT`
- **THEN** the run fails with a timeout error
- **AND** the failure is recorded on the run

#### Scenario: Output is not posted implicitly

- **WHEN** the model produces final text without calling `post_comment`
- **THEN** the text is stored on the run
- **AND** nothing is posted to the forge

### Requirement: Run workspace

A run SHALL execute in a fresh checkout under
`$WORKBENCH_DATA_DIR/runs/<run-id>/`. For a pull request the executor SHALL
check out the pull request head (fetching the provider's pull ref) and SHALL
compute a base-to-head diff. For an issue or comment it SHALL check out the
default branch. For a push it SHALL check out the pushed commit. Clone URLs
SHALL be built from configuration and the normalized owner/name, never from a
payload field. Credentials SHALL NOT appear in the clone URL, argv, or
`.git/config`.

#### Scenario: Pull-request head is checked out

- **WHEN** a run starts for a pull request
- **THEN** the checkout is at the pull request's head commit
- **AND** `git_diff` reflects the base-to-head change

#### Scenario: Unrelated payload URLs are ignored

- **WHEN** a signed payload names a clone URL for another host
- **THEN** the executor clones from the configured forge host and owner/name

#### Scenario: A clone failure fails the run

- **WHEN** the repository cannot be cloned or the pull ref cannot be fetched
- **THEN** the run ends `failed` with the git error recorded
- **AND** no model call is made

### Requirement: Forge comment clients

The system SHALL post comments through a provider boundary with adapters for
Forgejo and GitHub. The Forgejo client SHALL use the configured host, owner, and
token. The GitHub client SHALL use `WORKBENCH_GITHUB_TOKEN` and
`WORKBENCH_GITHUB_API_URL`. Tokens SHALL travel only in authorization headers
and SHALL NOT appear in errors, logs, or responses.

#### Scenario: Forgejo comment

- **WHEN** a run on a Forgejo pull request calls `post_comment`
- **THEN** the client posts the body to that repository's issue-comment endpoint
- **AND** the request carries the token in its authorization header

#### Scenario: GitHub comment

- **WHEN** a run on a GitHub pull request calls `post_comment`
- **THEN** the client posts the body to that repository's issue-comment endpoint
- **AND** the request carries the token in its authorization header

#### Scenario: Comment failure is visible

- **WHEN** the forge rejects the comment
- **THEN** the tool returns an error to the model
- **AND** the error text contains no token

### Requirement: Run observability

Each run SHALL record log lines for enqueue, start, each tool call with its
outcome, each posted comment, completion, and failure. Logs SHALL NOT contain
webhook secrets, forge tokens, or the full raw delivery payload.

#### Scenario: A successful run is auditable

- **WHEN** a review run succeeds
- **THEN** its logs show the start, tool calls, the posted comment, and success
- **AND** no secret appears in the logs
