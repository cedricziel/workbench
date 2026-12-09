import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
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
  discovery_revision: 1,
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

const boardFailed: Attempt = {
  ...failed,
  id: "attempt-4",
  prompt: "add a menu page (stale prompt)",
  work_item_id: "item-1",
};

const running: Attempt = {
  id: "attempt-2",
  project_id: project.id,
  discovery_revision: 1,
  prompt: "add opening hours",
  stage: "building",
  logs: [{ at: "2026-01-01T11:00:00Z", message: "attempt queued" }],
  error: null,
  deployment: null,
  created_at: "2026-01-01T11:00:00Z",
  updated_at: "2026-01-01T11:00:10Z",
};

const retried: Attempt = {
  ...running,
  id: "attempt-5",
  prompt: "the work item as it stands",
  stage: "queued",
  work_item_id: "item-1",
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

const userClick = (element: HTMLElement) => act(async () => { fireEvent.click(element); });

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });

describe("AttemptsPage", () => {
  const fetchMock = vi.fn();
  let attempts: Attempt[];
  let appStatus: number;
  let startResponse: () => Response;

  beforeEach(() => {
    resetAppStatus();
    attempts = [running, failed];
    appStatus = 200;
    startResponse = () => json(retried);
    fetchMock.mockReset();
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (init?.method === "HEAD") return new Response(null, { status: appStatus });
      if (url === `/api/projects/${project.id}/attempts`) return json(attempts);
      if (url === `/api/projects/${project.id}/work-items/item-1/start`) {
        return startResponse();
      }
      const one = attempts.find((item) => url === `/api/attempts/${item.id}`);
      return one ? json(one) : json({ error: "attempt not found" }, 404);
    });
    vi.stubGlobal("fetch", fetchMock);
  });
  afterEach(() => vi.unstubAllGlobals());

  it("lists attempts newest first as rows that link to their page", async () => {
    renderPage(null);
    const rows = await screen.findAllByRole("listitem");
    expect(rows).toHaveLength(2);
    expect(within(rows[0]).getByText("building")).toBeInTheDocument();
    expect(within(rows[0]).getByText("add opening hours")).toBeInTheDocument();
    expect(within(rows[0]).getByText("#attempt-")).toBeInTheDocument();
    expect(within(rows[1]).getByText("failed")).toBeInTheDocument();
    expect(within(rows[1]).getByRole("link")).toHaveAttribute(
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
    expect(within(row).getByText("#attempt- · local")).toBeInTheDocument();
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

  it("says plainly when the project has no attempts and offers chat", async () => {
    attempts = [];
    renderPage(null);
    expect(await screen.findByText("No attempts yet.")).toBeInTheDocument();
    expect(
      screen.getByText("Send a prompt in Chat, or call submit_attempt over MCP."),
    ).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Open Chat" })).toHaveAttribute(
      "href",
      "/projects/coffee-shop/chat",
    );
  });

  it("shows three skeleton rows while the list loads", async () => {
    let release: (response: Response) => void = () => {};
    fetchMock.mockImplementation((url: string, init?: RequestInit) =>
      init?.method === "HEAD"
        ? Promise.resolve(new Response(null, { status: 200 }))
        : new Promise<Response>((resolve) => {
            release = resolve;
          }),
    );
    const { container } = renderPage(null);
    const loading = await screen.findByRole("status", {
      name: "Loading attempts",
    });
    expect(loading.querySelectorAll(".skeleton-row")).toHaveLength(3);
    // Same shape as the real list, so the rows inherit its box.
    expect(
      loading.querySelectorAll(".panel > ul.rows > li > .row.skeleton-row"),
    ).toHaveLength(3);
    expect(screen.queryByText("No attempts yet.")).not.toBeInTheDocument();

    await act(async () => release(json(attempts)));
    expect(container.querySelector(".skeleton")).toBeNull();
    expect(await screen.findAllByRole("listitem")).toHaveLength(2);
  });

  it("names the failure and retries without leaking the raw error", async () => {
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    let failing = true;
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (init?.method === "HEAD") return new Response(null, { status: 200 });
      return failing
        ? json(
            { error: 'provider said {"code":500} at https://api.example.com/v1' },
            500,
          )
        : json(attempts);
    });
    const { container } = renderPage(null);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn't load attempts.");
    expect(container.textContent).not.toMatch(/provider said|example\.com|https?:|\{/);
    expect(consoleError).toHaveBeenCalled();
    expect(screen.queryByText("No attempts yet.")).not.toBeInTheDocument();

    failing = false;
    const listCalls = () =>
      fetchMock.mock.calls.filter(
        ([url]) => url === `/api/projects/${project.id}/attempts`,
      ).length;
    const before = listCalls();
    await userClick(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findAllByRole("listitem")).toHaveLength(2);
    expect(listCalls()).toBe(before + 1);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    consoleError.mockRestore();
  });

  it("renders the detail with prompt, error and the full log", async () => {
    renderPage("attempt-1");
    expect(await screen.findByText("add a menu page")).toBeInTheDocument();
    expect(screen.getByText("ATTEMPT #attempt- · FAILED")).toBeInTheDocument();
    expect(screen.getByText("Coffee Shop")).toBeInTheDocument();
    expect(screen.getByText("took 2m 5s")).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("Build failed: build exploded");
    expect(
      screen.getByRole("button", { name: "Retry attempt" }),
    ).toBeInTheDocument();
    const log = document.querySelector("pre.log");
    expect(log?.textContent).toMatch(/\d{1,2}:\d{2}:\d{2}.*  attempt queued\n/);
    expect(log?.textContent).toMatch(/  build exploded$/);
    expect(screen.getByText("← all attempts")).toHaveAttribute(
      "href",
      "/projects/coffee-shop/attempts",
    );
  });

  const posts = () =>
    fetchMock.mock.calls
      .filter(([, init]) => init?.method === "POST")
      .map(([url]) => url);

  it("retries a board attempt through its work item and lands on the new attempt", async () => {
    attempts = [boardFailed, retried];
    renderPage("attempt-4");
    await userClick(await screen.findByRole("button", { name: "Retry attempt" }));

    await waitFor(() =>
      expect(window.location.pathname).toBe(
        "/projects/coffee-shop/attempts/attempt-5",
      ),
    );
    expect(posts()).toEqual([
      `/api/projects/${project.id}/work-items/item-1/start`,
    ]);
    window.history.pushState({}, "", "/");
  });

  it("retries an unlinked attempt as a fresh submission with its prompt", async () => {
    const fresh = { ...running, id: "attempt-6", work_item_id: null };
    attempts = [failed, fresh];
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (init?.method === "HEAD") return new Response(null, { status: 200 });
      if (init?.method === "POST") return json(fresh);
      const one = attempts.find((item) => url === `/api/attempts/${item.id}`);
      return one ? json(one) : json({ error: "attempt not found" }, 404);
    });
    renderPage("attempt-1");
    await userClick(await screen.findByRole("button", { name: "Retry attempt" }));

    await waitFor(() =>
      expect(window.location.pathname).toBe(
        "/projects/coffee-shop/attempts/attempt-6",
      ),
    );
    const post = fetchMock.mock.calls.find(([, init]) => init?.method === "POST");
    expect(post?.[0]).toBe(`/api/projects/${project.id}/attempts`);
    expect(JSON.parse(String(post?.[1]?.body))).toEqual({
      prompt: "add a menu page",
    });
    window.history.pushState({}, "", "/");
  });

  it("says the card already has an attempt running when the board refuses the retry", async () => {
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    startResponse = () =>
      json({ error: "work item already has an active attempt" }, 409);
    attempts = [boardFailed];
    renderPage("attempt-4");
    await userClick(await screen.findByRole("button", { name: "Retry attempt" }));

    await waitFor(() =>
      expect(screen.getByRole("alert")).toHaveTextContent(
        "The retry was not submitted: this card already has an attempt running. Retry once it finishes.",
      ),
    );
    const alert = screen.getByRole("alert");
    expect(alert.textContent).not.toContain(
      "work item already has an active attempt",
    );
    expect(alert.textContent).not.toMatch(/try again in a moment/i);
    expect(window.location.pathname).not.toMatch(/attempt-5/);
    consoleError.mockRestore();
  });

  it("keeps the try-again note when the retry never reached the server", async () => {
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    startResponse = () => {
      throw new TypeError("Failed to fetch");
    };
    attempts = [boardFailed];
    renderPage("attempt-4");
    await userClick(await screen.findByRole("button", { name: "Retry attempt" }));

    await waitFor(() =>
      expect(screen.getByRole("alert")).toHaveTextContent(
        "The retry was not submitted. Try again in a moment.",
      ),
    );
    consoleError.mockRestore();
  });

  it("keeps the retry button focused and enabled while the retry is in flight", async () => {
    const startUrl = `/api/projects/${project.id}/work-items/item-1/start`;
    let release: (response: Response) => void = () => {};
    const held = new Promise<Response>((resolve) => {
      release = resolve;
    });
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (init?.method === "HEAD") return new Response(null, { status: appStatus });
      if (url === startUrl) return held;
      const one = attempts.find((item) => url === `/api/attempts/${item.id}`);
      return one ? json(one) : json({ error: "attempt not found" }, 404);
    });
    attempts = [boardFailed];
    renderPage("attempt-4");
    const retry = await screen.findByRole("button", { name: "Retry attempt" });
    retry.focus();
    await userClick(retry);

    expect(retry).toBeEnabled();
    expect(document.activeElement).toBe(retry);
    await userClick(retry);
    const starts = fetchMock.mock.calls.filter(
      ([url, init]) => init?.method === "POST" && url === startUrl,
    );
    expect(starts).toHaveLength(1);

    await act(async () => {
      release(json(retried));
    });
    await waitFor(() =>
      expect(window.location.pathname).toBe(
        "/projects/coffee-shop/attempts/attempt-5",
      ),
    );
    window.history.pushState({}, "", "/");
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

  it("shows the stage timeline with the current stage marked", async () => {
    renderPage("attempt-2");
    await screen.findByText("add opening hours");
    const steps = within(
      screen.getByRole("list", { name: "Stage timeline" }),
    ).getAllByRole("listitem");
    expect(steps.map((step) => step.textContent)).toEqual([
      "queued",
      "generating",
      "building",
      "deploying",
      "deployed",
    ]);
    expect(steps[0]).toHaveClass("done");
    expect(steps[1]).toHaveClass("done");
    expect(steps[2]).toHaveClass("current");
    expect(steps[3]).not.toHaveClass("done");
  });

  it("links to the deployment on the detail once there is one", async () => {
    attempts = [
      {
        ...running,
        stage: "deployed",
        deployment: { url: "/apps/x/", adapter: "local", target: "/d" },
      },
    ];
    renderPage("attempt-2");
    expect(
      await screen.findByRole("link", { name: "open deployment" }),
    ).toHaveAttribute("href", "/apps/x/");
  });

  it("disables 'open app' with a reason until an attempt has deployed", async () => {
    renderPage(null);
    await screen.findAllByRole("listitem");
    const control = screen.getByText("not deployed yet");
    expect(control).toHaveAttribute("aria-disabled", "true");
    expect(control).toHaveAttribute("title", expect.stringMatching(/first successful deployment/));
    expect(control.closest("a")).toBeNull();
    expect(screen.queryByText("open app")).not.toBeInTheDocument();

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
    expect(await screen.findByText("open app")).toHaveAttribute(
      "href",
      project.url,
    );
    expect(screen.queryByText("not deployed yet")).not.toBeInTheDocument();
  });

  it("offers a working 'open app' on a failed attempt when the app answers 200", async () => {
    renderPage("attempt-1");
    await screen.findByText("add a menu page");
    await waitFor(() =>
      expect(fetchMock).toHaveBeenCalledWith(project.url, { method: "HEAD" }),
    );
    expect(screen.getByText("open app")).toHaveAttribute("href", project.url);
    expect(screen.queryByText("not deployed yet")).not.toBeInTheDocument();
  });

  it("disables 'open app' with its reason on a failed attempt when the app answers 404", async () => {
    appStatus = 404;
    renderPage("attempt-1");
    const control = await screen.findByText("not deployed yet");
    expect(control).toHaveAttribute("aria-disabled", "true");
    expect(control).toHaveAttribute("title", expect.stringMatching(/first successful deployment/));
    expect(screen.queryByText("open app")).not.toBeInTheDocument();
  });

  it("keeps URLs, JSON bodies, credentials and the raw error out of the failure headline", async () => {
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => {});
    const raw =
      'generation failed:   provider 502 from https://api.example.com/v1/messages?key=abc {"error":"overloaded"} sk-ant-api03-AbCdEf123456_ghiJKL www.example.org/x\nsecond line';
    attempts = [
      {
        ...failed,
        error: raw,
        logs: [{ at: "2026-01-01T10:00:00Z", message: "attempt queued" }],
      },
    ];
    const { container } = renderPage("attempt-1");
    const alert = await screen.findByRole("alert");
    const headline = alert.querySelector(".headline")?.textContent ?? "";
    expect(headline).toMatch(/^Build failed: generation failed: provider 502 from/);
    expect(headline).not.toMatch(/\n/);
    expect(headline.length).toBeLessThanOrEqual("Build failed: ".length + 140);
    for (const forbidden of [
      "{",
      "}",
      '"error"',
      "overloaded",
      "sk-ant",
      "AbCdEf",
      "second line",
    ]) {
      expect(container.textContent).not.toContain(forbidden);
    }
    expect(container.textContent).not.toMatch(/https?|www|example\.(com|org)/i);
    expect(container.textContent).not.toContain(raw);
    expect(consoleError).toHaveBeenCalledWith("attempts: attempt failed", raw);
    consoleError.mockRestore();
  });

  it("caps a long failure headline to one line", async () => {
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => {});
    attempts = [
      {
        ...failed,
        error: `generation failed: ${"very long reason ".repeat(30)}\nsecond line`,
        logs: [],
      },
    ];
    renderPage("attempt-1");
    const alert = await screen.findByRole("alert");
    const headline = alert.querySelector(".headline")?.textContent ?? "";
    expect(headline).toMatch(/^Build failed: generation failed: very long reason/);
    expect(headline).toMatch(/…$/);
    expect(headline).not.toContain("second line");
    expect(headline.length).toBeLessThanOrEqual("Build failed: ".length + 140);
    consoleError.mockRestore();
  });

  it("keeps 'open app' disabled while a deployed app still answers 404", async () => {
    appStatus = 404;
    attempts = [{ ...running, stage: "deployed" }];
    renderPage(null);
    expect(await screen.findByText("not deployed yet")).toHaveAttribute(
      "aria-disabled",
      "true",
    );
    expect(screen.queryByText("open app")).not.toBeInTheDocument();
  });
});
