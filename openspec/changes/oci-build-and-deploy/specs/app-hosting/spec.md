# Spec Delta

## MODIFIED Requirements

### Requirement: Project app URL

The system SHALL serve a project's active deployment through the configured apps base domain at `<project-slug>--<org-slug>.<apps-base-domain>`, using the app container as the request target. It SHALL NOT serve generated apps on the factory origin. Requests to the old factory-origin path SHALL return `404`.

#### Scenario: Serve the project entry page

- **WHEN** a project's attempt has reached `deployed` and a client requests its configured production hostname
- **THEN** the response is `200` from the active app container

#### Scenario: Redirect to the trailing slash

- **WHEN** a client requests a project app's old factory-origin path
- **THEN** the response is `404`

#### Scenario: Serve nested assets

- **WHEN** a deployed app serves `style.css` and a client requests it from the configured production hostname
- **THEN** the response is `200` with the app's CSS content

### Requirement: Failed attempts preserve the published app

A failed build, stage, or activation SHALL NOT change the project's current production target.

#### Scenario: Failure leaves previous deployment intact

- **WHEN** a project has an active deployment and a later attempt fails before successful activation
- **THEN** the configured production hostname still routes to the previous deployment
