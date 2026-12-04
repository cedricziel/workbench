# Proposal

## Why

Workbench runs a queue, a pipeline, a chat model, and a browser console, but the
only signal it emits is log lines on stderr. A slow attempt, a failing chat
turn, or a console error cannot be followed from the click that caused it to the
stage that failed. OpenTelemetry gives one standard for traces, logs, and
metrics, configured by the `OTEL_*` variables every collector and vendor
already documents.

## What Changes

- **Backend telemetry.** The server exports traces, logs, and metrics over
  OTLP/HTTP when an OTLP endpoint is configured. The SDK reads the standard
  `OTEL_*` variables; with no endpoint, nothing is exported and behavior is
  unchanged. Stderr logging stays.
- **HTTP server spans and metrics.** Every HTTP request gets a server span named
  `<METHOD> <route>` that continues an incoming W3C `traceparent`, and records
  `http.server.request.duration`.
- **Pipeline spans and metrics.** Each attempt runs in an `attempt` span with one
  child span per stage, and records `workbench.attempt.duration` by outcome.
- **Browser telemetry.** The console starts `@opentelemetry/browser-sdk` with
  fetch, document-load, navigation, errors, user-action, and web-vitals
  instrumentation. Fetch calls to the API carry `traceparent`, so a click and
  the server work it caused share one trace.
- **Embedded relay.** `POST /otlp/v1/traces` and `POST /otlp/v1/logs` accept the
  browser's OTLP/HTTP payloads and forward them unchanged to the configured
  OTLP endpoint, adding the configured export headers. Collector credentials
  never reach the browser, and the browser needs no CORS access to the
  collector. The relay requires a credential and is size-capped.
- **Configuration handoff.** The server injects the browser's telemetry
  settings into the console HTML; when telemetry is off, the console loads no
  SDK code.

## Capabilities

### New Capabilities

- `observability`: OTLP export for the backend, HTTP and pipeline
  instrumentation, the browser SDK, and the relay.

### Modified Capabilities

- `authentication`: the relay routes are not public; they require a credential
  like any other route.

## Impact

- New Rust dependencies: `opentelemetry`, `opentelemetry_sdk`,
  `opentelemetry-otlp` (HTTP only, blocking reqwest client),
  `tracing-opentelemetry`, `opentelemetry-appender-tracing`.
- New UI dependencies: `@opentelemetry/browser-sdk`,
  `@opentelemetry/browser-instrumentation`, `@opentelemetry/api@1.10`.
- `OTEL_EXPORTER_OTLP_PROTOCOL=grpc` is refused at startup; only
  `http/protobuf` and `http/json` are supported.
- README configuration and the verify skill gain the telemetry variables and a
  relay smoke check.
