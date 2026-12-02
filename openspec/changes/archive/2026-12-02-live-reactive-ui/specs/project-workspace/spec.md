# Spec Delta

## MODIFIED Requirements

### Requirement: Project sidebar

The console SHALL show a sidebar listing every live project with its display
name and slug. The sidebar SHALL mark the active project, SHALL include an
option to leave the project unspecified so the assistant chooses, and SHALL
update after a project is created, renamed, or deleted. Updating SHALL NOT
require a page reload, including when the change was made from another console
tab, the assistant, or an external MCP client.

#### Scenario: List projects in the sidebar

- **WHEN** the console loads with two live projects
- **THEN** the sidebar shows both projects by name and slug
- **AND** the first project is not selected by default; the "no project" option
  is active until the person selects one

#### Scenario: Deleted projects disappear

- **WHEN** a project is deleted from the sidebar
- **THEN** it is removed from the list without a page reload
- **AND** the "no project" option becomes active when it had been selected

#### Scenario: Changes from another surface appear live

- **WHEN** a project is created, renamed, or deleted while the console is open
  through another tab, the assistant, or an MCP client
- **THEN** the sidebar reflects the change without a reload
- **AND** an active project that was deleted is replaced by the "no project"
  option
