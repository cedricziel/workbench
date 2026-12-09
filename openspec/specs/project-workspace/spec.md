# project-workspace Specification

## Purpose
Defines the console's multi-project workspace: a sidebar that lists projects and
lets a person create, select, rename, and delete them without leaving the
conversation.

## Requirements

### Requirement: Project sidebar

The console SHALL show a sidebar listing the selected org's live projects with
their display name and slug. The sidebar SHALL mark the active project, SHALL
include an option to leave the project unspecified so the assistant chooses, and
SHALL update after a project is created, renamed, or deleted. Updating SHALL NOT
require a page reload, including when the change was made from another console
tab, the assistant, or an external MCP client.

With no org selected the sidebar SHALL list no projects and SHALL explain that a
project belongs to an org.

#### Scenario: List projects in the sidebar

- **WHEN** the console loads with two live projects in the selected org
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

#### Scenario: Projects are scoped to the org

- **WHEN** the selected org has no projects but another org does
- **THEN** the sidebar is empty apart from the "no project" option
- **AND** it explains that projects belong to the selected org

### Requirement: Create a project from the sidebar

The sidebar SHALL provide a name field and a create action. Submitting a name
SHALL create the project, select it, and make it available for conversation.
An empty name SHALL create a project with the server-assigned default name and
slug.

#### Scenario: Create and select a project

- **WHEN** a person enters `Coffee Shop` and activates create
- **THEN** the project appears in the sidebar
- **AND** it becomes the active project
- **AND** the conversation is scoped to it on the next turn

#### Scenario: Creation failure is visible

- **WHEN** project creation fails
- **THEN** the sidebar keeps the existing list
- **AND** an error message describes the failure and remains dismissible

### Requirement: Rename a project

The sidebar SHALL let a person edit a project's display name. Saving SHALL send
the new name to the server, update the row, and keep the project's slug,
deployment URL, and selection unchanged.

#### Scenario: Rename updates only the display name

- **WHEN** a person renames `Coffee Shop` to `Roastery`
- **THEN** the sidebar shows `Roastery`
- **AND** the project's slug and app URL are unchanged
- **AND** the project remains selected

#### Scenario: Blank rename is rejected

- **WHEN** a person submits a blank name
- **THEN** the request is not sent
- **AND** the previous name remains visible

### Requirement: Delete a project

The sidebar SHALL offer deletion behind an explicit confirmation. Confirming
SHALL soft-delete the project, remove it from the sidebar, and clear the
selection. Cancelling SHALL leave the project and selection unchanged.

#### Scenario: Confirmed delete removes the project

- **WHEN** a person confirms deletion of the active project
- **THEN** the project disappears from the sidebar
- **AND** the "no project" option becomes active
- **AND** the project's app URL no longer serves content

#### Scenario: Cancelled delete keeps the project

- **WHEN** a person opens the delete confirmation and cancels
- **THEN** the project remains in the sidebar
- **AND** it remains selected

### Requirement: Project context links

For the active project the console SHALL show a link to the deployed app and a
link to the repository. Both SHALL open outside the console and SHALL use the
project's returned URLs.

#### Scenario: Active project exposes its links

- **WHEN** a person selects a project
- **THEN** the console shows the app link and the repository link for that
  project
- **AND** following the app link opens `/apps/projects/<slug>/` at the top level

### Requirement: Selection persistence

The console SHALL remember the active project across reloads in the browser.
A remembered project that no longer exists SHALL fall back to the "no project"
option.

#### Scenario: Reload keeps the selection

- **WHEN** a person selects a project and reloads the console
- **THEN** the same project is still active

#### Scenario: Stale selection is cleared

- **WHEN** a remembered project is deleted elsewhere before the console loads
- **THEN** the console starts with the "no project" option active
- **AND** the deleted project is not listed
