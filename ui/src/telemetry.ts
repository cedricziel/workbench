/** Browser telemetry settings the server embeds in the console page. */
export interface TelemetrySettings {
  serviceName: string;
  serviceVersion: string;
  resourceAttributes: Record<string, string>;
  traces: boolean;
  logs: boolean;
}

export const SETTINGS_ELEMENT_ID = "workbench-telemetry";

/** Returns the embedded settings, or `null` when telemetry is off. */
export function readTelemetrySettings(doc: Document): TelemetrySettings | null {
  const text = doc.getElementById(SETTINGS_ELEMENT_ID)?.textContent;
  if (!text) return null;
  try {
    const settings = JSON.parse(text) as TelemetrySettings;
    return settings.traces || settings.logs ? settings : null;
  } catch {
    return null;
  }
}
