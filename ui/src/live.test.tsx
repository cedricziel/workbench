import { act, render, screen, waitFor } from "@testing-library/react";
import { useEffect } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Attempt } from "./attempts";
import { LiveProvider, useLiveProjects } from "./live";
import { ProjectSidebar } from "./ProjectSidebar";
import { getAttempt, listProjects, type Project } from "./projects";

vi.mock("./projects", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./projects")>();
  return {
    ...actual,
    listProjects: vi.fn(),
    getAttempt: vi.fn(),
  };
});

type Listener = (event: MessageEvent) => void;

class FakeEventSource {
  static instances: FakeEventSource[] = [];
  readonly url: string;
  readonly listeners = new Map<string, Set<Listener>>();
  onopen: (() => void) | null = null;
  onerror: (() => void) | null = null;
  closed = false;

  constructor(url: string) {
    this.url = url;
    FakeEventSource.instances.push(this);
  }

  addEventListener(type: string, listener: EventListener) {
    const set = this.listeners.get(type) ?? new Set<Listener>();
    set.add(listener as Listener);
    this.listeners.set(type, set);
  }

  close() {
    this.closed = true;
  }

  emit(type: string, payload: unknown) {
    const event = {
      type,
      data: JSON.stringify(payload),
    } as MessageEvent;
    for (const listener of this.listeners.get(type) ?? []) listener(event);
  }
}

const project = (id: string, name: string): Project => ({
  id,
  slug: name.toLowerCase().replace(/\s+/g, "-"),
  name,
  url: `/apps/projects/${id}/`,
  repository_url: `file:///repos/${id}.git`,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  deleted_at: null,
});

const attempt: Attempt = {
  id: "a1",
  project_id: "p1",
  discovery_revision: 1,
  prompt: "build it",
  stage: "building",
  logs: [{ at: "2026-01-01T00:00:00Z", message: "attempt queued" }],
  error: null,
  deployment: null,
};

function Probe() {
  const { projects, attempts, deleted, loaded, connected, refreshProjects } = useLiveProjects();
  useEffect(() => { void refreshProjects("org-1"); }, [refreshProjects]);
  return (
    <div>
      <span data-testid="loaded">{String(loaded)}</span>
      <span data-testid="connected">{String(connected)}</span>
      <span data-testid="projects">
        {projects.map((item) => item.name).join(",")}
      </span>
      <span data-testid="attempts">
        {Object.values(attempts)
          .map((item) => `${item.id}:${item.stage}`)
          .join(",")}
      </span>
      <span data-testid="deleted">{[...deleted].join(",")}</span>
    </div>
  );
}

function SidebarHarness() {
  const { projects, refreshProjects } = useLiveProjects();
  useEffect(() => { void refreshProjects("org-1"); }, [refreshProjects]);
  return (
    <ProjectSidebar
      projects={projects}
      activeId=""
      busy={false}
      error={null}
      onSelect={() => {}}
      onCreate={async () => null}
      onRename={async () => {}}
      onDelete={async () => {}}
      onDismissError={() => {}}
    />
  );
}

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
  vi.mocked(listProjects).mockReset();
  vi.mocked(getAttempt).mockReset();
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("LiveProvider", () => {
  it("loads projects, applies events, and resyncs attempts and projects", async () => {
    vi.mocked(listProjects).mockResolvedValue([project("p1", "Coffee")]);
    vi.mocked(getAttempt).mockResolvedValue(attempt);

    render(
      <LiveProvider>
        <Probe />
      </LiveProvider>,
    );

    await waitFor(() =>
      expect(screen.getByTestId("projects")).toHaveTextContent("Coffee"),
    );
    expect(screen.getByTestId("loaded")).toHaveTextContent("true");
    expect(FakeEventSource.instances).toHaveLength(1);
    expect(FakeEventSource.instances[0].url).toBe("/api/events");

    const source = FakeEventSource.instances[0];
    act(() => source.onopen?.());
    expect(screen.getByTestId("connected")).toHaveTextContent("true");

    act(() => source.emit("project.created", project("p2", "Notes")));
    expect(screen.getByTestId("projects")).toHaveTextContent("Notes,Coffee");

    act(() => source.emit("attempt.updated", attempt));
    expect(screen.getByTestId("attempts")).toHaveTextContent("a1:building");

    vi.mocked(listProjects).mockResolvedValue([project("p2", "Notes")]);
    await act(async () => {
      source.emit("resync", { seq: 7 });
    });

    await waitFor(() => expect(listProjects).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(getAttempt).toHaveBeenCalledWith("a1"));
    await waitFor(() =>
      expect(screen.getByTestId("projects")).toHaveTextContent("Notes"),
    );
    expect(screen.getByTestId("deleted")).toHaveTextContent("p1");

    await act(async () => {
      source.onerror?.();
    });
    expect(screen.getByTestId("connected")).toHaveTextContent("false");
  });

  it("removes a deleted project and tracks its id", async () => {
    vi.mocked(listProjects).mockResolvedValue([project("p1", "Coffee")]);
    render(
      <LiveProvider>
        <Probe />
      </LiveProvider>,
    );
    await waitFor(() =>
      expect(screen.getByTestId("projects")).toHaveTextContent("Coffee"),
    );

    const source = FakeEventSource.instances[0];
    act(() =>
      source.emit("project.deleted", {
        ...project("p1", "Coffee"),
        deleted_at: "2026-01-02T00:00:00Z",
      }),
    );

    expect(screen.getByTestId("projects")).toBeEmptyDOMElement();
    expect(screen.getByTestId("deleted")).toHaveTextContent("p1");
  });

  it("ignores unknown events and malformed payloads", async () => {
    vi.mocked(listProjects).mockResolvedValue([]);
    render(
      <LiveProvider>
        <Probe />
      </LiveProvider>,
    );
    await waitFor(() => expect(listProjects).toHaveBeenCalledTimes(1));

    const source = FakeEventSource.instances[0];
    act(() => {
      source.emit("work_item.moved", { id: "w1" });
      source.emit("project.created", { id: "broken" });
    });

    expect(screen.getByTestId("projects")).toBeEmptyDOMElement();
  });

  it("updates the sidebar from events without refetching", async () => {
    vi.mocked(listProjects).mockResolvedValue([project("p1", "Coffee")]);
    render(
      <LiveProvider>
        <SidebarHarness />
      </LiveProvider>,
    );
    await screen.findByText("Coffee");

    const source = FakeEventSource.instances[0];
    act(() => source.emit("project.created", project("p2", "Notes")));
    await screen.findByText("Notes");

    act(() =>
      source.emit("project.updated", project("p1", "Roastery")),
    );
    await screen.findByText("Roastery");

    act(() =>
      source.emit("project.deleted", {
        ...project("p2", "Notes"),
        deleted_at: "2026-01-02T00:00:00Z",
      }),
    );
    await waitFor(() =>
      expect(screen.queryByText("Notes")).not.toBeInTheDocument(),
    );

    expect(listProjects).toHaveBeenCalledTimes(1);
  });
});
