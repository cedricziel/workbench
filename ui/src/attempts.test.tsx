import { act, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetAppStatus } from "./applink";
import { AttemptsPage } from "./AttemptsPage";
import type { Attempt } from "./attempts";
import type { LiveEvent } from "./events";
import { LiveStateContext, type LiveContextValue } from "./live";
import type { Project } from "./projects";
import { ShellContext } from "./shell";

const project: Project = {
  id: "project-1",
  slug: "coffee-shop",
  name: "Coffee Shop",
  url: "/apps/projects/coffee-shop/",
  repository_url: "file:///repos/coffee-shop.git",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  deleted_at: null,
};

const failed: Attempt = {
  id: "attempt-1",
  project_id: project.id,
  prompt: "add a menu page",
  stage: "failed",
  logs: [
    { at: "2026-01-01T10:00:00Z", message: "attempt queued" },
    { at: "2026-01-01T10:00:30Z", message: "build exploded" },
  ],
  error: "build exploded",
  deployment: null,
  created_at: "2026-01-01T10:00:00Z",
  updated_at: "2026-01-01T10:02:05Z",
};

const running: Attempt = {
  id: "attempt-2",
  project_id: project.id,
  prompt: "add opening hours",
  stage: "building",
  logs: [{ at: "2026-01-01T11:00:00Z", message: "attempt queued" }],
  error: null,
  deployment: null,
  created_at: "2026-01-01T11:00:00Z",
  updated_at: "2026-01-01T11:00:10Z",
};

const listeners = new Set<(event: LiveEvent) => void>();
const emit = (event: LiveEvent) => {
  for (const listener of listeners) listener(event);
};

function renderPage(attemptId: string | null) {
  const live: LiveContextValue = {
    projects: [project],
    attempts: {},
    deleted: new Set(),
    loaded: true,
    error: null,
    connected: true,
    refreshProjects: async () => {},
    rememberProject: () => {},
    clearError: () => {},
    subscribe: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
  return render(
    <ShellContext.Provider
      value={{ projectId: project.id, projects: [project], selectProject: vi.fn() }}
    >
      <LiveStateContext.Provider value={live}>
        <AttemptsPage attemptId={attemptId} />
      </LiveStateContext.Provider>
    </ShellContext.Provider>,
  );
}

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });

