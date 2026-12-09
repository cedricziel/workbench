## MODIFIED Requirements

### Requirement: Repository provisioning

Creating a project SHALL provision a git repository for it and record the
repository URL on the project. The repository name SHALL be the configured
prefix followed by the org slug and the project slug, joined by a hyphen, so it
stays globally unique. A project's client-visible `repository_url` SHALL follow
the requirement "Internal forge address stays internal"; the stored clone URL
is used only by the workbench. A provisioned repository SHALL have a default
branch named `main` from the moment it is created, before any attempt runs. The
Forgejo adapter SHALL create it with `auto_init` and `default_branch`, and the
local adapter SHALL point `main` at a commit over the empty tree. If repository
provisioning fails, project creation SHALL fail and no project SHALL be
recorded.

#### Scenario: Project creation provisions a repository

- **WHEN** a project with slug `coffee-shop` is created in org `acme`
- **THEN** a repository exists for that project
- **AND** the project response contains a non-empty, client-visible
  `repository_url` that identifies that repository
- **AND** two orgs may each create a project named `coffee-shop` without
  colliding on a repository

#### Scenario: Provisioning failure creates no project

- **WHEN** the repository backend rejects repository creation
- **THEN** the project creation request returns an error
- **AND** listing projects does not show the failed project

#### Scenario: A provisioned repository has a default branch

- **WHEN** a project is created and no attempt has run
- **THEN** the repository has a `main` branch
- **AND** under the local adapter that branch holds no files and cloning the
  repository succeeds with an empty worktree

#### Scenario: Pull requests and workspaces find main after attempts only

- **WHEN** a project has only ever run attempts and a code workspace is opened
  and published
- **THEN** the workspace checkout is based on `main` and the pull request is
  opened against `main`, which exists

### Requirement: Forgejo configuration

The repository backend SHALL be configurable through environment variables for
the Forgejo host, organization, repository name prefix, and access token:
`WORKBENCH_FORGEJO_HOST`, `WORKBENCH_FORGEJO_OWNER`,
`WORKBENCH_FORGEJO_REPO_PREFIX`, and `WORKBENCH_FORGEJO_TOKEN`. An optional
`WORKBENCH_FORGEJO_PUBLIC_HOST`, an absolute HTTP or HTTPS URL without a
trailing slash, SHALL set the base URL of user-visible repository references.
It SHALL NOT be used for git or API traffic and SHALL NOT be required.

#### Scenario: Repositories are created in the configured organization

- **WHEN** `WORKBENCH_FORGEJO_HOST` and `WORKBENCH_FORGEJO_OWNER` are set and a
  project is created
- **THEN** the repository is created on the configured host in the configured
  organization
- **AND** the repository name starts with `WORKBENCH_FORGEJO_REPO_PREFIX`
- **AND** no repository is created in a personal namespace

#### Scenario: A public host that is not a URL is rejected

- **WHEN** `WORKBENCH_FORGEJO_PUBLIC_HOST` is set to a value that is not an
  absolute HTTP or HTTPS URL
- **THEN** startup fails with an error naming `WORKBENCH_FORGEJO_PUBLIC_HOST`

#### Scenario: Organization provisioning failure is explicit

- **WHEN** the configured organization does not exist or the token lacks
  `write:organization`
- **THEN** project creation fails with an error naming the organization and the
  required scope
- **AND** no project is recorded

#### Scenario: Token is never exposed

- **WHEN** a project or attempt is read over HTTP or MCP
- **THEN** no response or log line contains the configured Forgejo token

## ADDED Requirements

### Requirement: Internal forge address stays internal

No response the system sends to a client SHALL contain the configured
`WORKBENCH_FORGEJO_HOST` or its port. This covers HTTP JSON responses, MCP
results, server-sent event frames, attempt log lines, and attempt `error` text,
including rows stored before this requirement existed. The stored clone URL
SHALL NOT change.

A project's `repository_url` in a client response SHALL be
`<WORKBENCH_FORGEJO_PUBLIC_HOST>/<owner>/<repo>.git` when the public host is
set, and the host-free `<owner>/<repo>` otherwise. A repository URL that is not
on the Forgejo host, such as a `file://` path in local mode, SHALL be returned
unchanged. The attempt log line written after a push SHALL read
`committed and pushed to <owner>/<repo>`.

Redaction of free text SHALL replace the internal host, base URL, and
`host:port` only where they stand alone as a token. Text that merely starts with
the internal host, such as `192.168.178.60` for an internal host of
`192.168.178.6`, SHALL be left unchanged. Redaction SHALL be idempotent, so a
client that reads a redacted value and writes it back stores no further change.

`POST /api/orgs/:org_id/projects` SHALL accept a `repository_url` on the
configured host or on the public host, and SHALL store the configured-host form.

#### Scenario: Project shows the public URL

- **WHEN** `WORKBENCH_FORGEJO_PUBLIC_HOST` is `https://code.example.test` and a
  client reads a project cloned from `http://10.0.0.5:3000/acme/workbench-shop.git`
- **THEN** its `repository_url` is
  `https://code.example.test/acme/workbench-shop.git`
- **AND** the response contains neither `10.0.0.5` nor `3000`

#### Scenario: Project without a public host is host-free

- **WHEN** no public host is set and a client reads the same project
- **THEN** its `repository_url` is `acme/workbench-shop`

#### Scenario: Log lines and errors are redacted

- **WHEN** an attempt stored before this requirement has a log line or `error`
  naming the internal host
- **THEN** reading it over HTTP, MCP, or the event stream shows neither the host
  nor its port

#### Scenario: Unrelated text near the internal host is left alone

- **WHEN** the internal host is `192.168.178.6` and a log line contains both
  `http://192.168.178.6:30142/acme/shop.git` and `192.168.178.60`
- **THEN** reading it shows `acme/shop.git` and the unchanged `192.168.178.60`
- **AND** redacting the result again changes nothing

#### Scenario: A project read from the API can be attached again

- **WHEN** a client creates a project with the `repository_url` it read from
  another project on the public host
- **THEN** the repository is attached and stored with the configured-host form
- **AND** a duplicate attach is a conflict whose message does not contain the
  internal host

#### Scenario: Local mode is unchanged

- **WHEN** no Forgejo host is configured
- **THEN** `repository_url` is the stored `file://` URL
