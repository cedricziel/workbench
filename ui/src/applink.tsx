import {
  useEffect,
  useSyncExternalStore,
  type MouseEventHandler,
} from "react";
import { useLiveProjects } from "./live";

export type AppStatus = "unknown" | "live" | "missing";

// One probe per app URL, shared by every component that shows its link.
const statuses = new Map<string, AppStatus>();
const inflight = new Set<string>();
const listeners = new Set<() => void>();

function publish(url: string, status: AppStatus) {
  statuses.set(url, status);
  for (const listener of listeners) listener();
}

async function probe(url: string, force: boolean) {
  if (inflight.has(url) || (!force && statuses.has(url))) return;
  inflight.add(url);
  try {
    const response = await fetch(url, { method: "HEAD" });
    publish(
      url,
      response.status === 404 ? "missing" : response.ok ? "live" : "unknown",
    );
  } catch {
    publish(url, "unknown");
  } finally {
    inflight.delete(url);
  }
}

export function resetAppStatus() {
  statuses.clear();
  inflight.clear();
}

/**
 * Whether the app URL serves anything yet. A HEAD request is enough: the
 * server answers 404 until the project's first deployment.
 */
export function useAppStatus(url: string): AppStatus {
  const { subscribe } = useLiveProjects();
  const status = useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => statuses.get(url) ?? "unknown",
  );

  useEffect(() => {
    void probe(url, false);
    return subscribe((event) => {
      if (event.type === "deployment.activated" && event.url === url) {
        void probe(url, true);
      }
    });
  }, [subscribe, url]);

  return status;
}

export function AppLink({
  url,
  onClick,
}: {
  url: string;
  onClick?: MouseEventHandler<HTMLAnchorElement>;
}) {
  if (useAppStatus(url) === "missing") {
    return (
      <span
        className="app-link-missing"
        aria-disabled="true"
        title="The app is served after the project's first successful deployment."
      >
        no deployment yet
      </span>
    );
  }
  return (
    <a href={url} target="_blank" rel="noreferrer" onClick={onClick}>
      open app
    </a>
  );
}

const NOT_DEPLOYED_REASON =
  "The app is served after the project's first successful deployment.";

/**
 * The attempts screen's `open app` control: visibly unavailable, with its
 * reason, until an attempt has deployed; then a plain secondary link.
 */
export function AppButton({
  url,
  deployed,
}: {
  url: string;
  deployed: boolean;
}) {
  const status = useAppStatus(url);
  if (!deployed || status === "missing") {
    return (
      <span
        className="btn secondary"
        aria-disabled="true"
        title={NOT_DEPLOYED_REASON}
      >
        not deployed yet
      </span>
    );
  }
  return (
    <a className="btn secondary" href={url} target="_blank" rel="noreferrer">
      open app
    </a>
  );
}
