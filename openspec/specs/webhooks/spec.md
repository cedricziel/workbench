# webhooks Specification

## Purpose
Defines verified inbound webhooks from source-control systems: two provider
routes, HMAC-SHA256 authentication over the raw body, one normalized event
model, owner-scoped acceptance, durable idempotent deliveries, and dispatch to
an agent trigger.

## Requirements

### Requirement: Webhook ingress routes

The system SHALL expose `POST /webhooks/forgejo` and `POST /webhooks/github`.
Each route SHALL accept `application/json` bodies up to 1 MiB and SHALL read the
raw bytes before parsing. A provider whose webhook secret is not configured
SHALL answer `404` and SHALL NOT read the body. Webhook routes SHALL NOT appear
in the shared operation registry, because they are not factory operations and
have no MCP counterpart.

#### Scenario: A configured provider accepts a delivery

- **WHEN** a signed delivery is posted to the route for a configured provider
- **THEN** the response is `202` with a JSON receipt
- **AND** the delivery is stored

#### Scenario: An unconfigured provider is not exposed

- **WHEN** a client posts to `/webhooks/github` while no GitHub webhook secret is
  configured
- **THEN** the response is `404`
- **AND** no delivery row is written

#### Scenario: Oversized bodies are rejected

- **WHEN** a delivery body exceeds 1 MiB
- **THEN** the request is rejected before signature verification
- **AND** no delivery row is written

### Requirement: Signature verification

Every delivery SHALL be authenticated by an HMAC-SHA256 signature over the exact
request body using a per-provider secret.

- GitHub SHALL require `X-Hub-Signature-256` in the form `sha256=<hex>`.
- Forgejo SHALL accept `X-Forgejo-Signature` or `X-Gitea-Signature` as hex, and
  SHALL read the event from `X-Forgejo-Event` or `X-Gitea-Event`.

A missing signature, an unrecognized scheme, a wrong secret, or a body that does
not match the signature SHALL return `401` and SHALL NOT create a delivery. A
signature header that appears more than once SHALL be rejected. Comparison SHALL
be constant-time. The configured secret SHALL NOT appear in any response, log
line, or error message.

#### Scenario: A valid signature is accepted

- **WHEN** the body is signed with the configured secret and sent with the
  provider's signature header
- **THEN** the signature is verified
- **AND** the delivery proceeds to normalization

#### Scenario: A tampered body is rejected

- **WHEN** the body is changed after signing
- **THEN** the response is `401`
- **AND** no delivery is stored and no agent is started

#### Scenario: A missing or malformed signature is rejected

- **WHEN** the signature header is absent, empty, or not in the provider's
  expected format
- **THEN** the response is `401`
- **AND** no delivery is stored

#### Scenario: Verification does not depend on JSON parsing

- **WHEN** a body is valid JSON but its whitespace differs from what was signed
- **THEN** the signature is rejected because it covers the raw bytes

### Requirement: Normalized event model

Each provider adapter SHALL convert a verified delivery into one provider-neutral
event with the provider, event kind, action, delivery id, actor, repository
(owner, name, full name, and web URL), issue or pull-request number, title,
body, URL, head SHA, base ref, and ref, where the payload provides them.

Supported kinds SHALL be pull requests, issues, issue comments, pull-request
comments, and pushes. GitHub's `pull_request_review_comment` and Forgejo's
`pull_request_comment` SHALL both normalize to the pull-request-comment kind.
Any other event SHALL normalize to an unsupported kind and SHALL be stored as
ignored rather than rejected. A signed body that cannot be parsed into the
declared event SHALL return `400` and SHALL NOT create a delivery.

#### Scenario: A pull-request event is normalized

- **WHEN** a verified GitHub `pull_request` delivery arrives
- **THEN** the event reports provider `github`, kind `pull_request`, its action,
  the repository owner and full name, the pull-request number, title, URL, and
  head SHA

#### Scenario: A push event is normalized

- **WHEN** a verified Forgejo `push` delivery arrives
- **THEN** the event reports kind `push`, the ref, and the pushed commit SHA
- **AND** it has no issue or pull-request number

#### Scenario: An unsupported event is recorded

- **WHEN** a verified delivery declares an event the system does not model
- **THEN** the response is `202`
- **AND** the delivery is stored with status `ignored` and a reason naming the
  event

#### Scenario: A malformed signed body is rejected

