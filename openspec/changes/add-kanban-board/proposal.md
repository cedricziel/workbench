# Proposal

## Why

A project can only express work one prompt at a time. There is no durable
backlog, no way to order what comes next, and no view of what is currently being
worked on. The factory already has the pieces a board needs — attempts, a typed
event stream, auth identities, and a Postgres schema with board tables — so the
missing layer is the work item and the stage it moves through.

## What Changes

- Add **per-project stages** with a name, order, auto-start flag, success target,
  and retry budget. Every new project seeds `Backlog → In progress → Done`.
- Add **work items** with title, description, priority, labels, assignee, stage,
  and position. Items are durable, ordered within a stage, and can be moved
  between stages.
- Link **attempts** to the work item that started them. A card can accumulate
  many attempts; only one may be active. Starting sends the card description,
  or its title when the description is empty.
- Make **movement the control plane**:
  - entering an auto-start stage starts an attempt if none is active;
  - success routes the card to its configured success stage when the card is
    still where the attempt started;
  - failure retries in place up to the stage's budget, then leaves the card
    marked failed;
  - manual moves and manual starts reset the retry budget and win over
    in-flight routing.
- Reject success-routing cycles when a stage is saved, so automatic routing is
  acyclic and cannot run forever.
- Expose the board over **HTTP and MCP** through the shared operation registry,
  plus a cross-project overview endpoint.
- Add a **console shell** with a left rail (`Overview | Board | Chat`), keep the
  project sidebar shared, add an overview page, a board with drag/reorder, and a
  card side panel with attempt history. Live updates come from the existing
  `/api/events` stream; the board adds one additive `board.updated` event for
  structural changes.
- **BREAKING**: `GET /` serves the console shell with Overview as the landing
  destination; the conversation moves to the Chat destination. New projects
  seed stages; existing data is expected to start fresh with the Postgres
  storage change.

## Capabilities

### New Capabilities

- `work-board`: stages, work items, ordering, movement, auto-start, retry,
  success routing, cycle rejection, board reads, and the cross-project overview.
- `kanban-console`: the shell navigation, overview page, board view, card side
  panel, filters, drag/reorder behavior, and live board updates.

### Modified Capabilities

- `attempts`: attempts may link to a work item and capture the stage they started
  from; terminal attempts settle their work item.
- `projects`: creating a project seeds the default board stages.
- `persistence`: board stages and work items are durable, project-scoped, and
  share the project's lifetime.
- `api-contract`: board operations and schemas join the shared registry, and the
  attempt schema gains the work-item link fields.
- `mcp-surface`: the tool inventory gains the board and overview tools.
- `chat-surface`: the console shell lands on Overview; the conversation is a
  destination rather than `GET /`'s only content.

## Impact

- **Core**: `domain.rs` (stages, work items, summaries, events), `ports.rs`
  (`BoardStore`), `factory.rs` (start, move, settle, seeding, cycle rejection),
  `api.rs` (operations and component schemas), `event.rs` (`board.updated`).
- **Store**: Postgres board queries and transactions on the schema pinned by
  `postgres-store-and-queue`; no second DDL site.
- **Server**: board and overview routes, MCP dispatch, SSE forwarding already
  owned by `live-reactive-ui`.
- **UI**: `AppShell`, routes/nav, `OverviewPage`, `BoardPage`, stage/card
  components, board CSS, `ShellContext` (after `ChatPage` extraction), and the
  live event consumer.
- **Prerequisites**: `postgres-store-and-queue` (schema), `live-reactive-ui`
  (`/api/events`), `ChatPage` extraction, merged auth.
- **Docs**: architecture, README, verify skill.
- **Non-goals**: per-user ownership or permissions, arbitrary conditional
  transitions or human gates, board state in the project repository, comments
  or attachments, WIP limits, swimlanes, and a separate event bus.
