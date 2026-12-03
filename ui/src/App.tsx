import { useCallback, useEffect, useState } from "react";
import { requireOk } from "./auth";
import { BoardPage } from "./BoardPage";
import { ChatPage } from "./ChatPage";
import { OverviewPage } from "./OverviewPage";
import { ProjectSidebar } from "./ProjectSidebar";
import { OfflineBanner } from "./pwa";
import { useLiveProjects } from "./live";
import {
  createProject,
  deleteProject,
  renameProject,
  type Project,
} from "./projects";
import { ShellContext } from "./shell";

const STORAGE_KEY = "workbench.project";

type Destination = "overview" | "board" | "chat";

type Identity = {
  authenticated: boolean;
  mode?: string;
  subject?: string;
  username?: string;
  email?: string | null;
  display_name?: string | null;
  groups?: string[];
};

function storedProjectId(): string {
  try {
    return localStorage.getItem(STORAGE_KEY) ?? "";
  } catch {
    return "";
  }
}

function readLocation(): { destination: Destination; slug: string | null } {
  const match = window.location.pathname.match(
    /^\/projects\/([^/]+)(?:\/(board|chat))?\/?$/,
  );
  if (!match) return { destination: "overview", slug: null };
  return {
    destination: match[2] === "chat" ? "chat" : "board",
    slug: decodeURIComponent(match[1]),
  };
}

export default function App() {
  const {
    projects,
    loaded: projectsLoaded,
    error: liveError,
    refreshProjects,
    rememberProject,
    clearError,
  } = useLiveProjects();
  const [actionError, setActionError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [projectId, setProjectId] = useState(storedProjectId);
  const [identity, setIdentity] = useState<Identity | null>(null);
  const [destination, setDestination] = useState<Destination>(
    () => readLocation().destination,
  );

  useEffect(() => {
    try {
      if (projectId) {
        localStorage.setItem(STORAGE_KEY, projectId);
      } else {
        localStorage.removeItem(STORAGE_KEY);
      }
    } catch {
      // Storage can be unavailable; selection still works for this session.
    }
  }, [projectId]);

  useEffect(() => {
    if (!projectsLoaded) return;
    if (projectId && !projects.some((project) => project.id === projectId)) {
      setProjectId("");
    }
  }, [projectId, projects, projectsLoaded]);

  useEffect(() => {
    const onPop = () => setDestination(readLocation().destination);
    window.addEventListener("popstate", onPop);
    return () => window.removeEventListener("popstate", onPop);
  }, []);

  useEffect(() => {
    if (!projectsLoaded) return;
    const route = readLocation();
    if (route.destination === "overview") {
      setDestination("overview");
      return;
    }
    if (!route.slug) {
      setDestination(route.destination);
      return;
    }
    const project = projects.find((item) => item.slug === route.slug);
    if (project) {
      if (project.id !== projectId) setProjectId(project.id);
      setDestination(route.destination);
    } else {
      window.history.replaceState({}, "", "/");
      setDestination("overview");
    }
  }, [projectId, projects, projectsLoaded]);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const response = requireOk(await fetch("/auth/me"));
        if (!response.ok) return;
        const me = (await response.json()) as Identity;
        if (!cancelled) setIdentity(me);
      } catch {
        // A 401 is already redirecting to login; other failures keep the
        // console usable with the local/anonymous label.
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  const navigate = useCallback(
    (next: Destination, project?: Project | null) => {
      const active =
        project ?? projects.find((item) => item.id === projectId) ?? null;
      const path =
        next !== "overview" && active
          ? `/projects/${active.slug}/${next}`
          : "/";
      window.history.pushState({}, "", path);
      setDestination(next);
    },
    [projectId, projects],
  );

  const run = useCallback(async (action: () => Promise<void>) => {
    setBusy(true);
    setActionError(null);
    try {
      await action();
    } catch (error) {
      setActionError(
        error instanceof Error ? error.message : "the request failed",
      );
    } finally {
      setBusy(false);
    }
  }, []);

  const selectProject = useCallback(
    (project: Project) => {
      rememberProject(project);
      setProjectId(project.id);
      if (destination !== "overview") {
        window.history.pushState(
          {},
          "",
          `/projects/${project.slug}/${destination}`,
        );
      }
    },
    [destination, rememberProject],
  );

  const handleSelect = useCallback(
    (id: string) => {
      setProjectId(id);
      const project = projects.find((item) => item.id === id);
      if (destination !== "overview" && project) {
        window.history.pushState(
          {},
          "",
          `/projects/${project.slug}/${destination}`,
        );
      }
    },
    [destination, projects],
  );

  const handleCreate = (name: string) =>
    run(async () => {
      const project = await createProject(name);
      await refreshProjects();
      rememberProject(project);
      setProjectId(project.id);
      if (destination !== "overview") {
        window.history.pushState(
          {},
          "",
          `/projects/${project.slug}/${destination}`,
        );
      }
    });

  const handleRename = (id: string, name: string) =>
    run(async () => {
      await renameProject(id, name);
      await refreshProjects();
    });

  const handleDelete = (id: string) =>
    run(async () => {
      await deleteProject(id);
      await refreshProjects();
      if (projectId === id) {
        setProjectId("");
        window.history.pushState({}, "", "/");
        setDestination("overview");
      }
    });

  return (
    <ShellContext.Provider value={{ projectId, projects, selectProject }}>
      <div className="app">
        <header>
          <div className="brand">
            <h1>workbench</h1>
            <p>Software factory. One conversation, one repository, one URL.</p>
          </div>
          <a
            className="api-hint"
            href="/openapi.json"
            target="_blank"
            rel="noreferrer"
          >
            OpenAPI
          </a>
          <span className="account" title={identity?.email ?? undefined}>
            {identity?.authenticated ? (
              <>
                <span className="account-name">
                  {identity.display_name || identity.username}
                </span>
                <a className="account-link" href="/auth/logout">
                  log out
                </a>
              </>
            ) : (
              <span className="account-name muted">local</span>
            )}
          </span>
        </header>
        <OfflineBanner />

        <div className="layout">
          <nav className="rail" aria-label="Destinations">
            <button
              type="button"
              className={destination === "overview" ? "active" : ""}
              onClick={() => navigate("overview")}
            >
              Overview
            </button>
            <button
              type="button"
              className={destination === "board" ? "active" : ""}
              onClick={() => navigate("board")}
            >
              Board
            </button>
            <button
              type="button"
              className={destination === "chat" ? "active" : ""}
              onClick={() => navigate("chat")}
            >
              Chat
            </button>
          </nav>

          <ProjectSidebar
            projects={projects}
            activeId={projectId}
            busy={busy}
            error={actionError ?? liveError}
            onSelect={handleSelect}
            onCreate={handleCreate}
            onRename={handleRename}
            onDelete={handleDelete}
            onDismissError={() => {
              setActionError(null);
              clearError();
            }}
          />

          <main
            className={
              destination === "board"
                ? "board-main"
                : destination === "overview"
                  ? "overview-main"
                  : undefined
            }
          >
            {destination === "overview" ? (
              <OverviewPage onOpenBoard={(project) => navigate("board", project)} />
            ) : destination === "board" ? (
              <BoardPage />
            ) : (
              <ChatPage />
            )}
          </main>
        </div>
      </div>
    </ShellContext.Provider>
  );
}
