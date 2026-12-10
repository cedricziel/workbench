# Spec Delta

## ADDED Requirements

### Requirement: Sandboxed generation is observable without exposing content
When traces are active, a sandboxed attempt SHALL include spans for sandbox startup, agent execution, gateway requests, and sandbox cleanup. Spans and metrics MAY record attempt, project, org, configured runtime, provider, model, duration, token counts, and outcome. They SHALL NOT record prompts, generated source, gateway credentials, or provider credentials.

#### Scenario: Sandboxed attempt succeeds
- **WHEN** a sandboxed attempt completes with telemetry active
- **THEN** its trace includes sandbox and agent spans under the attempt
- **AND** token usage and the outcome are observable
- **AND** prompt and source contents are absent

#### Scenario: Sandbox startup fails
- **WHEN** the Docker adapter cannot start a sandbox
- **THEN** the attempt trace records a failed sandbox startup
- **AND** the error contains no credential values

### Requirement: Gateway telemetry omits request content
Gateway telemetry SHALL record request duration, response status, configured upstream, and reported token counts without recording request or response content or authentication headers.

#### Scenario: Gateway request is traced
- **WHEN** a model request is forwarded with telemetry active
- **THEN** the gateway span records its outcome and token counts
- **AND** the request, response, and authentication headers are not recorded
