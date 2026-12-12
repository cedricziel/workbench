# Spec Delta

## ADDED Requirements

### Requirement: Serve apps on a separate configurable domain

The system SHALL route generated apps through an `Ingress` port on a configurable apps base domain that is separate from the factory origin. A production app SHALL use `<project-slug>--<org-slug>.<apps-base-domain>`. A preview app SHALL use `<attempt-short-id>--<project-slug>--<org-slug>.<apps-base-domain>`. Both SHALL be one label below the configured base domain. Slugs SHALL be lowercase DNS labels without `--`; labels over 63 characters and full hostnames over 253 characters SHALL be rejected. The system SHALL NOT hardcode a public domain. TLS SHALL use a `*.<apps-base-domain>` wildcard certificate provisioned by the operator.

#### Scenario: Resolve a production app hostname

- **WHEN** a project has an active deployment
- **THEN** the project response provides its stable production hostname on the apps domain
- **AND** the factory origin does not serve the generated app

#### Scenario: Reject missing apps-domain configuration

- **WHEN** the container deployment adapter is enabled without an apps base domain
- **THEN** startup fails with a configuration error
- **AND** the factory does not publish apps on its own origin

### Requirement: Route a staged preview candidate

The `Ingress` port SHALL assign a preview hostname scoped to the project and attempt and route it only to that attempt's healthy staged candidate. Preview routing SHALL be removed when the candidate expires or is discarded. The preview host SHALL be separate from the production host.

#### Scenario: Open a staged preview

- **WHEN** a healthy candidate is staged for an attempt
- **THEN** the deployment metadata includes its preview URL
- **AND** requests to the preview hostname reach that candidate before production activation

#### Scenario: Show the preview URL at a workflow gate

- **WHEN** an attempt pauses at the preview gate after a candidate stages
- **THEN** the gate decision includes the candidate preview URL and expiry time
- **AND** proceeding from the gate activates the same staged candidate

#### Scenario: Expire a preview route

- **WHEN** a staged candidate expires or is discarded
- **THEN** its preview hostname no longer routes to an app
- **AND** the production hostname remains routed to its active deployment

### Requirement: Keep app routing separate from factory authentication

The ingress adapter SHALL route app hostnames without sending factory session cookies to generated apps. App host routing SHALL NOT make factory-origin routes available to app containers.

#### Scenario: App request does not receive factory cookies

- **WHEN** a browser requests a production or preview app hostname
- **THEN** the ingress response does not expose or forward the factory session cookie
- **AND** the app request cannot reach the factory origin through container networking
