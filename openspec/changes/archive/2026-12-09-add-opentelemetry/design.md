# Design

## Context

`main.rs` installs a `tracing_subscriber::fmt` subscriber that writes to stderr.
Spans and events already exist throughout the server and core crates. The
console is a Vite-built React app embedded in the binary and served from `/`.
The deployment target (hive) runs a collector reachable over OTLP/HTTP.

## Goals / Non-Goals

**Goals:**

- Traces, logs, and metrics from the backend; traces and logs from the browser.
- Configuration only through the standard `OTEL_*` variables.
- Browser traffic reaches the collector through Workbench, never directly.
- No telemetry code path runs, and no request is made, when no endpoint is set.

**Non-Goals:**

- gRPC export. It needs `tonic` and a second relay mode for little gain.
- Telemetry for generated apps under `/apps/projects/*`.
- Browser metrics; the browser SDK does not support them yet.
- Custom dashboards or alerting.

## Decisions

### Enablement follows the OTLP endpoint

Telemetry is on when `OTEL_SDK_DISABLED` is not `true` and an OTLP endpoint is
configured (`OTEL_EXPORTER_OTLP_ENDPOINT` or a signal-specific
`OTEL_EXPORTER_OTLP_{TRACES,LOGS,METRICS}_ENDPOINT`). Each signal can be
switched off with `OTEL_{TRACES,LOGS,METRICS}_EXPORTER=none`; `otlp` is the only
other accepted value. A signal is active when it is not `none` and has an
endpoint. This keeps the walking skeleton free of external services: the
default is off, and setting one variable turns everything on.

Alternative: on by default with `localhost:4318`. Rejected; every local run and
every test would try to connect to a collector.

### The SDK reads the remaining variables itself

`opentelemetry-otlp` already resolves endpoints, headers, timeouts, and
compression from `OTEL_EXPORTER_OTLP_*`, and the SDK reads `OTEL_SERVICE_NAME`,
`OTEL_RESOURCE_ATTRIBUTES`, `OTEL_TRACES_SAMPLER`, and the batch and metric
reader intervals. Workbench parses only what it must decide on: enablement, the
protocol, and the relay targets. The service name defaults to `workbench` when
neither `OTEL_SERVICE_NAME` nor a `service.name` resource attribute is set.

The exporters use the blocking reqwest client, which runs on the SDK's own
export threads and needs no Tokio runtime handle. The workspace reqwest build
already uses rustls with the ring provider, installed before the exporters are
built.

### One subscriber, three layers

`tracing` stays the instrumentation API everywhere. The subscriber gets:

1. the existing stderr `fmt` layer with `RUST_LOG`;
2. a `tracing-opentelemetry` layer that turns spans into OTel spans;
3. an `opentelemetry-appender-tracing` layer that turns events into OTel logs.

Both OTel layers use the same `RUST_LOG` filter and additionally drop the
`opentelemetry*`, `hyper*`, `h2`, and `reqwest` targets so the exporter's own
HTTP client cannot feed back into itself.

### HTTP server instrumentation

An axum middleware, applied outside the auth layer so rejected requests are
traced too, extracts the W3C trace context from request headers, opens a server
span named `<METHOD> <route>` (from `MatchedPath`; unmatched routes use the
method alone), and records `http.request.method`, `http.route`,
`url.path`, and `http.response.status_code`. A 5xx marks the span as an error.
The same middleware records `http.server.request.duration` (seconds, histogram)
with method, route, and status code. Query strings are never recorded.

The relay routes themselves are not traced, so browser exports do not create a
trace per export batch.

### Pipeline instrumentation

`Factory::run_attempt` opens an `attempt` span with `workbench.attempt.id` and
`workbench.project.id`; each stage (`generating`, `building`, `deploying`) runs
in a child span named after it. `workbench-core` depends on the `opentelemetry`
API crate only, and records `workbench.attempt.duration` (seconds, histogram)
with `workbench.attempt.outcome` = `deployed` | `failed`. With no meter provider
installed, the API is a no-op.

### Relay is a pass-through

`POST /otlp/v1/traces` and `POST /otlp/v1/logs` forward the request body and
`Content-Type` to the signal's OTLP endpoint: the signal-specific endpoint as
given, otherwise `OTEL_EXPORTER_OTLP_ENDPOINT` with `/v1/traces` or `/v1/logs`
appended. The signal-specific headers variable, or `OTEL_EXPORTER_OTLP_HEADERS`
when it is unset, supplies the headers, so collector credentials stay on the
server. The
upstream status and body are returned; a transport failure or timeout returns
`502`.

Limits: bodies over 1 MiB return `413`; content types other than
`application/json` and `application/x-protobuf` return `415`; a disabled signal
returns `404`. The relay accepts only what the browser SDK sends, and never
reads or rewrites the payload.

The relay requires a credential, like every route outside the login flow. The
browser's same-origin export carries the session cookie, so signed-in consoles
export without extra setup. An unauthenticated request gets `401` with a plain
`WWW-Authenticate: Bearer`, not a redirect. A credentialed caller can still push
OTLP data to the collector up to the size cap; a later change can add a rate
limit.

Alternative: decode OTLP JSON and re-export through the backend SDK. Works with
gRPC, but needs the full OTLP message model in the server. Rejected.

### Configuration handoff by HTML injection

When at least one browser signal (traces or logs) is active, the server inserts
`<script type="application/json" id="workbench-telemetry">` before `</head>` in
the console HTML, once at startup:

```json
{
  "serviceName": "workbench-ui",
  "serviceVersion": "0.1.0",
  "resourceAttributes": { "deployment.environment.name": "prod" },
  "traces": true,
  "logs": true
}
```

The browser service name is the backend service name with `-ui` appended.
Resource attributes from `OTEL_RESOURCE_ATTRIBUTES` are passed through except
`service.name`. The JSON is escaped so `<` cannot close the script element.

The console reads the element synchronously in `main.tsx`. When present, it
dynamically imports the telemetry module, so a disabled deployment downloads no
SDK code. The SDK exports to `/otlp` on the console's own origin. The fetch
instrumentation propagates `traceparent` to same-origin requests only and
ignores `/otlp/` requests.

Alternative: `GET /api/telemetry`. Rejected; it adds a round trip before the SDK
can start and needs its own auth rule.

## Risks / Trade-offs

- **Experimental browser packages** → pin exact versions; the bundle smoke test
  catches load failures.
- **Open relay abuse** → 1 MiB cap and fixed upstream; rate limiting deferred.
- **Telemetry lost on kill** → providers are flushed on normal exit; up to one
  batch interval (5 s by default) is lost on `SIGKILL`.
- **Feedback loops** → OTel layers drop exporter and HTTP-client targets.

## Migration Plan

None. Without `OTEL_*` variables, nothing changes. Deploy sets
`OTEL_EXPORTER_OTLP_ENDPOINT` and, if needed, `OTEL_EXPORTER_OTLP_HEADERS`.
