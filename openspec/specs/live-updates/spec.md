# live-updates Specification

## Purpose
Keeps every console surface current by publishing factory changes as a typed
event stream, so projects, attempts, and deployments move live without reloads
or repeated tool calls.

## Requirements

### Requirement: Event publication after persisted changes

The factory SHALL publish a domain event after a project, attempt, or
deployment change has been persisted. It SHALL publish nothing when a mutation
fails or writes no change. Each event SHALL carry the resulting entity.

The event set SHALL be:

- `project.created`, carrying the created project.
- `project.updated`, carrying the renamed project.
- `project.deleted`, carrying the soft-deleted project with `deleted_at` set.
- `attempt.queued`, carrying the newly recorded attempt.
- `attempt.updated`, carrying the attempt with its current stage, logs, error,
  and deployment.
- `deployment.activated`, carrying the project id, attempt id, and deployment
  URL after the project's `current` pointer has moved.

The set SHALL be additive. Adding an event family SHALL change neither the
endpoint nor the frame shape; a new event is emitted under its own dot-separated
name with its payload, and consumers ignore names they do not know.

#### Scenario: Project lifecycle events

- **WHEN** a project is created, renamed, or soft-deleted
- **THEN** one `project.created`, `project.updated`, or `project.deleted` event
  is published with the resulting project
- **AND** no event is published when the operation returns an error

#### Scenario: Attempt lifecycle events

- **WHEN** an attempt is submitted
- **THEN** an `attempt.queued` event is published with stage `queued`
- **WHEN** the attempt moves to `generating`, `building`, `deploying`, or
  `deployed`, or ends in `failed`
- **THEN** an `attempt.updated` event is published with that stage, its logs,
  its error, and its deployment when present
- **AND** the queued event is published before any stage event for that attempt

#### Scenario: Deployment activation follows the deployed stage

- **WHEN** an attempt reaches `deployed` and activation succeeds
- **THEN** `deployment.activated` is published after `attempt.updated` for the
  `deployed` stage
- **AND** the event's URL matches the attempt's deployment URL

#### Scenario: A new event family needs no transport change

- **WHEN** a later change adds an event variant such as `work_item.moved`
- **THEN** subscribers receive it with that name and payload over the same
  endpoint
- **AND** a client that does not recognize the name ignores it and keeps
  processing later events

### Requirement: Event stream endpoint

The system SHALL expose `GET /api/events` as a server-sent event stream with
content type `text/event-stream` and no caching or proxy buffering. The first
frame on every connection SHALL be a `resync` event; the server SHALL NOT send
historical events or an event log.

Each event SHALL use the dot-separated, versionless event name as the SSE
`event:` field and a JSON object as the `data:` payload. `project.*` payloads
SHALL be project JSON and `attempt.*` payloads SHALL be the full serialized
attempt JSON, including `project_id` and any fields added to the attempt later.
Every event SHALL carry a monotonic sequence in the SSE `id:` field; `resync`
SHALL carry the current sequence. The stream SHALL remain open until the client
disconnects, SHALL NOT end with `[DONE]`, and SHALL send a comment keep-alive
when idle. The endpoint SHALL be same-origin and SHALL use the same request
authentication as the other API routes when authentication is configured.

When a subscriber falls behind the publisher, the server SHALL emit `resync`
rather than dropping a required change silently; `resync` instructs the client
to refetch. Subscribers that disconnect SHALL NOT affect the factory or other
subscribers.

#### Scenario: New subscriber receives a resync

- **WHEN** a client opens `GET /api/events`
- **THEN** the response is `200` with `text/event-stream`
- **AND** the first event is `resync` with the current sequence in `id:`
- **AND** later factory changes arrive as named events with increasing `id:`
  values

#### Scenario: Attempt progress streams its full state

- **WHEN** a client is subscribed and an attempt moves through its stages
- **THEN** the client receives `attempt.queued` and then `attempt.updated`
  events in stage order
- **AND** each payload is the full attempt, including `project_id`, and later
  attempt fields such as `work_item_id` appear without a new event type
- **AND** the final `attempt.updated` reports `deployed` or `failed`

#### Scenario: A slow subscriber is told to resync

- **WHEN** a subscriber falls behind the event buffer
- **THEN** the server emits `resync`
- **AND** the connection stays open for subsequent events

#### Scenario: Disconnect does not disturb the factory

- **WHEN** a subscriber disconnects mid-attempt
- **THEN** the attempt continues and is stored as usual
- **AND** other subscribers keep receiving events

### Requirement: Console live state

The console SHALL open one event stream and maintain shared live copies of
projects and attempts. It SHALL render a live entity in place of the tool
result that first reported it, and fall back to the tool result when no live
copy exists. Applying an event SHALL NOT require reloading the page or repeating
a tool call.

The sidebar SHALL reflect project create, rename, and delete events from any
surface. Project tool cards SHALL reflect renames and deletion. Attempt tool
cards and attempt lists SHALL reflect stage, log, error, and deployment
changes. A deleted project SHALL disappear from the sidebar, and an active
selection of that project SHALL clear.

#### Scenario: A project created elsewhere appears live

- **WHEN** another client or the assistant creates a project while the console
  is open
- **THEN** the project appears in the sidebar without a reload
- **AND** a project card already showing that project keeps rendering it

#### Scenario: An attempt card advances live

- **WHEN** an attempt card was rendered with stage `queued` and the attempt
  moves to `building`
- **THEN** the card shows `building` and the new log lines without another
  tool call
- **AND** when it reaches `deployed`, the card exposes the deployment link

#### Scenario: Deletion clears a stale selection

- **WHEN** the active project is deleted from another surface
- **THEN** the sidebar removes it and activates the "no project" option

#### Scenario: Tool snapshots still render

- **WHEN** no live event has arrived for an entity
- **THEN** the console renders the value returned by the tool unchanged

### Requirement: Stream reconnection and unknown events

The console SHALL treat every connection and reconnection as a new baseline:
it SHALL refetch live projects and every attempt it currently holds, then apply
subsequent events. It SHALL ignore unknown event names and malformed payloads
without closing the stream or breaking existing state. A disconnected stream
SHALL reconnect with backoff supplied by the browser's EventSource.

#### Scenario: Reconnect resynchronizes state

- **WHEN** the event stream drops and reconnects after changes occurred
- **THEN** the console refetches projects and known attempts before applying new
  events
- **AND** entities changed while disconnected show their current state

#### Scenario: Unknown event is ignored

- **WHEN** the server sends an event name the console does not know
- **THEN** the console ignores it
- **AND** later known events still apply
