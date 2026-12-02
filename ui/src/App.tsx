import { useCallback, useEffect, useState } from "react";
import { requireOk } from "./auth";
import { ChatPage } from "./ChatPage";
import { ProjectSidebar } from "./ProjectSidebar";
import {
  createProject,
  deleteProject,
  listProjects,
  renameProject,
  type Project,
} from "./projects";
import { ShellContext } from "./shell";

const STORAGE_KEY = "workbench.project";

function storedProjectId(): string {
  try {
    return localStorage.getItem(STORAGE_KEY) ?? "";
  } catch {
    return "";
  }
}

type Identity = {
  authenticated: boolean;
  mode?: string;
  subject?: string;
  username?: string;
  email?: string | null;
  display_name?: string | null;
  groups?: string[];
};

export default function App() {
  const [projects, setProjects] = useState<Project[]>([]);
  const [projectsLoaded, setProjectsLoaded] = useState(false);
  const [projectsError, setProjectsError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [projectId, setProjectId] = useState(storedProjectId);
  const [identity, setIdentity] = useState<Identity | null>(null);

  const refreshProjects = useCallback(async () => {
    try {
      setProjects(await listProjects());
      setProjectsError(null);
    } catch (error) {
      setProjectsError(
        error instanceof Error ? error.message : "failed to load projects",
      );
    } finally {
      setProjectsLoaded(true);
    }
  }, []);

  useEffect(() => {
    void refreshProjects();
  }, [refreshProjects]);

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

  const run = useCallback(async (action: () => Promise<void>) => {
    setBusy(true);
    setProjectsError(null);
    try {
      await action();
    } catch (error) {
      setProjectsError(
        error instanceof Error ? error.message : "the request failed",
      );
    } finally {
      setBusy(false);
    }
  }, []);

  const handleCreate = (name: string) =>
    run(async () => {
      const project = await createProject(name);
      await refreshProjects();
      setProjectId(project.id);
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
      setProjectId((current) => (current === id ? "" : current));
    });

  const selectProject = useCallback((project: Project) => {
    setProjects((current) =>
      current.some((item) => item.id === project.id)
        ? current
        : [project, ...current],
    );
    setProjectId(project.id);
  }, []);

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

        <div className="layout">
          <ProjectSidebar
            projects={projects}
            activeId={projectId}
            busy={busy}
            error={projectsError}
            onSelect={setProjectId}
            onCreate={handleCreate}
            onRename={handleRename}
            onDelete={handleDelete}
            onDismissError={() => setProjectsError(null)}
          />

          <main>
            <ChatPage />
          </main>
        </div>
      </div>
    </ShellContext.Provider>
  );
}