describe("AttemptsPage", () => {
  const fetchMock = vi.fn();
  let attempts: Attempt[];
  let appStatus: number;

  beforeEach(() => {
    resetAppStatus();
    attempts = [running, failed];
    appStatus = 200;
    fetchMock.mockReset();
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (init?.method === "HEAD") return new Response(null, { status: appStatus });
      if (url === `/api/projects/${project.id}/attempts`) return json(attempts);
      const one = attempts.find((item) => url === `/api/attempts/${item.id}`);
      return one ? json(one) : json({ error: "attempt not found" }, 404);
    });
    vi.stubGlobal("fetch", fetchMock);
  });
  afterEach(() => vi.unstubAllGlobals());

  it("lists attempts newest first with stage, time, duration and error", async () => {
    renderPage(null);
    const rows = await screen.findAllByRole("listitem");
    expect(rows).toHaveLength(2);
    expect(within(rows[0]).getByText("building")).toBeInTheDocument();
    expect(within(rows[0]).getByText("elapsed 10s")).toBeInTheDocument();
    expect(within(rows[1]).getByText("failed")).toBeInTheDocument();
    expect(within(rows[1]).getByText("took 2m 5s")).toBeInTheDocument();
    expect(
      within(rows[1]).getByText("build exploded", { selector: "p.failure" }),
    ).toBeInTheDocument();
    expect(within(rows[1]).getByText("details")).toHaveAttribute(
      "href",
      "/projects/coffee-shop/attempts/attempt-1",
    );
    const listFetches = fetchMock.mock.calls.filter(
      ([url]) => url === `/api/projects/${project.id}/attempts`,
    );
    expect(listFetches).toHaveLength(1);
  });

  it("applies a live attempt.updated without refetching", async () => {
    renderPage(null);
    await screen.findAllByRole("listitem");
    const before = fetchMock.mock.calls.length;

    act(() =>
      emit({
        type: "attempt.updated",
        attempt: {
          ...running,
          stage: "deployed",
          updated_at: "2026-01-01T11:00:40Z",
          deployment: { url: project.url, adapter: "local", target: "/d" },
        },
      }),
    );

    const row = (await screen.findAllByRole("listitem"))[0];
    expect(within(row).getByText("deployed")).toBeInTheDocument();
    expect(within(row).getByText("took 40s")).toBeInTheDocument();
    expect(within(row).getByText("open deployment")).toBeInTheDocument();
    expect(fetchMock.mock.calls).toHaveLength(before);
  });

  it("prepends a newly queued attempt", async () => {
    renderPage(null);
    await screen.findAllByRole("listitem");
    act(() =>
      emit({
        type: "attempt.queued",
        attempt: {
          ...running,
          id: "attempt-3",
          stage: "queued",
          created_at: "2026-01-01T12:00:00Z",
          updated_at: "2026-01-01T12:00:00Z",
        },
      }),
    );
    const rows = await screen.findAllByRole("listitem");
    expect(rows).toHaveLength(3);
    expect(within(rows[0]).getByText("queued")).toBeInTheDocument();
  });

  it("says plainly when the project has no attempts", async () => {
    attempts = [];
    renderPage(null);
    expect(await screen.findByText("No attempts yet")).toBeInTheDocument();
    expect(screen.getByText("Start one from the board")).toHaveAttribute(
      "href",
      "/projects/coffee-shop/board",
    );
  });

  it("shows the error when the list cannot be fetched", async () => {
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) =>
      init?.method === "HEAD"
        ? new Response(null, { status: 200 })
        : json({ error: "database is locked" }, 500),
    );
    renderPage(null);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "database is locked",
    );
    expect(screen.queryByText("No attempts yet")).not.toBeInTheDocument();
  });

  it("renders the detail with prompt, error and the full log", async () => {
    renderPage("attempt-1");
    expect(await screen.findByText("add a menu page")).toBeInTheDocument();
    expect(screen.getByText("Coffee Shop")).toBeInTheDocument();
    expect(screen.getByText("took 2m 5s")).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("build exploded");
    const log = document.querySelector("pre.attempt-log");
    expect(log?.textContent).toMatch(/\d{1,2}:\d{2}:\d{2}.*  attempt queued\n/);
    expect(log?.textContent).toMatch(/  build exploded$/);
    expect(screen.getByText("← all attempts")).toHaveAttribute(
      "href",
      "/projects/coffee-shop/attempts",
    );
  });

  it("appends live log lines to the detail without refetching", async () => {
    renderPage("attempt-2");
    await screen.findByText("add opening hours");
    // The app-link HEAD probe starts from a passive effect that can run just
    // after the detail is visible; let it land so it is not mistaken for a
    // refetch caused by the log line.
    await waitFor(() =>
      expect(fetchMock).toHaveBeenCalledWith(project.url, { method: "HEAD" }),
    );
    const before = fetchMock.mock.calls.length;
    act(() =>
      emit({
        type: "attempt.updated",
        attempt: {
          ...running,
          logs: [
            ...running.logs,
            { at: "2026-01-01T11:00:20Z", message: "compiling the page" },
          ],
          updated_at: "2026-01-01T11:00:20Z",
        },
      }),
    );
    expect(await screen.findByText(/compiling the page/)).toBeInTheDocument();
    expect(fetchMock.mock.calls).toHaveLength(before);
  });

  it("labels the app 'no deployment yet' while its URL answers 404", async () => {
    appStatus = 404;
    renderPage(null);
    expect(await screen.findByText("no deployment yet")).toBeInTheDocument();
    expect(screen.queryByText("open app")).not.toBeInTheDocument();
  });
});
