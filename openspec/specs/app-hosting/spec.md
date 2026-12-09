# app-hosting Specification

## Purpose
Defines how workbench serves generated apps: each project's current deployment
is published at a stable path based on its slug, with strict path containment.

## Requirements

### Requirement: Project app URL

The system SHALL serve a project's current deployment at
`/apps/<org-slug>/<project-slug>/`, using the entry file from the generated
manifest as the document root. Requests for nested paths SHALL serve the
matching file from that deployment. A request for
`/apps/<org-slug>/<project-slug>` SHALL redirect to the trailing-slash form.

#### Scenario: Serve the project entry page

- **WHEN** a project's attempt has reached `deployed` and a client requests
  `/apps/<org>/<project>/`
- **THEN** the response is `200` with the manifest entry file, normally
  `index.html`

#### Scenario: Redirect to the trailing slash

- **WHEN** a client requests `/apps/<org>/<project>` without a trailing slash
- **THEN** the response redirects to `/apps/<org>/<project>/`

#### Scenario: Serve nested assets

- **WHEN** a deployed project contains `style.css` and a client requests
  `/apps/<org>/<project>/style.css`
- **THEN** the response is `200` with the file's contents and a CSS content type

### Requirement: Deployment URL is stable across attempts

The serving path for a project SHALL depend only on its slug. A successful
attempt SHALL replace the content served at that path. At any time the path
SHALL serve the newest attempt that reached `deployed`, and content from an
attempt SHALL NOT be served before that attempt reports `deployed`.

#### Scenario: Second deployment replaces the first

- **WHEN** a project's first attempt deploys content A and a second attempt
  deploys content B
- **THEN** `/apps/projects/<slug>/` serves content B
- **AND** the URL is unchanged

#### Scenario: Content appears only when deployed

- **WHEN** an attempt is still in `generating`, `building`, or `deploying`
- **THEN** `/apps/projects/<slug>/` does not serve that attempt's content

### Requirement: Failed attempts preserve the published app

A failed attempt SHALL NOT replace or delete the content already published for
its project.

#### Scenario: Failure leaves previous deployment intact

- **WHEN** a project has deployed content A and a later attempt fails
- **THEN** `/apps/<org>/<project>/` still serves content A

### Requirement: Path containment

Serving SHALL reject absolute paths, parent traversal, and symlinks that resolve
outside the project's deployment directory. Unknown orgs and project slugs and
missing files SHALL return `404`.

#### Scenario: Traversal is rejected

- **WHEN** a client requests `/apps/<org>/<project>/../secret`
- **THEN** the response is `404` and no file outside the deployment is returned

#### Scenario: Symlink escape is rejected

- **WHEN** a deployed project contains a symlink pointing outside its deployment
  directory and a client requests that path
- **THEN** the response is `404`

#### Scenario: Unknown project slug

- **WHEN** a client requests `/apps/<org>/<unknown-slug>/`
- **THEN** the response is `404`

### Requirement: No job-shaped app routes

The system SHALL NOT serve apps under job or attempt UUID paths. A request to
`/apps/<uuid>/` or any other per-attempt app path SHALL return `404`.

#### Scenario: Legacy job URL is gone

- **WHEN** a client requests `/apps/<attempt-uuid>/`
- **THEN** the response is `404`
- **AND** no deployed content is returned

### Requirement: Soft-deleted projects are not served

A project that has been soft-deleted SHALL NOT serve its deployment at
`/apps/<org>/<project>/` or any nested path. The response SHALL be `404` even
though the deployment files remain on disk.

#### Scenario: Deleted app URL returns not found

- **WHEN** a project has deployed content and is then soft-deleted
- **THEN** `GET /apps/<org>/<project>/` returns `404`
- **AND** `GET /apps/<org>/<project>/<asset>` returns `404`

#### Scenario: Deleting one project leaves others live

- **WHEN** two projects have deployed content and one is soft-deleted
- **THEN** the deleted project's URL returns `404`
- **AND** the other project's URL still serves its content

### Requirement: Authenticated app serving

When authentication is enabled, serving a project's current deployment under
`/apps/<org-slug>/<project-slug>/` SHALL require a valid session cookie or
bearer token, and the caller SHALL be a member of the project's org. An
unauthenticated browser request SHALL redirect to `/auth/login` with the app
path as the return path, an unauthenticated API-style request SHALL return
`401`, and an authenticated non-member SHALL receive `404`. The existing path
containment, stable URL, and two-phase deployment behavior SHALL be unchanged
once the request is authenticated.

#### Scenario: Unauthenticated browser is redirected

- **WHEN** a deployed project exists and a browser requests
  `/apps/<org>/<project>/` without a session while authentication is enabled
- **THEN** the response redirects to login
- **AND** the deployed content is not served

#### Scenario: Authenticated request serves the app

- **WHEN** a request for `/apps/<org>/<project>/` carries a valid session cookie
  or bearer token for a member of that org
- **THEN** the current deployment's entry file is served as before

#### Scenario: Auth disabled keeps apps public

- **WHEN** authentication is disabled
- **THEN** `/apps/<org>/<project>/` serves the current deployment without a
  session
