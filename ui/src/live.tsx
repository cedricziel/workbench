import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useReducer,
  useRef,
  useState,
  type ReactNode,
} from "react";
import type { Attempt } from "./attempts";
import {
  applyLiveEvent,
  initialLiveState,
  LIVE_EVENT_NAMES,
  parseLiveEvent,
  type LiveEvent,
} from "./events";
import { getAttempt, listProjects, type Project } from "./projects";

export type LiveContextValue = {
  projects: Project[];
  attempts: Record<string, Attempt>;
  deleted: ReadonlySet<string>;
  loaded: boolean;
  error: string | null;
  connected: boolean;
  refreshProjects: (orgId?: string) => Promise<void>;
  rememberProject: (project: Project) => void;
  clearError: () => void;
  subscribe: (listener: (event: LiveEvent) => void) => () => void;
};

const emptyContext: LiveContextValue = {
  projects: [],
  attempts: {},
  deleted: new Set(),
  loaded: true,
  error: null,
  connected: false,
  refreshProjects: async () => {},
  rememberProject: () => {},
  clearError: () => {},
  subscribe: () => () => {},
};

export const LiveStateContext = createContext<LiveContextValue>(emptyContext);

export function useLiveProjects(): LiveContextValue {
  return useContext(LiveStateContext);
}

/** The live project, or undefined when only a tool snapshot exists. */
export function useLiveProject(id: string): Project | undefined {
  return useContext(LiveStateContext).projects.find(
    (project) => project.id === id,
  );
}

export function useLiveAttempt(id: string): Attempt | undefined {
  return useContext(LiveStateContext).attempts[id];
}

export function useProjectDeleted(id: string): boolean {
  return useContext(LiveStateContext).deleted.has(id);
}

export function LiveProvider({ children }: { children: ReactNode }) {
  const [state, dispatch] = useReducer(applyLiveEvent, initialLiveState);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [connected, setConnected] = useState(false);
  const attempts = useRef(state.attempts);
  attempts.current = state.attempts;
  const listeners = useRef(new Set<(event: LiveEvent) => void>());
  const activeOrgId = useRef("");

  const refreshProjects = useCallback(async (orgId?: string) => {
    if (orgId) activeOrgId.current = orgId;
    const selectedOrgId = orgId ?? activeOrgId.current;
    if (!selectedOrgId) return;
    try {
      const projects = await listProjects(selectedOrgId);
      dispatch({ type: "snapshot", projects });
      setError(null);
    } catch (failure) {
      setError(
        failure instanceof Error ? failure.message : "failed to load projects",
      );
    } finally {
      setLoaded(true);
    }
  }, []);

  const refreshAttempts = useCallback(async () => {
    const ids = Object.keys(attempts.current);
    if (ids.length === 0) return;
    const results = await Promise.allSettled(ids.map((id) => getAttempt(id)));
    for (const result of results) {
      if (result.status === "fulfilled") {
        dispatch({ type: "attemptSnapshot", attempt: result.value });
      }
    }
  }, []);

  const rememberProject = useCallback((project: Project) => {
    dispatch({ type: "rememberProject", project });
  }, []);

  const clearError = useCallback(() => setError(null), []);

  const subscribe = useCallback(
    (listener: (event: LiveEvent) => void) => {
      listeners.current.add(listener);
      return () => {
        listeners.current.delete(listener);
      };
    },
    [],
  );

  useEffect(() => {
    if (typeof EventSource === "undefined") return;
    let disposed = false;
    const source = new EventSource("/api/events");

    const onEvent = (event: MessageEvent) => {
      if (disposed) return;
      const parsed = parseLiveEvent(event.type, event.data);
      if (!parsed) return;
      for (const listener of listeners.current) listener(parsed);
      if (parsed.type === "resync") {
        void refreshProjects();
        void refreshAttempts();
        return;
      }
      dispatch(parsed);
    };

    for (const name of LIVE_EVENT_NAMES) {
      source.addEventListener(name, onEvent as EventListener);
    }
    source.onopen = () => {
      if (!disposed) setConnected(true);
    };
    source.onerror = () => {
      if (!disposed) setConnected(false);
    };

    return () => {
      disposed = true;
      source.close();
    };
  }, [refreshProjects, refreshAttempts]);

  return (
    <LiveStateContext.Provider
      value={{
        projects: state.projects,
        attempts: state.attempts,
        deleted: state.deleted,
        loaded,
        error,
        connected,
        refreshProjects,
        rememberProject,
        clearError,
        subscribe,
      }}
    >
      {children}
    </LiveStateContext.Provider>
  );
}
