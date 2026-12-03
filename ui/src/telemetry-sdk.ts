import type { LogsConfig, TracesConfig } from "@opentelemetry/browser-sdk";
import { startBrowserSdk } from "@opentelemetry/browser-sdk";
import { DocumentLoadInstrumentation } from "@opentelemetry/browser-instrumentation/experimental/document-load";
import { ErrorsInstrumentation } from "@opentelemetry/browser-instrumentation/experimental/errors";
import { FetchInstrumentation } from "@opentelemetry/browser-instrumentation/experimental/fetch";
import { NavigationInstrumentation } from "@opentelemetry/browser-instrumentation/experimental/navigation";
import { UserActionInstrumentation } from "@opentelemetry/browser-instrumentation/experimental/user-action";
import { WebVitalsInstrumentation } from "@opentelemetry/browser-instrumentation/experimental/web-vitals";
import type { TelemetrySettings } from "./telemetry";

/** The relay prefix; exports to it must never be traced themselves. */
export const RELAY_PATH = "/otlp/";

type SpanProcessor = NonNullable<TracesConfig["processors"]>[number];
type LogRecordProcessor = NonNullable<LogsConfig["processors"]>[number];

const settled = () => Promise.resolve();
// The SDK starts every signal; a signal the server does not export gets a
// processor that drops everything, so nothing is sent to its relay route.
const dropSpans: SpanProcessor = {
  onStart() {},
  onEnd() {},
  forceFlush: settled,
  shutdown: settled,
};
const dropLogs: LogRecordProcessor = {
  onEmit() {},
  forceFlush: settled,
  shutdown: settled,
};

export function sdkSignals(settings: TelemetrySettings, origin: string) {
  const traces: TracesConfig = settings.traces
    ? { exportConfig: { url: `${origin}${RELAY_PATH}v1/traces` } }
    : { processors: [dropSpans] };
  const logs: LogsConfig = settings.logs
    ? { exportConfig: { url: `${origin}${RELAY_PATH}v1/logs` } }
    : { processors: [dropLogs] };
  return { traces, logs };
}

export function startTelemetry(settings: TelemetrySettings) {
  return startBrowserSdk({
    serviceName: settings.serviceName,
    serviceVersion: settings.serviceVersion,
    resourceAttributes: { ...settings.resourceAttributes },
    ...sdkSignals(settings, window.location.origin),
    instrumentations: [
      new FetchInstrumentation({
        ignoreUrls: [new RegExp(`^${window.location.origin}${RELAY_PATH}`)],
      }),
      new DocumentLoadInstrumentation(),
      new NavigationInstrumentation(),
      new ErrorsInstrumentation(),
      new UserActionInstrumentation(),
      new WebVitalsInstrumentation(),
    ],
  });
}
