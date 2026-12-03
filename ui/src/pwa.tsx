import { useSyncExternalStore } from "react";

type Registrar = Pick<ServiceWorkerContainer, "register">;

/** Dev builds stay worker-free so Vite's dev server is never shadowed by a cache. */
export function registerServiceWorker(
  enabled: boolean,
  container: Registrar | undefined = navigator.serviceWorker,
) {
  if (!enabled || !container) return;
  container
    .register("/sw.js", { scope: "/", updateViaCache: "none" })
    .catch((error: unknown) =>
      console.warn("service worker registration failed", error),
    );
}

function subscribe(onChange: () => void) {
  window.addEventListener("online", onChange);
  window.addEventListener("offline", onChange);
  return () => {
    window.removeEventListener("online", onChange);
    window.removeEventListener("offline", onChange);
  };
}

export function OfflineBanner() {
  const online = useSyncExternalStore(subscribe, () => navigator.onLine);
  if (online) return null;
  return (
    <div className="offline-banner" role="status">
      You are offline. Changes and live updates resume when the connection
      returns.
    </div>
  );
}
