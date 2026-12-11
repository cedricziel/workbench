# kanban-console Specification

## Purpose
Defines the console surface for the work board: shell navigation, the
cross-project overview, the board itself, the card side panel, and live
updates driven by the factory event stream.

## Requirements

### Requirement: Shell navigation and shared project rail

The console SHALL render one application shell with a navigation rail listing
`Overview`, `Board`, `Discovery`, and `Chat`, in that order. The project sidebar
SHALL remain mounted once across all destinations and SHALL keep its existing
create, select, rename, and delete behavior. The shell SHALL own the selected
project and its persistence across reloads.

`Overview` SHALL be the landing destination. `Board`, `Discovery` and `Chat`
SHALL require a selected project; with none selected they SHALL explain how to
choose one.

The shell SHALL keep the existing account display and logout action.

#### Scenario: Land on the overview

- **WHEN** a person opens the console root
- **THEN** the Overview destination is active
- **AND** the navigation rail and project sidebar are visible

#### Scenario: Board without a project

- **WHEN** a person opens Board with no project selected
- **THEN** the board shows a message asking them to select a project
- **AND** the project sidebar remains available

#### Scenario: Selection survives destinations

- **WHEN** a person selects a project and switches from Overview to Board to
  Discovery to Chat
- **THEN** all four destinations use the same selected project
- **AND** the selection survives a reload

#### Scenario: Discovery without a project

- **WHEN** a person opens Discovery with no project selected
- **THEN** the view asks them to select a project
- **AND** the project sidebar remains available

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

### Requirement: Discovery destination

The Discovery destination SHALL show the selected project's working set: the
roster with each persona's pinned version and a marker when the org library
holds a newer version, the live stories grouped by persona, the live jobs, and a
revision strip naming what the next attempt will read.

The strip SHALL state either the newest approved revision with its approving
member and time, or that the working set has unapproved changes. The `Discovery`
entry in the rail SHALL carry a marker while the working set differs from the
newest approved revision.

The destination SHALL offer exactly one write action: approve the current working
set, sent to `POST /api/projects/:id/discovery/revisions`. It SHALL NOT offer
create, edit or delete controls, because the assistant writes records in
conversation and people correct them through the API.

An empty working set SHALL show a prompt to describe who the app is for, not an
empty table.

#### Scenario: Read the working set

- **WHEN** a member opens Discovery for a project with one approved revision and
  no edits since
- **THEN** the roster, stories and jobs are shown
- **AND** the strip names the revision, its approver and time
- **AND** the rail carries no marker

#### Scenario: Unapproved changes are visible

- **WHEN** the assistant writes a story after the last approval
- **THEN** the rail shows a marker
- **AND** the strip says there are unapproved changes

#### Scenario: Approve from the console

- **WHEN** a member presses approve
- **THEN** the request goes to `POST /api/projects/:id/discovery/revisions`
- **AND** the strip updates to the new revision and the marker clears

#### Scenario: An empty project explains the next step

- **WHEN** a member opens Discovery for a project with no records
- **THEN** the view describes the assistant recording personas and stories from
  the conversation

#### Scenario: A newer persona version is flagged

- **WHEN** a persona on the roster is pinned at version two and the org library
  holds version three
- **THEN** the roster entry is marked as having a newer version
- **AND** no control upgrades it in place

### Requirement: Org decision inbox destination

The console SHALL add a `Decision Inbox` destination after `Chat` in the navigation rail. It SHALL show open decisions across the selected org's live projects, grouped by blocking level and kind, with changed-since-last-look markers.

#### Scenario: Open the inbox without a project

- **WHEN** a member selects Decision Inbox with no project selected
- **THEN** the org inbox is shown without asking the member to select a project

#### Scenario: Navigate to a decision's project

- **WHEN** a member opens a decision from the inbox
- **THEN** its detail shows the project context and offers navigation to its board item

#### Scenario: Show changed decisions

- **WHEN** a decision changes after the member's prior inbox read
- **THEN** the inbox marks it changed
- **AND** the next unchanged read clears that marker

### Requirement: Decision details and answers in the console

A decision detail view SHALL show its question, evidence, options, default applied, audience, affected work, source attempts, answer state, and answer history. Members SHALL be able to answer eligible member-audience decisions and perform only the homogeneous bulk actions defined by the decision inbox capability.

#### Scenario: Read decision details

- **WHEN** a member opens a decision detail
- **THEN** the console shows the decision fields and append-only answer history

### Requirement: Console identifies gate decisions

The console SHALL identify gate decisions in the org inbox and project board with the gate name, affected attempt, current attempt state, and available verdicts. Authorized people SHALL answer through the existing decision controls.

#### Scenario: Show a waiting attempt on its project board
- **WHEN** a project has an attempt awaiting a gate
- **THEN** the attempt shows the gate name and linked open decision
- **AND** the attempt is not shown as deployed or failed

#### Scenario: Answer a member gate in the console
- **WHEN** an org member opens a member-audience gate decision
- **THEN** the decision controls offer `proceed` and `stop`
- **AND** the console submits the existing decision answer operation

#### Scenario: Hide operator answer controls from members
- **WHEN** an ordinary org member opens an operator-review decision
- **THEN** the console identifies the operator audience
- **AND** it does not offer answer controls

### Requirement: Console exposes org policy and project overrides

The console SHALL provide org workflow policy controls for org owners and admins and project override controls for org members. Each view SHALL show the effective value and whether an org lock prevents a project change. All four gates SHALL default to off.

#### Scenario: Org admin edits a gate policy
- **WHEN** an org owner or admin opens workflow settings
- **THEN** they can enable, disable, and lock each gate

#### Scenario: Member edits project override
- **WHEN** an org member opens project gate settings for an unlocked gate
- **THEN** they can set the project override to enabled, disabled, or inherit
- **AND** the view shows the effective value

#### Scenario: Locked gate cannot be overridden
- **WHEN** an org member opens project settings for a locked gate
- **THEN** the override control is disabled
- **AND** the view explains the effective org value

### Requirement: Show customer question sheets in project context

The project console SHALL let org members manage customer contacts, create and revoke question sheets, and view each sheet's language, expiry, decision list, and answer state. The console SHALL show the raw signed link only when a member creates it.

#### Scenario: Create and copy a customer sheet link
- **WHEN** a member creates a sheet from eligible decisions
- **THEN** the console shows the link once with its expiry and captured question count

#### Scenario: Reopen sheet metadata
- **WHEN** a member opens a previously created sheet
- **THEN** the console shows its status and answers without revealing the raw link

### Requirement: Show customer data gaps and external attribution

The project board and decision detail SHALL show `data-gap` decisions with their missing field and intake evidence. Decision history SHALL label customer answers as external sheet answers and show their contact label and sheet id.

#### Scenario: Review an intake gap
- **WHEN** a member opens a data-gap decision
- **THEN** the detail shows the missing required field and the intake submission that found it

#### Scenario: Review a customer answer
- **WHEN** a member opens history for an answered customer decision
- **THEN** the answer is attributed to the external contact and sheet without showing a verified identity claim
