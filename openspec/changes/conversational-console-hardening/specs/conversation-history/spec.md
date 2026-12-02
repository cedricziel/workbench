# Spec Delta

## Purpose

Makes conversations durable: threads and messages survive reloads and restarts,
can be listed per project, renamed, scoped to a project, and deleted, alongside
projects and attempts in the same durable database.

## ADDED Requirements

### Requirement: Durable thread and message storage

The system SHALL store conversation threads, messages, and approvals in additive
tables in `$WORKBENCH_DATA_DIR/workbench.db`. Existing project and attempt rows
SHALL be preserved and SHALL NOT be rewritten. A thread SHALL have an id, title,
optional project id, and created/updated timestamps. A message SHALL have an id,
thread id, role, content parts, status, and created timestamp. The thread's
project id SHALL reference `projects(id)` with `ON DELETE SET NULL`.

#### Scenario: Conversations survive a restart

- **WHEN** a thread has messages and the server restarts on the same data
  directory
- **THEN** `GET /api/threads` still lists the thread
- **AND** `GET /api/threads/:id` returns its messages in order

#### Scenario: Existing factory rows are preserved

- **WHEN** the conversation tables are created on a data directory that already
  has projects and attempts
- **THEN** the existing project and attempt rows are unchanged
- **AND** no project or attempt is copied or rewritten

### Requirement: Thread API

The system SHALL expose:

- `GET /api/threads` returning threads newest first, optionally filtered by
  `project_id`
- `POST /api/threads` accepting an optional `title` and `project_id`, returning
  `201` with the thread
- `GET /api/threads/:id` returning one thread with its messages
- `PATCH /api/threads/:id` accepting an optional `title` and `project_id`
- `DELETE /api/threads/:id` returning `204`

A `project_id` filter SHALL return only threads associated with that project.
A `PATCH` may set `project_id` only when the thread is unscoped (adoption) or
the value is unchanged; moving a scoped thread to a different project SHALL
return `409`. Malformed bodies SHALL return `400`; unknown ids or projects SHALL
return `404`.

#### Scenario: Create and list a thread

- **WHEN** a client posts `{"title":"Coffee shop"}` to `/api/threads`
- **THEN** the response is `201` with a UUID thread
- **AND** `GET /api/threads` includes it first

#### Scenario: List threads for one project

- **WHEN** two projects each have a thread
- **THEN** `GET /api/threads?project_id=<project-a>` returns only project A's
  thread

#### Scenario: Rename a thread

- **WHEN** a client patches a thread with a new title
- **THEN** the thread returns the new title

#### Scenario: A scoped thread cannot move

- **WHEN** a client patches a thread associated with project A to project B
- **THEN** the response is `409`
- **AND** the thread still belongs to project A

#### Scenario: Delete a thread

- **WHEN** a client deletes an existing thread
- **THEN** the response is `204`
- **AND** its messages are no longer returned
- **AND** its project and attempts still exist

### Requirement: Message recording and rehydration

The chat endpoint SHALL persist the thread's active message path, including the
user message and the assistant message. The assistant message SHALL retain
text, tool-call, approval, and reasoning parts, its status, and its final
result. A run interrupted by a client disconnect SHALL be persisted as
`incomplete` rather than lost. Loading a thread SHALL return enough content to
restore the conversation without replaying the model.

#### Scenario: Reload restores the conversation

- **WHEN** a user sends a message, receives a reply, and reloads the thread
- **THEN** the original user message and assistant reply are shown
- **AND** the tool cards retain their results

#### Scenario: Disconnect keeps a partial reply

- **WHEN** the client disconnects while the assistant is streaming
- **THEN** the partial assistant message is stored with status `incomplete`
- **AND** reopening the thread shows it

#### Scenario: Pending approval is restored

- **WHEN** a thread is paused on an approval and the server restarts
- **THEN** the approval is still pending
- **AND** no write was performed

### Requirement: Thread titles

A thread created without a title SHALL derive one from the first user message,
trimmed to at most 60 characters, or use `New conversation` when that message is
empty. A title SHALL be editable through `PATCH /api/threads/:id`.

#### Scenario: First message names the thread

- **WHEN** a thread is created without a title and the user sends
  "build a coffee shop"
- **THEN** the thread title is derived from that text

#### Scenario: Explicit title is kept

- **WHEN** a thread is created with `{"title":"Launch"}` and later receives a
  message
- **THEN** the title remains `Launch`

### Requirement: Thread isolation and ordering

Messages SHALL belong to exactly one thread. Listing a thread SHALL NOT return
another thread's messages. Threads SHALL be ordered by most recently updated.
Deleting a thread SHALL delete only its messages.

#### Scenario: Messages do not leak between threads

- **WHEN** two threads each have messages
- **THEN** `GET /api/threads/:id` for one returns only its own messages

#### Scenario: Recent threads come first

- **WHEN** two threads receive messages in sequence
- **THEN** `GET /api/threads` lists the more recently updated thread first

### Requirement: Per-project thread scoping

A thread list SHALL be able to be scoped to one project. Creating a thread from a
project-scoped console SHALL store that project id. The unscoped list SHALL
contain only threads without a project. Switching the console's project SHALL
show that project's threads and SHALL NOT reassign the previously active
thread.

#### Scenario: Project view shows only its threads

- **WHEN** project A and project B each have a thread
- **THEN** the project A view lists only the A thread
- **AND** the unscoped view lists neither

#### Scenario: New thread inherits the project

- **WHEN** a user starts a thread while project A is selected
- **THEN** the thread is stored with project A

#### Scenario: Switching projects does not move a thread

- **WHEN** a user switches from project A to project B while a project A thread
  is active
- **THEN** the A thread still belongs to A
- **AND** the console shows B's thread list, opening its most recent thread or a
  new one

### Requirement: Project association

A thread MAY be associated with one project. A thread's project association
SHALL NOT change when a different project is created or selected. A project
created during an unscoped thread SHALL become that thread's association. Once
scoped, a thread SHALL NOT move to another project. Deleting a project SHALL
leave the thread readable with its association cleared.

#### Scenario: Scoped thread keeps its project

- **WHEN** a thread is associated with project A and a new project B is created
- **THEN** the thread still points at A

#### Scenario: Deleted project clears the association

- **WHEN** a thread's project is deleted and the thread is read
- **THEN** the thread is returned with no project id
- **AND** its messages are still readable

### Requirement: Additive conversation schema

On startup the system SHALL create missing conversation tables in
`workbench.db`. Creation SHALL be idempotent and SHALL NOT import conversations
from any other store or file. Existing rows and `user_version` SHALL remain
valid.

#### Scenario: Empty database initializes

- **WHEN** the server starts with a database that has no conversation tables
- **THEN** it creates them
- **AND** `GET /api/threads` returns an empty list

#### Scenario: Existing database gains tables without data loss

- **WHEN** the server opens a database created before conversation tables
  existed
- **THEN** the missing tables are created
- **AND** the projects and attempts are unchanged
- **AND** the server starts normally

#### Scenario: Repeated startup is idempotent

- **WHEN** the server restarts with the conversation tables already present
- **THEN** no error is raised
- **AND** the existing threads and messages remain