- **WHEN** a correctly signed body is not valid JSON for its declared event
- **THEN** the response is `400`
- **AND** no delivery is stored

### Requirement: Owner-scoped acceptance

A delivery SHALL be accepted only when the repository owner in the normalized
event equals the configured organization or owner for that provider
(`WORKBENCH_FORGEJO_OWNER` or `WORKBENCH_GITHUB_OWNER`). A verified delivery from
another owner SHALL be stored with status `ignored` and reason
`repository outside configured owner`; it SHALL NOT match a trigger or start a
run.

#### Scenario: A repository in the configured organization is accepted

- **WHEN** a verified delivery names a repository owned by the configured owner
- **THEN** the delivery proceeds to trigger matching

#### Scenario: A repository outside the owner scope is ignored

- **WHEN** a verified delivery names a repository owned by someone else
- **THEN** the response is `202`
- **AND** the delivery is stored as `ignored` with that reason
- **AND** no run is created

### Requirement: Durable and idempotent deliveries

Every accepted delivery SHALL be stored in the Postgres database with a workbench
UUID `id`, its provider, provider delivery id, event, action, repository, number,
actor, status, reason, and raw payload. The provider delivery id SHALL come from
the provider header when present, otherwise from a SHA-256 hash of provider,
event, and body. `(provider, provider_delivery_id)` SHALL be unique. A repeated
delivery SHALL NOT create a second run: the route SHALL return `200` with the
stored outcome, while a first acceptance returns `202`.

#### Scenario: A delivery survives a restart

- **WHEN** a delivery is accepted and the server restarts on the same data
  directory
- **THEN** `GET /api/deliveries` still lists it with the same id and status

#### Scenario: A retry is idempotent

- **WHEN** the forge retries a delivery with the same provider delivery id
- **THEN** the second response is `200` with the recorded status and run id
- **AND** exactly one run exists for that delivery

#### Scenario: Status records the outcome

- **WHEN** a delivery matches no trigger
- **THEN** its status is `ignored` and its reason names the missing match
- **WHEN** a trigger matches but the run cannot start
- **THEN** its status is `failed` and its reason names the cause
- **WHEN** a run is queued
- **THEN** its status is `queued` and it records the run id

### Requirement: Webhook response contract

A successful acceptance SHALL return a JSON receipt with `id` (the workbench
UUID), `delivery_id` (the provider's delivery id), `status`, `run_id` (null when
no run was created), and `reason` (null when there is none). Error responses
SHALL return a JSON `error` and SHALL NOT echo the signature, secret, or full
payload.

#### Scenario: Receipt for a queued run

- **WHEN** a delivery matches an enabled trigger and a run is created
- **THEN** the response contains the delivery UUID, the provider delivery id,
  status `queued`, and the run id

#### Scenario: Receipt for an ignored delivery

- **WHEN** a delivery is stored as ignored
- **THEN** the response contains the delivery UUID, the provider delivery id,
  status `ignored`, a null `run_id`, and the reason

### Requirement: Webhook configuration

Webhook settings SHALL be read from the environment and validated at startup.
`WORKBENCH_FORGEJO_WEBHOOK_SECRET` SHALL require the existing
`WORKBENCH_FORGEJO_HOST`, `WORKBENCH_FORGEJO_OWNER`, and
`WORKBENCH_FORGEJO_TOKEN` settings. `WORKBENCH_GITHUB_WEBHOOK_SECRET` SHALL
require `WORKBENCH_GITHUB_OWNER` and `WORKBENCH_GITHUB_TOKEN`, with optional
`WORKBENCH_GITHUB_API_URL` (default `https://api.github.com`) and
`WORKBENCH_GITHUB_CLONE_URL` (default `https://github.com`). A partial provider
configuration SHALL fail startup with an error naming the missing variable.

#### Scenario: Partial configuration is rejected

- **WHEN** `WORKBENCH_GITHUB_WEBHOOK_SECRET` is set without
  `WORKBENCH_GITHUB_OWNER`
- **THEN** startup fails with a configuration error naming the missing variable
- **AND** the server does not begin listening

#### Scenario: Secrets are redacted

- **WHEN** configuration is logged
- **THEN** the output contains no webhook secret, Forgejo token, or GitHub token

#### Scenario: Both providers may be configured

- **WHEN** Forgejo and GitHub secrets and their settings are complete
- **THEN** both routes accept deliveries and each enforces its own owner scope
