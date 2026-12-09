# Spec Delta

## MODIFIED Requirements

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

## ADDED Requirements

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
