import { useCallback, useEffect, useRef, useState } from "react";
import { requireOk } from "./auth";
import { AttemptsPage } from "./AttemptsPage";
import { BoardPage } from "./BoardPage";
import { ChatPage } from "./ChatPage";
import { DiscoveryPage } from "./DiscoveryPage";
import { DecisionInboxPage } from "./DecisionInboxPage";
import { CustomersPage } from "./CustomersPage";
import {
  OrgWorkflowSettingsPage,
  ProjectWorkflowSettingsPage,
} from "./WorkflowGatesPage";
import { getDiscovery, isUnapproved } from "./discovery";
import { OverviewPage } from "./OverviewPage";
import { ProjectSidebar } from "./ProjectSidebar";
import { OfflineBanner } from "./pwa";
import { useLiveProjects } from "./live";
import {
  createProject,
  deleteProject,
  listOrgs,
  renameProject,
  type Org,
  type Project,
} from "./projects";
import { ShellContext } from "./shell";

const STORAGE_KEY = "workbench.project";
const ORG_STORAGE_KEY = "workbench.org";

type Destination =
  | "overview"
  | "board"
  | "discovery"
  | "chat"
  | "decision-inbox"
  | "attempts"
  | "org-workflow"
  | "project-workflow"
  | "customers";

function projectPath(slug: string, destination: Destination): string {
  return `/projects/${slug}/${destination === "project-workflow" ? "workflow" : destination}`;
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

function storedProjectId(): string {
  try {
    return localStorage.getItem(STORAGE_KEY) ?? "";
  } catch {
    return "";
  }
}

function readLocation(): {
  destination: Destination;
  slug: string | null;
  attemptId: string | null;
  decisionId: string | null;
} {
  if (window.location.pathname === "/org-workflow")
    return {
      destination: "org-workflow",
      slug: null,
      attemptId: null,
      decisionId: null,
    };
  if (window.location.pathname === "/decision-inbox")
    return {
      destination: "decision-inbox",
      slug: null,
      attemptId: null,
      decisionId: new URLSearchParams(window.location.search).get("decision"),
    };
  const match = window.location.pathname.match(
    /^\/projects\/([^/]+)(?:\/(board|discovery|chat|workflow|customers)|\/(attempts)(?:\/([^/]+))?)?\/?$/,
  );
  if (!match)
    return {
      destination: "overview",
      slug: null,
      attemptId: null,
      decisionId: null,
    };
  return {
    destination: match[3]
      ? "attempts"
      : match[2] === "chat"
        ? "chat"
        : match[2] === "discovery"
          ? "discovery"
        : match[2] === "workflow"
          ? "project-workflow"
          : match[2] === "customers"
          ? "customers"
          : "board",
    slug: decodeURIComponent(match[1]),
    attemptId: match[4] ? decodeURIComponent(match[4]) : null,
    decisionId: null,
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
  const [orgs, setOrgs] = useState<Org[]>([]);
  const [orgId, setOrgId] = useState(() => {
    try {
      return localStorage.getItem(ORG_STORAGE_KEY) ?? "";
    } catch {
      return "";
    }
  });
  const previousOrgId = useRef("");
  const [identity, setIdentity] = useState<Identity | null>(null);
  const [discoveryUnapproved, setDiscoveryUnapproved] = useState(false);
  const discoveryRefreshTimer = useRef<ReturnType<typeof setTimeout> | null>(
    null,
  );
  const [destination, setDestination] = useState<Destination>(
    () => readLocation().destination,
  );
  const destinationRef = useRef(destination);
  destinationRef.current = destination;
  const [attemptId, setAttemptId] = useState(() => readLocation().attemptId);
  const [decisionId, setDecisionId] = useState(() => readLocation().decisionId);
  const [boardItemId, setBoardItemId] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void listOrgs()
      .then((items) => {
        if (cancelled) return;
        setOrgs(items);
        setOrgId((current) =>
          items.some((org) => org.id === current)
            ? current
            : (items[0]?.id ?? ""),
        );
      })
      .catch((error) =>
        setActionError(
          error instanceof Error
            ? error.message
            : "failed to load organizations",
        ),
      );
    return () => {
      cancelled = true;
    };
  }, []);

  const refreshDiscoveryStatus = useCallback(async () => {
    if (!projectId) {
      setDiscoveryUnapproved(false);
      return;
    }
    try {
      setDiscoveryUnapproved(isUnapproved(await getDiscovery(projectId)));
    } catch {
      setDiscoveryUnapproved(false);
    }
  }, [projectId]);

  const refreshDiscoveryAfterChatWrite = useCallback(() => {
    if (discoveryRefreshTimer.current)
      clearTimeout(discoveryRefreshTimer.current);
    discoveryRefreshTimer.current = setTimeout(() => {
      discoveryRefreshTimer.current = null;
      void refreshDiscoveryStatus();
    }, 250);
  }, [refreshDiscoveryStatus]);

  useEffect(
    () => () => {
      if (discoveryRefreshTimer.current)
        clearTimeout(discoveryRefreshTimer.current);
    },
    [],
  );

  useEffect(() => {
    if (discoveryRefreshTimer.current) {
      clearTimeout(discoveryRefreshTimer.current);
      discoveryRefreshTimer.current = null;
    }
    void refreshDiscoveryStatus();
  }, [refreshDiscoveryStatus]);

  useEffect(() => {
    const changedOrg =
      previousOrgId.current !== "" && previousOrgId.current !== orgId;
    previousOrgId.current = orgId;
    try {
      if (orgId) localStorage.setItem(ORG_STORAGE_KEY, orgId);
      else localStorage.removeItem(ORG_STORAGE_KEY);
    } catch {
      // The selection remains available for this session.
    }
    if (orgId) void refreshProjects(orgId);
    if (changedOrg) {
      setProjectId("");
      setDecisionId(null);
      if (
        destinationRef.current === "decision-inbox" ||
        destinationRef.current === "org-workflow"
      ) {
        window.history.replaceState(
          {},
          "",
          destinationRef.current === "decision-inbox" ? "/decision-inbox" : "/org-workflow",
        );
      } else {
        window.history.replaceState({}, "", "/");
        setDestination("overview");
      }
    }
  }, [orgId, refreshProjects]);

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
    const onPop = () => {
      const route = readLocation();
      setDestination(route.destination);
      setAttemptId(route.attemptId);
      setDecisionId(route.decisionId);
    };
    window.addEventListener("popstate", onPop);
    return () => window.removeEventListener("popstate", onPop);
  }, []);

  useEffect(() => {
    if (!projectsLoaded) return;
    const route = readLocation();
    if (route.destination === "overview") {
      setDestination("overview");
      setDecisionId(null);
      return;
    }
    if (!route.slug) {
      setDestination(route.destination);
      setDecisionId(route.decisionId);
      return;
    }
    const project = projects.find((item) => item.slug === route.slug);
    if (project) {
      if (project.id !== projectId) setProjectId(project.id);
      setDestination(route.destination);
      setAttemptId(route.attemptId);
      setDecisionId(route.decisionId);
    } else {
      window.history.replaceState({}, "", "/");
      setDestination("overview");
      setAttemptId(null);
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
        next === "decision-inbox"
          ? "/decision-inbox"
          : next === "org-workflow"
            ? "/org-workflow"
          : next !== "overview" && active
            ? projectPath(active.slug, next)
            : "/";
      window.history.pushState({}, "", path);
      setDestination(next);
      setAttemptId(null);
      setDecisionId(null);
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
      setAttemptId(null);
      if (
        destination !== "overview" &&
        destination !== "decision-inbox" &&
        destination !== "org-workflow"
      ) {
        window.history.pushState(
          {},
          "",
          projectPath(project.slug, destination),
        );
      }
    },
    [destination, rememberProject],
  );

  const handleSelect = useCallback(
    (id: string) => {
      setProjectId(id);
      setAttemptId(null);
      const project = projects.find((item) => item.id === id);
      if (
        destination !== "overview" &&
        destination !== "decision-inbox" &&
        destination !== "org-workflow" &&
        project
      ) {
        window.history.pushState(
          {},
          "",
          projectPath(project.slug, destination),
        );
      }
    },
    [destination, projects],
  );

  const openDecision = useCallback((id: string) => {
    window.history.pushState(
      {},
      "",
      `/decision-inbox?decision=${encodeURIComponent(id)}`,
    );
    setDestination("decision-inbox");
    setDecisionId(id);
  }, []);

  const openDecisionBoard = useCallback(
    (item: { id: string; project_id: string; project_slug: string }) => {
      const project = projects.find((entry) => entry.id === item.project_id);
      if (!project) return;
      rememberProject(project);
      setProjectId(project.id);
      setBoardItemId(item.id);
      window.history.pushState({}, "", `/projects/${project.slug}/board`);
      setDestination("board");
      setDecisionId(null);
    },
    [projects, rememberProject],
  );

  const handleCreate = async (name: string): Promise<string | null> => {
    setBusy(true);
    setActionError(null);
    try {
      if (!orgId) throw new Error("choose an organization first");
      const project = await createProject(orgId, name);
      await refreshProjects(orgId);
      rememberProject(project);
      setProjectId(project.id);
      setAttemptId(null);
      if (
        destination !== "overview" &&
        destination !== "decision-inbox" &&
        destination !== "org-workflow"
      ) {
        window.history.pushState(
          {},
          "",
          projectPath(project.slug, destination),
        );
      }
      return null;
    } catch (error) {
      return error instanceof Error ? error.message : "the request failed";
    } finally {
      setBusy(false);
    }
  };

  const handleRename = (id: string, name: string) =>
    run(async () => {
      await renameProject(id, name);
      await refreshProjects(orgId);
    });

  const handleDelete = (id: string) =>
    run(async () => {
      await deleteProject(id);
      await refreshProjects(orgId);
      if (projectId === id) {
        setProjectId("");
        window.history.pushState({}, "", "/");
        setDestination("overview");
      }
    });

  const currentRole = orgs.find((org) => org.id === orgId)?.role ?? undefined;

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
              aria-current={destination === "overview" ? "page" : undefined}
              onClick={() => navigate("overview")}
            >
              Overview
            </button>
            <button
              type="button"
              className={destination === "board" ? "active" : ""}
              aria-current={destination === "board" ? "page" : undefined}
              onClick={() => navigate("board")}
            >
              Board
            </button>
            <button
              type="button"
              className={destination === "discovery" ? "active" : ""}
              aria-current={destination === "discovery" ? "page" : undefined}
              aria-label={
                discoveryUnapproved
                  ? "Discovery, unapproved changes"
                  : "Discovery"
              }
              onClick={() => navigate("discovery")}
            >
              Discovery
              {discoveryUnapproved ? (
                <span className="rail-marker" title="Unapproved changes">
                  Unapproved
                </span>
              ) : null}
            </button>
            <button
              type="button"
              className={destination === "chat" ? "active" : ""}
              aria-current={destination === "chat" ? "page" : undefined}
              onClick={() => navigate("chat")}
            >
              Chat
            </button>
            <button
              type="button"
              className={destination === "decision-inbox" ? "active" : ""}
              aria-current={
                destination === "decision-inbox" ? "page" : undefined
              }
              onClick={() => navigate("decision-inbox")}
            >
              Decision Inbox
            </button>
            <button
              type="button"
              className={destination === "org-workflow" ? "active" : ""}
              aria-current={destination === "org-workflow" ? "page" : undefined}
              onClick={() => navigate("org-workflow")}
            >
              Organization workflow
            </button>
            {projectId ? (
              <button
                type="button"
                className={destination === "customers" ? "active" : ""}
                aria-current={destination === "customers" ? "page" : undefined}
                onClick={() => navigate("customers")}
              >
                Customers
              </button>
            ) : null}
            {projectId ? (
              <button
                type="button"
                className={destination === "project-workflow" ? "active" : ""}
                aria-current={destination === "project-workflow" ? "page" : undefined}
                onClick={() => navigate("project-workflow")}
              >
                Project workflow
              </button>
            ) : null}
            <button
              type="button"
              className={destination === "attempts" ? "active" : ""}
              aria-current={destination === "attempts" ? "page" : undefined}
              onClick={() => navigate("attempts")}
            >
              Attempts
            </button>
          </nav>

          <div className="project-sidebar">
            {orgs.length > 0 && (
              <label className="org-switcher">
                Organization
                <select
                  aria-label="Organization"
                  value={orgId}
                  onChange={(event) => setOrgId(event.target.value)}
                >
                  {orgs.map((org) => (
                    <option key={org.id} value={org.id}>
                      {org.name}
                    </option>
                  ))}
                </select>
              </label>
            )}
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
          </div>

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
              <OverviewPage
                onOpenBoard={(project) => navigate("board", project)}
              />
            ) : destination === "board" ? (
              <BoardPage
                focusItemId={boardItemId}
                role={currentRole}
                onFocused={() => setBoardItemId(null)}
                onOpenDecision={openDecision}
              />
            ) : destination === "discovery" ? (
              <DiscoveryPage onUnapprovedChange={setDiscoveryUnapproved} />
            ) : destination === "attempts" ? (
              <AttemptsPage attemptId={attemptId} />
            ) : destination === "decision-inbox" ? (
              <DecisionInboxPage
                orgId={orgId}
                role={currentRole}
                decisionId={decisionId}
                onSelectDecision={(id) => {
                  const path = id
                    ? `/decision-inbox?decision=${encodeURIComponent(id)}`
                    : "/decision-inbox";
                  window.history.pushState({}, "", path);
                  setDecisionId(id);
                }}
                onOpenBoard={openDecisionBoard}
              />
            ) : destination === "org-workflow" ? (
              <OrgWorkflowSettingsPage
                orgId={orgId}
                role={currentRole}
              />
            ) : destination === "project-workflow" ? (
              <ProjectWorkflowSettingsPage projectId={projectId} />
            ) : destination === "customers" ? (
              <CustomersPage onOpenDecision={openDecision} />
            ) : (
              <ChatPage onDiscoveryChanged={refreshDiscoveryAfterChatWrite} />
            )}
          </main>
        </div>
      </div>
    </ShellContext.Provider>
  );
}
