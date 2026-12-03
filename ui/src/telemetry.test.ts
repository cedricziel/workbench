import { describe, expect, it } from "vitest";
import { readTelemetrySettings, SETTINGS_ELEMENT_ID } from "./telemetry";
import { sdkSignals } from "./telemetry-sdk";

const settings = {
  serviceName: "workbench-ui",
  serviceVersion: "0.1.0",
  resourceAttributes: { "deployment.environment.name": "prod" },
  traces: true,
  logs: true,
};

function page(content?: string): Document {
  const doc = document.implementation.createHTMLDocument();
  if (content !== undefined) {
    const script = doc.createElement("script");
    script.type = "application/json";
    script.id = SETTINGS_ELEMENT_ID;
    script.textContent = content;
    doc.head.append(script);
  }
  return doc;
}

describe("readTelemetrySettings", () => {
  it("is off without the settings element", () => {
    expect(readTelemetrySettings(page())).toBeNull();
  });

  it("is off when the settings do not parse", () => {
    expect(readTelemetrySettings(page("{"))).toBeNull();
  });

  it("is off when no browser signal is exported", () => {
    const off = { ...settings, traces: false, logs: false };
    expect(readTelemetrySettings(page(JSON.stringify(off)))).toBeNull();
  });

  it("reads the embedded settings", () => {
    expect(readTelemetrySettings(page(JSON.stringify(settings)))).toEqual(
      settings,
    );
  });
});

describe("sdkSignals", () => {
  const origin = "https://workbench.example.com";

  it("exports both signals through the relay on the console origin", () => {
    const { traces, logs } = sdkSignals(settings, origin);
    expect(traces.exportConfig?.url).toBe(`${origin}/otlp/v1/traces`);
    expect(logs.exportConfig?.url).toBe(`${origin}/otlp/v1/logs`);
  });

  it("drops logs when only traces are exported", () => {
    const { traces, logs } = sdkSignals({ ...settings, logs: false }, origin);
    expect(traces.exportConfig?.url).toBe(`${origin}/otlp/v1/traces`);
    expect(logs.exportConfig).toBeUndefined();
    expect(logs.processors).toHaveLength(1);
  });

  it("drops traces when only logs are exported", () => {
    const { traces, logs } = sdkSignals({ ...settings, traces: false }, origin);
    expect(traces.exportConfig).toBeUndefined();
    expect(traces.processors).toHaveLength(1);
    expect(logs.exportConfig?.url).toBe(`${origin}/otlp/v1/logs`);
  });
});
