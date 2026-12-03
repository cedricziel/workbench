# Tasks

Three stacked PRs: backend export, relay and handoff, browser SDK.

## 1. PR 1 — Backend export and instrumentation

- [ ] 1.1 Add `TelemetryConfig::from_env` in `workbench-server` resolving enablement, per-signal state, protocol, service name, resource attributes, and relay targets; verify unit tests for no endpoint, base endpoint, signal-specific endpoint, `none`, `OTEL_SDK_DISABLED`, `grpc` refusal, and the default service name
- [ ] 1.2 Build tracer, logger, and meter providers with `opentelemetry-otlp` over HTTP, and install the stderr, span, and log layers with the exporter-target filter; flush providers on exit; verify `main` still logs to stderr with no endpoint
- [ ] 1.3 Add the HTTP middleware: context extraction, `<METHOD> <route>` server span, status attributes, error status on 5xx, and `http.server.request.duration`; apply it outside auth and skip `/otlp/`; verify tests with an in-memory exporter cover route naming, `traceparent` continuation, a `401` span, and a recorded histogram
- [ ] 1.4 Add the `attempt` span and stage spans in `Factory`, and `workbench.attempt.duration` through the `opentelemetry` API; verify core tests with an in-memory exporter and reader cover a deployed and a failed attempt
- [ ] 1.5 Document the `OTEL_*` variables in `README.md` and the telemetry layers in `docs/architecture.md`

## 2. PR 2 — Relay and configuration handoff

- [ ] 2.1 Add `POST /otlp/v1/traces` and `/otlp/v1/logs` forwarding body, content type, and configured headers, with `404`, `413`, `415`, and `502`; add them to the public routes; verify tests against a mock collector cover forwarding, header injection, stripped client credentials, each error status, and OIDC mode reaching the relay
- [ ] 2.2 Inject the escaped `workbench-telemetry` JSON into the console HTML at startup when a browser signal is active; verify tests for absent config, present config, and a `</script>` attribute value
- [ ] 2.3 Add a relay smoke check to the verify skill and document the relay in `README.md`

## 3. PR 3 — Browser SDK

- [ ] 3.1 Add `@opentelemetry/browser-sdk`, `@opentelemetry/browser-instrumentation`, and `@opentelemetry/api@1.10` with exact versions
- [ ] 3.2 Add `ui/src/telemetry.ts` reading the config element and starting the SDK with the relay URLs, active signals, resource, and instrumentations; ignore `/otlp/` in fetch; load it with a dynamic import from `main.tsx` only when the element exists; verify vitest tests for absent config (no import), traces-only and logs-only config, and the fetch ignore rule
- [ ] 3.3 Verify the production bundle smoke test still loads with and without the config element, and document browser telemetry in `README.md`
