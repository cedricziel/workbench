# kanban-console Specification

## Purpose
Defines the console surface for the work board: shell navigation, the
cross-project overview, the board itself, the card side panel, and live
updates driven by the factory event stream.

## Requirements

### Requirement: Shell navigation and shared project rail

The console SHALL render one application shell with a navigation rail listing
`Overview`, `Board`, and `Chat`, in that order, and an org switcher above the
project sidebar. The project sidebar SHALL remain mounted once across all three
destinations and SHALL list the selected org's projects, keeping its existing
create, select, rename, and delete behavior. The shell SHALL own the selected
org and selected project and their persistence across reloads.

With one org the switcher SHALL show it as selected and offer no other choice.
With several, changing the org SHALL clear the project selection and load that
org's projects.

`Overview` SHALL be the landing destination. `Board` and `Chat` SHALL require a
selected project; with none selected they SHALL explain how to choose one. The
shell SHALL keep the existing account display and logout action.

#### Scenario: Land on the overview

- **WHEN** a person opens the console root
- **THEN** the Overview destination is active
- **AND** the navigation rail, org switcher and project sidebar are visible

#### Scenario: Board without a project

- **WHEN** a person opens Board with no project selected
- **THEN** the board shows a message asking them to select a project
- **AND** the project sidebar remains available

#### Scenario: Selection survives destinations

- **WHEN** a person selects a project and switches from Overview to Board to Chat
- **THEN** all three destinations use the same selected project
- **AND** the selection survives a reload

#### Scenario: Switching org clears the project

- **WHEN** a person selects a different org in the switcher
- **THEN** the sidebar lists that org's projects
- **AND** the previous project is no longer selected

### Requirement: Cross-project overview page

The Overview destination SHALL list every live project with its name, slug,
per-stage item counts, the number of items currently running, the number of
items needing attention, and a link to the deployed app. Selecting a project
SHALL open its board.

The overview SHALL show an empty state when no live projects exist.

#### Scenario: Overview lists live work

- **WHEN** two live projects have items in different stages
- **THEN** both projects appear with their stage counts and running counts
- **AND** each row exposes the project's deployment link

#### Scenario: Open a project from the overview

- **WHEN** a person activates a project row
- **THEN** the Board destination opens for that project

#### Scenario: Deleted projects disappear

- **WHEN** a project is deleted while the overview is open
- **THEN** its row disappears without a page reload

### Requirement: Board view

The Board destination SHALL render one column per stage in configured order and
one card per item in item order. Each card SHALL show its title, priority,
labels, assignee when set, and its latest attempt state. A card whose latest
attempt failed SHALL be visibly marked as failed.

The board SHALL allow creating an item in any column, editing an item, starting
it, deleting it when no attempt is active, and configuring a stage.

#### Scenario: Columns follow stage order

- **WHEN** a project's stages are `Backlog`, `In progress`, and `Done`
- **THEN** the board renders three columns in that order
- **AND** cards appear in their configured order inside each column

#### Scenario: Create a card in a column

- **WHEN** a person adds a card to `Backlog`
- **THEN** the card appears at the end of `Backlog`
- **AND** it shows priority `normal` and no attempt

#### Scenario: Failed card is marked

- **WHEN** a card's latest attempt is `failed`
- **THEN** the card shows a failed state
- **AND** the failure message is reachable from the card detail

### Requirement: Reordering by drag or keyboard

The board SHALL support moving a card within a column and between columns by
drag and drop, and by an equivalent keyboard-accessible control. A drop SHALL
place the card at the requested index and persist the new order. Reordering
within a column SHALL NOT start an attempt. Moving into an auto-start column
SHALL start one when the card has no active attempt.

Stage order SHALL be changeable from the stage controls.

#### Scenario: Drop between columns

- **WHEN** a person drops a card into another column at a visible position
- **THEN** the card appears at that position
- **AND** the new order survives a reload

#### Scenario: Keyboard move

- **WHEN** a person uses the card's move control to choose a column and
  position
- **THEN** the card moves exactly as a drop at that position would

#### Scenario: Reorder does not start work

- **WHEN** a person reorders cards inside one column
- **THEN** no attempt is started

### Requirement: Stage configuration

The board SHALL let a person rename a stage, move it left or right, toggle
`auto_start`, set or clear its success target, set its retry budget, and delete
it. Deleting a non-empty stage or the last stage SHALL be refused. A success
target that would close a cycle SHALL be refused with a message naming the
cycle.

#### Scenario: Configure a stage

- **WHEN** a person enables `auto_start` and sets a success target
- **THEN** the stage shows the new policy
- **AND** later moves into the stage start work

#### Scenario: Cycle is refused

- **WHEN** a person sets a success target that would close a cycle
- **THEN** the stage editor shows an error naming the cycle
- **AND** the previous target remains

#### Scenario: Non-empty stage cannot be deleted

- **WHEN** a person tries to delete a stage that still contains cards
- **THEN** the delete action is unavailable or refused with an explanation

### Requirement: Card side panel

Opening a card SHALL show a side panel without leaving the board. The panel
SHALL show the card's description, priority, labels, assignee, retry count, and
linked attempt history with each attempt's stage, logs, error, and deployment
link. The panel SHALL offer Start, Edit, and Delete. Delete SHALL be unavailable
while an attempt is active.

#### Scenario: Inspect attempt history

- **WHEN** a person opens a card with two attempts
- **THEN** the panel lists both attempts newest first
- **AND** each attempt exposes its logs and terminal state

#### Scenario: Start from the panel

- **WHEN** a person starts an idle card from the side panel
- **THEN** the card shows a queued attempt without a reload

#### Scenario: Active card cannot be deleted

- **WHEN** a card has a queued or running attempt
- **THEN** its Delete action is unavailable or refused with an explanation

### Requirement: Filters

The board SHALL filter cards by label and by assignee without a server round
trip. Filters SHALL compose, and clearing them SHALL restore all cards.

#### Scenario: Filter by label

- **WHEN** a person selects the label `ops`
- **THEN** only cards carrying that label remain visible
- **AND** empty columns remain visible with their stage names

#### Scenario: Combined filters

- **WHEN** a label and an assignee are both selected
- **THEN** only cards matching both are visible

### Requirement: Live board updates

The console SHALL use the existing single factory event stream. It SHALL NOT
open a second stream for the board and SHALL NOT poll the board.

`attempt.queued` and `attempt.updated` SHALL update the matching card's latest
attempt when the payload carries a work-item id. A structural board change
SHALL trigger a board refetch. `resync`, reconnect, and `project.*` deletion
SHALL trigger a refetch of the affected board or overview. Unknown events SHALL
be ignored.

#### Scenario: Card advances while running

- **WHEN** a card's attempt moves from `queued` to `building`
- **THEN** the board shows the new stage without a reload or a new tool call

#### Scenario: Another client moves a card

- **WHEN** another client moves a card or changes a stage
- **THEN** the board refreshes that project
- **AND** the moved card appears in its new position

#### Scenario: Reconnect refreshes

- **WHEN** the event stream reconnects after changes occurred
- **THEN** the board refetches before applying new events

### Requirement: Board error and empty states

The board SHALL show readable states for no stages, no cards in a column, a
missing or deleted project, a rejected stage edit, and a refused start or
delete. A failed request SHALL leave the last known board visible.

#### Scenario: Deleted project while open

- **WHEN** the open project is deleted elsewhere
- **THEN** the board reports that the project is unavailable
- **AND** the sidebar no longer lists it
