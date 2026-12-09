import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DiscoveryPage } from "./DiscoveryPage";
import { LiveStateContext, type LiveContextValue } from "./live";
import { ShellContext } from "./shell";

const persona = {
  id: "persona-1", org_id: "org-1", name: "Dana", role: "cafe owner",
  goals: ["serve customers"], pains: [], constraints: [], version: 3,
};
const rosterEntry = {
  project_id: "project-1", persona_id: persona.id, persona_version: 2,
  persona: { ...persona, version: 2, name: "Dana pinned" }, attached_at: "2026-01-01T00:00:00Z",
};
const story = {
  id: "story-1", project_id: "project-1", persona_id: persona.id,
  title: "Open a tab", as_a: "a customer", i_want: "to open a tab",
  so_that: "I can pay later", acceptance_criteria: ["The tab is saved"], priority: "must",
};
const job = {
  id: "job-1", project_id: "project-1", persona_id: persona.id,
  situation: "At closing time", motivation: "Reconcile the day",
  outcome: "Know the day's sales", workaround: null,
};
const revision = {
  id: "revision-1", project_id: "project-1", counter: 1,
  snapshot: { roster: [rosterEntry], stories: [story], jobs: [job] },
  digest: "sha256:one",
  persona_versions: [{ persona_id: persona.id, version: 2 }], created_by: "ada",
  created_at: "2026-01-01T00:00:00Z", approved_by: "Ada Lovelace", approved_at: "2026-01-02T00:00:00Z",
};
const approved = {
  roster: [rosterEntry],
  stories: [story],
  jobs: [job],
  newest_revision: revision,
  newest_approved_revision: revision,
};

const project = {
  id: "project-1",
  org_id: "org-1",
  slug: "coffee",
  name: "Coffee",
  url: "/apps/one/coffee/",
  repository_url: "file:///coffee.git",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  deleted_at: null,
};

function renderPage(
  data: unknown,
  personas: unknown[] = [persona],
  approvalStatus: 200 | 201 = 201,
  approvalRevision = revision,
) {
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.endsWith("/discovery")) return new Response(JSON.stringify(data));
    if (url.endsWith("/personas")) return new Response(JSON.stringify(personas));
    if (url.endsWith("/discovery/revisions")) {
      return new Response(JSON.stringify(approvalRevision), { status: approvalStatus });
    }
    return new Response("{}", { status: 200 });
  });
  vi.stubGlobal("fetch", fetchMock);
  const live: LiveContextValue = {
    projects: [], attempts: {}, deleted: new Set(), loaded: true, error: null,
    connected: true, refreshProjects: async () => {}, rememberProject: () => {},
    clearError: () => {}, subscribe: () => () => {},
  };
  const view = render(
    <LiveStateContext.Provider value={live}>
      <ShellContext.Provider value={{ projectId: project.id, projects: [project], selectProject: () => {} }}>
        <DiscoveryPage onUnapprovedChange={() => {}} />
      </ShellContext.Provider>
    </LiveStateContext.Provider>,
  );
  return { ...view, fetchMock };
}

function renderPageForProject(projectId: string) {
  const selectedProject = { ...project, id: projectId, name: projectId };
  const live: LiveContextValue = {
    projects: [], attempts: {}, deleted: new Set(), loaded: true, error: null,
    connected: true, refreshProjects: async () => {}, rememberProject: () => {},
    clearError: () => {}, subscribe: () => () => {},
  };
  return render(
    <LiveStateContext.Provider value={live}>
      <ShellContext.Provider value={{ projectId, projects: [selectedProject], selectProject: () => {} }}>
        <DiscoveryPage onUnapprovedChange={() => {}} />
      </ShellContext.Provider>
    </LiveStateContext.Provider>,
  );
}

afterEach(() => vi.unstubAllGlobals());

