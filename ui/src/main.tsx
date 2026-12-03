import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { LiveProvider } from "./live";
import { registerServiceWorker } from "./pwa";
import "./styles.css";
import { readTelemetrySettings } from "./telemetry";

// Start before the first render so the console's initial requests are traced.
const telemetry = readTelemetrySettings(document);
if (telemetry) {
  try {
    const { startTelemetry } = await import("./telemetry-sdk");
    startTelemetry(telemetry);
  } catch (error) {
    console.warn("browser telemetry did not start", error);
  }
}

const root = document.getElementById("root");
if (!root) throw new Error("missing #root");

createRoot(root).render(
  <StrictMode>
    <LiveProvider>
      <App />
    </LiveProvider>
  </StrictMode>,
);

registerServiceWorker(import.meta.env.PROD);
