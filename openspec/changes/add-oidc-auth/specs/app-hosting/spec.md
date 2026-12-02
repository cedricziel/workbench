# Spec Delta

## ADDED Requirements

### Requirement: Authenticated app serving

When authentication is enabled, serving a project's current deployment under
`/apps/projects/<slug>/` SHALL require a valid session cookie or bearer token.
An unauthenticated browser request SHALL redirect to `/auth/login` with the app
path as the return path, and an unauthenticated API-style request SHALL return
`401`. The existing path containment, stable URL, and two-phase deployment
behavior SHALL be unchanged once the request is authenticated.

#### Scenario: Unauthenticated browser is redirected

- **WHEN** a deployed project exists and a browser requests
  `/apps/projects/<slug>/` without a session while authentication is enabled
- **THEN** the response redirects to login
- **AND** the deployed content is not served

#### Scenario: Authenticated request serves the app

- **WHEN** a request for `/apps/projects/<slug>/` carries a valid session cookie
  or bearer token
- **THEN** the current deployment's entry file is served as before

#### Scenario: Auth disabled keeps apps public

- **WHEN** authentication is disabled
- **THEN** `/apps/projects/<slug>/` serves the current deployment without a
  credential