describe("Discovery destination", () => {
  it("shows an approved roster, stories, jobs and revision", async () => {
    renderPage(approved);

    expect(await screen.findAllByText("Dana pinned")).toHaveLength(2);
    expect(screen.getByText("v3 available")).toBeInTheDocument();
    expect(screen.getByText("Open a tab")).toBeInTheDocument();
    expect(screen.getByText("At closing time")).toBeInTheDocument();
    expect(screen.getByText(/Revision 1 approved by Ada Lovelace/)).toBeInTheDocument();
    expect(screen.queryByText("Unapproved changes")).not.toBeInTheDocument();
  });

  it("does not show a missing approver as null", async () => {
    renderPage({
      ...approved,
      newest_approved_revision: { ...revision, approved_by: null },
      newest_revision: { ...revision, approved_by: null },
    });

    expect(await screen.findByText(/Revision 1 approved ·/)).toBeInTheDocument();
    expect(screen.queryByText(/approved by null/)).not.toBeInTheDocument();
  });

  it("marks an edited working set and approves it with the HTTP action", async () => {
    const unapproved = { ...approved, stories: [...approved.stories, { ...story, id: "story-2", title: "Pay by card" }] };
    const { fetchMock } = renderPage(unapproved);

    expect(await screen.findByRole("region", { name: "Discovery revision" })).toHaveTextContent(/Unapproved changes\s*since revision 1/);
    fireEvent.click(screen.getByRole("button", { name: "Approve working set" }));

    await waitFor(() => expect(fetchMock).toHaveBeenCalledWith(
      "/api/projects/project-1/discovery/revisions",
      expect.objectContaining({ method: "POST" }),
    ));
    expect(await screen.findByText("Approved as revision 1")).toBeInTheDocument();
  });

  it("reloads the working set after approval", async () => {
    const unapproved = { ...approved, stories: [...approved.stories, { ...story, id: "story-2", title: "Pay by card" }] };
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith("/discovery")) {
        return new Response(JSON.stringify(fetchMock.mock.calls.filter(([call]) => String(call).endsWith("/discovery")).length === 1 ? unapproved : approved));
      }
      if (url.endsWith("/personas")) return new Response(JSON.stringify([persona]));
      if (url.endsWith("/discovery/revisions") && init?.method === "POST") {
        return new Response(JSON.stringify(revision), { status: 201 });
      }
      return new Response("{}", { status: 200 });
    });
    vi.stubGlobal("fetch", fetchMock);
    const live: LiveContextValue = {
      projects: [], attempts: {}, deleted: new Set(), loaded: true, error: null,
      connected: true, refreshProjects: async () => {}, rememberProject: () => {},
      clearError: () => {}, subscribe: () => () => {},
    };
    render(
      <LiveStateContext.Provider value={live}>
        <ShellContext.Provider value={{ projectId: project.id, projects: [project], selectProject: () => {} }}>
          <DiscoveryPage onUnapprovedChange={() => {}} />
        </ShellContext.Provider>
      </LiveStateContext.Provider>,
    );

    fireEvent.click(await screen.findByRole("button", { name: "Approve working set" }));

    await screen.findByText("Approved as revision 1");
    await waitFor(() => expect(screen.queryByText("Pay by card")).not.toBeInTheDocument());
    expect(fetchMock.mock.calls.filter(([call]) => String(call).endsWith("/discovery"))).toHaveLength(2);
  });

  it("ignores a slow response after switching projects", async () => {
    let resolveFirst!: (response: Response) => void;
    const firstDiscovery = new Promise<Response>((resolve) => { resolveFirst = resolve; });
    const fetchMock = vi.fn((input: RequestInfo | URL) => {
      const url = String(input);
      if (url === "/api/projects/project-1/discovery") return firstDiscovery;
      if (url.endsWith("/discovery")) {
        const secondProject = {
          ...approved,
          roster: [{ ...rosterEntry, persona: { ...rosterEntry.persona, name: "Project Two Persona" } }],
          stories: [], jobs: [], newest_revision: null, newest_approved_revision: null,
        };
        return Promise.resolve(new Response(JSON.stringify(secondProject)));
      }
      return Promise.resolve(new Response(JSON.stringify([])));
    });
    vi.stubGlobal("fetch", fetchMock);
    const view = renderPageForProject("project-1");
    view.rerender(
      <LiveStateContext.Provider value={{
        projects: [], attempts: {}, deleted: new Set(), loaded: true, error: null,
        connected: true, refreshProjects: async () => {}, rememberProject: () => {},
        clearError: () => {}, subscribe: () => () => {},
      }}>
        <ShellContext.Provider value={{ projectId: "project-2", projects: [{ ...project, id: "project-2", name: "project-2" }], selectProject: () => {} }}>
          <DiscoveryPage onUnapprovedChange={() => {}} />
        </ShellContext.Provider>
      </LiveStateContext.Provider>,
    );
    expect(await screen.findByText("Project Two Persona")).toBeInTheDocument();
    resolveFirst(new Response(JSON.stringify(approved)));
    await waitFor(() => expect(screen.queryByText("Dana pinned")).not.toBeInTheDocument());
    expect(fetchMock.mock.calls.some(([url]) => url === "/api/projects/project-1/discovery")).toBe(true);
    expect(fetchMock.mock.calls.some(([url]) => url === "/api/projects/project-2/discovery")).toBe(true);
  });

  it("offers retry and keeps approval disabled after a load error", async () => {
    let discoveryAttempts = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/discovery")) {
        discoveryAttempts += 1;
        return discoveryAttempts === 1
          ? new Response(JSON.stringify({ error: "temporarily unavailable" }), { status: 503 })
          : new Response(JSON.stringify(approved));
      }
      if (url.endsWith("/personas")) return new Response(JSON.stringify([persona]));
      return new Response("{}", { status: 200 });
    });
    vi.stubGlobal("fetch", fetchMock);
    const live: LiveContextValue = {
      projects: [], attempts: {}, deleted: new Set(), loaded: true, error: null,
      connected: true, refreshProjects: async () => {}, rememberProject: () => {},
      clearError: () => {}, subscribe: () => () => {},
    };
    render(
      <LiveStateContext.Provider value={live}>
        <ShellContext.Provider value={{ projectId: project.id, projects: [project], selectProject: () => {} }}>
          <DiscoveryPage onUnapprovedChange={() => {}} />
        </ShellContext.Provider>
      </LiveStateContext.Provider>,
    );

    expect(await screen.findByRole("alert")).toHaveTextContent("temporarily unavailable");
    expect(screen.getByRole("button", { name: "Approve working set" })).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Open a tab")).toBeInTheDocument();
  });

  it("reports when approval reuses an existing revision", async () => {
    const updatedStory = { ...story, id: "story-2", title: "Pay by card" };
    const unapproved = { ...approved, stories: [...approved.stories, updatedStory] };
    const reusedRevision = {
      ...revision,
      snapshot: { roster: [rosterEntry], stories: [story, updatedStory], jobs: [job] },
    };
    renderPage(unapproved, [persona], 200, reusedRevision);

    fireEvent.click(await screen.findByRole("button", { name: "Approve working set" }));

    expect(await screen.findByText("Already approved as revision 1")).toBeInTheDocument();
  });

  it("explains how to start when the working set is empty", async () => {
    renderPage({ roster: [], stories: [], jobs: [], newest_revision: null, newest_approved_revision: null }, []);

    expect(await screen.findByText("Who it's for")).toBeInTheDocument();
    expect(screen.getByText(/Describe who the app is for in Chat/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Approve working set" })).toBeDisabled();
  });
});
