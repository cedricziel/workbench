# Spec Delta

## MODIFIED Requirements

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
