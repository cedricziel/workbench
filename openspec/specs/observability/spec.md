# observability Specification

## Purpose

TBD - created by archiving change add-opentelemetry. Update Purpose after archive.

## Requirements

### Requirement: Standard telemetry configuration

The server SHALL configure OpenTelemetry only through the standard `OTEL_*`
environment variables. Telemetry SHALL be active when `OTEL_SDK_DISABLED` is not
`true` and an OTLP endpoint is configured through `OTEL_EXPORTER_OTLP_ENDPOINT`
or a signal-specific `OTEL_EXPORTER_OTLP_{TRACES,LOGS,METRICS}_ENDPOINT`. A
signal SHALL be exported only when it has an endpoint and its
`OTEL_{TRACES,LOGS,METRICS}_EXPORTER` value is unset or `otlp`; `none` SHALL
switch it off. The server SHALL support the `http/protobuf` (default) and
`http/json` protocols. Any other exporter or protocol value SHALL fail startup
with an error naming the variable. The service name SHALL default to
`workbench` when neither `OTEL_SERVICE_NAME` nor a `service.name` resource
attribute is set.

#### Scenario: No endpoint means no export

- **WHEN** the server starts with no `OTEL_EXPORTER_OTLP_*ENDPOINT` variable
- **THEN** no exporter is created and no telemetry request is sent
- **AND** logs still go to stderr

#### Scenario: One endpoint enables every signal

- **WHEN** `OTEL_EXPORTER_OTLP_ENDPOINT=http://collector:4318` is set
- **THEN** traces go to `http://collector:4318/v1/traces`, logs to
  `/v1/logs`, and metrics to `/v1/metrics`

#### Scenario: A signal can be switched off

- **WHEN** an endpoint is set and `OTEL_LOGS_EXPORTER=none`
- **THEN** traces and metrics are exported and logs are not

#### Scenario: SDK disabled

- **WHEN** an endpoint is set and `OTEL_SDK_DISABLED=true`
- **THEN** nothing is exported and the relay routes return `404`

#### Scenario: gRPC is refused

- **WHEN** an endpoint is set and `OTEL_EXPORTER_OTLP_PROTOCOL=grpc`
- **THEN** startup fails with an error naming `OTEL_EXPORTER_OTLP_PROTOCOL`

### Requirement: Backend traces and logs

When traces are active, every `tracing` span SHALL be exported as an
OpenTelemetry span. When logs are active, every `tracing` event that passes
`RUST_LOG` SHALL be exported as an OpenTelemetry log record, correlated with
the current span. Events from the exporter and its HTTP client SHALL NOT be
exported. Providers SHALL be flushed when the process exits normally.

#### Scenario: A log line inside a request carries its trace

- **WHEN** a request handler logs an event and traces and logs are active
- **THEN** the exported log record has the trace id and span id of the
  request's server span

### Requirement: HTTP server instrumentation

Every HTTP request except the relay routes SHALL run in a server span named
`<METHOD> <route>`, where the route is the matched route template, or `<METHOD>`
alone when no route matched. The span SHALL continue a valid incoming W3C
`traceparent`. It SHALL record `http.request.method`, `http.route`, `url.path`,
and `http.response.status_code`, and SHALL be marked as an error for a `5xx`
response. Query strings SHALL NOT be recorded. When metrics are active, each
request SHALL record `http.server.request.duration` in seconds with method,
route, and status code.

#### Scenario: Browser and server share a trace

- **WHEN** a request to `/api/projects` carries a `traceparent` header
- **THEN** the server span has the same trace id and the incoming span as its
  parent

#### Scenario: Route template, not raw path, names the span

- **WHEN** `GET /api/attempts/<uuid>` is served
- **THEN** the span is named `GET /api/attempts/{id}`

#### Scenario: Unauthenticated requests are traced

- **WHEN** OIDC is enabled and `GET /api/projects` returns `401`
- **THEN** a server span with status code `401` is recorded

### Requirement: Pipeline instrumentation

Each attempt run SHALL execute in an `attempt` span carrying
`workbench.attempt.id` and `workbench.project.id`, with a child span for each
of `generating`, `building`, and `deploying`. A failed attempt SHALL mark the
`attempt` span as an error. When metrics are active, each finished attempt
SHALL record `workbench.attempt.duration` in seconds with
`workbench.attempt.outcome` set to `deployed` or `failed`.

#### Scenario: Stage spans nest under the attempt

- **WHEN** an attempt is deployed with traces active
- **THEN** the trace contains an `attempt` span with `generating`, `building`,
  and `deploying` children

#### Scenario: Failure is recorded on the span and metric

- **WHEN** the builder fails an attempt
- **THEN** the `attempt` span has error status
- **AND** `workbench.attempt.duration` is recorded with outcome `failed`

### Requirement: Browser telemetry

When traces or logs are active, the console SHALL start the OpenTelemetry
browser SDK with the service name `<service name>-ui`, the server version, and
the resource attributes from `OTEL_RESOURCE_ATTRIBUTES` other than
`service.name`. The SDK SHALL export only to the relay on the console's own
origin, only for the active signals. It SHALL instrument fetch, document load,
navigation, unhandled errors, user actions, and web vitals. Fetch requests to
the console's own origin SHALL carry a `traceparent` header; requests to other
origins and to `/otlp/` SHALL NOT. When telemetry is off, the console SHALL NOT
download SDK code.

#### Scenario: Telemetry off

- **WHEN** no OTLP endpoint is configured and the console loads
- **THEN** the HTML contains no telemetry configuration
- **AND** no SDK chunk is requested and no request goes to `/otlp/`

#### Scenario: API calls are traced end to end

- **WHEN** telemetry is active and the console lists projects
- **THEN** the browser exports a fetch span to `/otlp/v1/traces`
- **AND** the server span for `GET /api/projects` belongs to the same trace

#### Scenario: Configuration is safe to embed

- **WHEN** a resource attribute value contains `</script>`
- **THEN** the injected configuration still parses and does not end the script
  element

### Requirement: Telemetry relay

The server SHALL accept `POST /otlp/v1/traces` and `POST /otlp/v1/logs` and
forward the request body and `Content-Type` unchanged to that signal's OTLP
endpoint: the signal-specific endpoint as configured, otherwise
`OTEL_EXPORTER_OTLP_ENDPOINT` with `/v1/traces` or `/v1/logs` appended. It SHALL
add the signal-specific headers variable, or `OTEL_EXPORTER_OTLP_HEADERS`
when it is unset, and SHALL NOT forward the client's cookies or
`Authorization` header. It SHALL return the upstream status and body, or `502`
when the upstream cannot be reached or times out. A body over 1 MiB SHALL return
`413`; a content type other than `application/json` or
`application/x-protobuf` SHALL return `415`; an inactive signal SHALL return
`404`. Relay requests SHALL NOT create server spans.

#### Scenario: Browser spans reach the collector

- **WHEN** a client posts an OTLP JSON body to `/otlp/v1/traces`
- **THEN** the collector receives the identical body with the same content type
  and the configured export headers
- **AND** the client receives the collector's status

#### Scenario: Credentials stay server-side

- **WHEN** `OTEL_EXPORTER_OTLP_HEADERS=authorization=Bearer%20secret` is set
- **THEN** the collector receives `authorization: Bearer secret` on relayed
  requests
- **AND** no response or console HTML contains `secret`

#### Scenario: Oversized payload

- **WHEN** a client posts 2 MiB to `/otlp/v1/logs`
- **THEN** the response is `413` and nothing is forwarded

#### Scenario: Collector down

- **WHEN** the collector refuses connections
- **THEN** the relay returns `502`
