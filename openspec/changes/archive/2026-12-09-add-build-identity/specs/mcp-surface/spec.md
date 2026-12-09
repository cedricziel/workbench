## ADDED Requirements

### Requirement: Build identity

The server SHALL know the version, commit, and build time it was built from.
The commit and build time come from the `GIT_SHA` and `BUILD_TIME` build
arguments and SHALL be `unknown` when they are absent or empty. The display
version SHALL be `<crate version>+<first 7 characters of the commit>`, or the
plain crate version when the commit is `unknown`. MCP `server_info` and the
`/mcp/server-card` `version` SHALL report the display version. The `ETag` of the
Server Card and AI Catalog SHALL be the display version in double quotes, so it
changes whenever the commit does.

#### Scenario: The ETag follows the commit

- **WHEN** two builds differ only in their commit
- **THEN** their display versions and ETags differ

#### Scenario: A local build reports unknown

- **WHEN** the server is built without `GIT_SHA` or `BUILD_TIME`
- **THEN** its commit and build time are `unknown`
- **AND** its display version is the plain crate version

## MODIFIED Requirements

### Requirement: Project management tools

`update_project` SHALL accept a project `id` and a non-empty `name` and return
the updated project. `delete_project` SHALL accept a project `id` and return the
soft-deleted project with a non-null `deleted_at`. `get_health` SHALL take no
arguments and return the same body as `GET /api/health`: `status`, the live
`projects` and `attempts` counts, and the build identity `version`, `commit`,
and `built_at`. Arguments outside each tool's schema SHALL produce an `isError`
result.

#### Scenario: Rename a project over MCP

- **WHEN** an MCP client calls `update_project` with a live project id and a new
  name
- **THEN** the result is not an error
- **AND** its text content is the project JSON with the new name and an
  unchanged slug

#### Scenario: Delete a project over MCP

- **WHEN** an MCP client calls `delete_project` with a live project id
- **THEN** the result is not an error
- **AND** its text content is the project JSON with a non-null `deleted_at`
- **AND** `list_projects` no longer includes it

#### Scenario: Invalid management arguments

- **WHEN** an MCP client calls `update_project` with a blank name or
  `delete_project` with an unknown id
- **THEN** the result has `isError` true and an error message

#### Scenario: Read health over MCP

- **WHEN** an MCP client calls `get_health`
- **THEN** the result is not an error
- **AND** its text content reports status `ok`, the live project and attempt
  counts, and the version, commit, and build time

#### Scenario: Read health over HTTP

- **WHEN** a client requests `GET /api/health`
- **THEN** the body has `status`, `projects`, `attempts`, `version`, `commit`,
  and `built_at`

### Requirement: Server Card and AI Catalog

The server SHALL publish a Server Card at `GET /mcp/server-card` with media type
`application/mcp-server-card+json`. The card SHALL include the Server Card
`$schema`, a reverse-DNS `name`, title, description, the display version,
repository, and a `streamable-http` remote whose absolute URL is derived from the request host and
`X-Forwarded-Proto` and whose `supportedProtocolVersions` is `["2026-07-28"]`.
The card SHALL NOT enumerate primitives. The response SHALL include
`Access-Control-Allow-Origin: *`, `Cache-Control: public, max-age=3600`, and an
`ETag`; a matching `If-None-Match` SHALL return `304`. The server SHALL also
serve `/.well-known/ai-catalog.json` linking to the card. Both endpoints SHALL
remain public when authentication is enabled. The ETag for each endpoint SHALL
be the display version in double quotes and SHALL change whenever the commit
changes.

#### Scenario: Fetch the server card

- **WHEN** a client requests `/mcp/server-card` with a host and forwarded scheme
- **THEN** the response is `200` with the card media type
- **AND** the remote URL is `https://<host>/mcp`
- **AND** the supported versions are `["2026-07-28"]`
- **AND** the card version is the display version

#### Scenario: Cache validation

- **WHEN** a client repeats the request with the returned `ETag`
- **THEN** the response is `304 Not Modified`

#### Scenario: Discovery catalog

- **WHEN** a client requests `/.well-known/ai-catalog.json`
- **THEN** the entry type is `application/mcp-server-card+json`
- **AND** its URL points at `/mcp/server-card`


