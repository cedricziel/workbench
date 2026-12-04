# Spec Delta

## MODIFIED Requirements

### Requirement: create_project tool

`create_project` SHALL accept an optional `name` string and SHALL create a
project with the same identity, slug, repository, and deployment URL rules as
the HTTP project creation endpoint. It SHALL return the project JSON as text
content, with `repository_url` as the client-visible repository reference and
never the internal forge address.

#### Scenario: Create a project over MCP

- **WHEN** an MCP client calls `create_project` with `{"name":"Coffee Shop"}`
- **THEN** the result is not an error
- **AND** its text content is a project JSON object with slug `coffee-shop`, a
  UUID id, a repository URL, and the `/apps/projects/coffee-shop/` URL

#### Scenario: Invalid project arguments are tool errors

- **WHEN** an MCP client calls `create_project` with a non-string `name`
- **THEN** the result has `isError` true and an error message
