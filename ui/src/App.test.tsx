import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import App from "./App";
import { LiveProvider } from "./live";

const orgs = [
  { id: "org-1", slug: "one", name: "One", role: "owner" },
  { id: "org-2", slug: "two", name: "Two", role: "member" },
];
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

function renderConsole(orgCount: number) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url === "/api/orgs")
        return new Response(JSON.stringify(orgs.slice(0, orgCount)));
      if (url === "/api/orgs/org-1/projects")
        return new Response(JSON.stringify([project]));
      if (url.endsWith("/workflow-policy")) {
        const orgId = url.includes("org-2") ? "org-2" : "org-1";
        return new Response(JSON.stringify({
          org_id: orgId,
          spec: { enabled: false, locked: false },
          preview: { enabled: false, locked: false },
          "operator-review": { enabled: false, locked: false },
          promote: { enabled: false, locked: false },
        }));
      }
      if (url.startsWith("/api/orgs/") && url.endsWith("/projects"))
        return new Response("[]");
      if (url === "/api/overview")
        return new Response(JSON.stringify({ projects: [] }));
      if (url.endsWith("/decision-inbox"))
        return new Response(
          JSON.stringify({ groups: [], answered_since_last_look: [] }),
        );
      if (url === "/auth/me")
        return new Response(
          JSON.stringify({ authenticated: false, mode: "disabled" }),
        );
      return new Response("{}", { status: 200 });
    }),
  );
  return render(
    <LiveProvider>
      <App />
    </LiveProvider>,
  );
}

afterEach(() => vi.unstubAllGlobals());

describe("organization switcher", () => {
  it("shows the only organization without offering another choice", async () => {
    renderConsole(1);
    const select = await screen.findByRole("combobox", {
      name: "Organization",
    });
    await waitFor(() => expect(select).toHaveValue("org-1"));
    expect(select.querySelectorAll("option")).toHaveLength(1);
    expect(await screen.findByText("Coffee")).toBeInTheDocument();
  });

  it("loads the selected organization's projects and clears the project on switch", async () => {
    localStorage.setItem("workbench.project", "project-1");
    renderConsole(2);
    const select = await screen.findByRole("combobox", {
      name: "Organization",
    });
    await screen.findByText("Coffee");
    fireEvent.change(select, { target: { value: "org-2" } });
    await waitFor(() => expect(select).toHaveValue("org-2"));
    expect(screen.queryByText("Coffee")).not.toBeInTheDocument();
    expect(localStorage.getItem("workbench.project")).toBeNull();
  });

  it("keeps the Decision Inbox open when switching organizations", async () => {
    localStorage.clear();
    renderConsole(2);
    fireEvent.click(
      await screen.findByRole("button", { name: "Decision Inbox" }),
    );
    expect(await screen.findByText("All clear")).toBeInTheDocument();
    fireEvent.change(screen.getByRole("combobox", { name: "Organization" }), {
      target: { value: "org-2" },
    });
    await waitFor(() =>
      expect(window.location.pathname).toBe("/decision-inbox"),
    );
    expect(
      screen.getByRole("heading", { name: "Decision Inbox" }),
    ).toBeInTheDocument();
  });

  it("keeps org workflow settings open when switching organizations", async () => {
    localStorage.clear();
    renderConsole(2);
    fireEvent.click(await screen.findByRole("button", { name: "Organization workflow" }));
    expect(await screen.findByText("Organization workflow gates")).toBeInTheDocument();
    fireEvent.change(screen.getByRole("combobox", { name: "Organization" }), {
      target: { value: "org-2" },
    });
    await waitFor(() => expect(window.location.pathname).toBe("/org-workflow"));
    expect(screen.getByText("Organization workflow gates")).toBeInTheDocument();
    expect(vi.mocked(globalThis.fetch).mock.calls.filter(([url]) =>
      String(url) === "/api/orgs/org-2/projects",
    )).toHaveLength(1);
  });
});

describe("decision inbox", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    localStorage.clear();
    window.history.pushState({}, "", "/");
  });

  it("keeps changed markers from the single inbox request in StrictMode", async () => {
    localStorage.clear();
    window.history.pushState({}, "", "/decision-inbox");
    const inbox = {
      groups: [],
      answered_since_last_look: [
        {
          id: "decision-seen",
          project_id: "project-1",
          project_slug: "coffee",
          project_name: "Coffee",
          question: "Keep the changed answer marker?",
          kind: "direction",
          answered_by: "cedric",
          answered_at: "2026-01-02T00:00:00Z",
        },
      ],
    };
    let releaseInbox!: (response: Response) => void;
    const inboxResponse = new Promise<Response>((resolve) => {
      releaseInbox = resolve;
    });
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url === "/api/orgs")
        return new Response(JSON.stringify(orgs.slice(0, 1)));
      if (url === "/api/orgs/org-1/projects")
        return new Response(JSON.stringify([project]));
      if (url === "/api/overview")
        return new Response(JSON.stringify({ projects: [] }));
      if (url === "/auth/me")
        return new Response(JSON.stringify({ authenticated: false }));
      if (url.endsWith("/decision-inbox")) return inboxResponse;
      return new Response("{}");
    });
    vi.stubGlobal("fetch", fetchMock);
    render(
      <StrictMode>
        <LiveProvider>
          <App />
        </LiveProvider>
      </StrictMode>,
    );
    releaseInbox(new Response(JSON.stringify(inbox)));
    expect(
      await screen.findByText("Keep the changed answer marker?"),
    ).toBeInTheDocument();
    expect(
      fetchMock.mock.calls.filter(([url]) =>
        String(url).endsWith("/decision-inbox"),
      ),
    ).toHaveLength(1);
  });

  it("shows an organization prompt for a decision URL without an organization", async () => {
    localStorage.clear();
    window.history.pushState({}, "", "/decision-inbox?decision=decision-1");
    renderConsole(0);
    expect(
      await screen.findByRole("heading", { name: "Select an organization" }),
    ).toBeInTheDocument();
    expect(screen.queryByText("Loading decision…")).not.toBeInTheDocument();
  });

  it("does not apply a late answer to the newly opened decision", async () => {
    localStorage.clear();
    window.history.pushState({}, "", "/decision-inbox");
    const makeDecision = (id: string, question: string) => ({
      id,
      project_id: "project-1",
      project_slug: "coffee",
      project_name: "Coffee",
      question,
      title: question,
      kind: "direction",
      blocking: "blocks-work",
      audience: "member",
      options: [{ value: "yes", label: "Yes" }],
      default_applied: null,
      answer_state: "open",
      answer: null,
      answered_by: null,
      answered_at: null,
      evidence: [],
      source_attempt_ids: [],
      affected_work_item_ids: [],
      affected_work_items: [],
      previous_decision_id: null,
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
      changed: false,
    });
    const first = makeDecision("decision-1", "Decision A");
    const second = makeDecision("decision-2", "Decision B");
    let releaseAnswer!: (response: Response) => void;
    const answerResponse = new Promise<Response>((resolve) => {
      releaseAnswer = resolve;
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url === "/api/orgs")
          return new Response(JSON.stringify(orgs.slice(0, 1)));
        if (url === "/api/orgs/org-1/projects")
          return new Response(JSON.stringify([project]));
        if (url === "/api/overview")
          return new Response(JSON.stringify({ projects: [] }));
        if (url === "/auth/me")
          return new Response(JSON.stringify({ authenticated: false }));
        if (url.endsWith("/decision-inbox"))
          return new Response(
            JSON.stringify({
              groups: [
                {
                  blocking: "blocks-work",
                  kind: "direction",
                  decisions: [first, second],
                },
              ],
              answered_since_last_look: [],
            }),
          );
        if (url.endsWith("/history")) {
          const decision = url.includes("decision-1") ? first : second;
          return new Response(JSON.stringify({ decision, events: [] }));
        }
        if (url.endsWith("/answer")) return answerResponse;
        return new Response("{}");
      }),
    );
    render(
      <LiveProvider>
        <App />
      </LiveProvider>,
    );
    fireEvent.click(await screen.findByRole("button", { name: /Decision A/ }));
    fireEvent.click(await screen.findByRole("radio", { name: "Yes" }));
    fireEvent.click(screen.getByRole("button", { name: "Submit answer" }));
    fireEvent.click(
      await screen.findByRole("button", { name: "← Decision Inbox" }),
    );
    fireEvent.click(await screen.findByRole("button", { name: /Decision B/ }));
    await screen.findByRole("heading", { name: "Decision B" });
    releaseAnswer(
      new Response(
        JSON.stringify({
          id: "event-1",
          decision_id: "decision-1",
          answer: "yes",
          subject: "cedric",
          created_at: "2026-01-02T00:00:00Z",
        }),
      ),
    );
    expect(
      await screen.findByText("open", { selector: "dd" }),
    ).toBeInTheDocument();
    expect(screen.queryByText("answered · yes")).not.toBeInTheDocument();
  });

  it("opens without a selected project, shows changes and answers without rereading the inbox", async () => {
    localStorage.clear();
    const inbox = {
      groups: [
        {
          blocking: "blocks-work",
          kind: "direction",
          decisions: [
            {
              id: "decision-1",
              project_id: "project-1",
              project_slug: "coffee",
              project_name: "Coffee",
              question: "Which sign-in method?",
              kind: "direction",
              blocking: "blocks-work",
              audience: "member",
              options: [{ value: "email", label: "Email" }],
              default_applied: null,
              answer_state: "open",
              evidence: [],
              source_attempt_ids: ["attempt-1"],
              affected_work_item_ids: [],
              created_at: "2026-01-01T00:00:00Z",
              updated_at: "2026-01-01T00:00:00Z",
              changed: true,
            },
          ],
        },
        {
          blocking: "blocks-release",
          kind: "wording-drift",
          decisions: [
            {
              id: "decision-2",
              project_id: "project-1",
              project_slug: "coffee",
              project_name: "Coffee",
              question: "Approve the button wording?",
              kind: "wording-drift",
              blocking: "blocks-release",
              audience: "member",
              options: [],
              default_applied: null,
              answer_state: "open",
              evidence: [],
              source_attempt_ids: ["attempt-2"],
              affected_work_item_ids: [],
              created_at: "2026-01-01T00:00:00Z",
              updated_at: "2026-01-01T00:00:00Z",
              changed: false,
            },
          ],
        },
      ],
      answered_since_last_look: [],
    };
    const history = {
      decision: {
        ...inbox.groups[0].decisions[0],
        title: "Which sign-in method?",
        evidence: [
          {
            attempt_id: "attempt-1",
            evidence: { detail: "Need simple login" },
            created_at: "2026-01-01T00:00:00Z",
          },
        ],
        answer: null,
        answered_by: null,
        answered_at: null,
        previous_decision_id: null,
        affected_work_items: [],
      },
      events: [],
    };
    const fetchMock = vi.fn(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        if (url === "/api/orgs")
          return new Response(JSON.stringify(orgs.slice(0, 1)));
        if (url === "/api/orgs/org-1/projects")
          return new Response(JSON.stringify([project]));
        if (url.startsWith("/api/orgs/") && url.includes("/projects"))
          return new Response(JSON.stringify([project]));
        if (url === "/api/overview")
          return new Response(JSON.stringify({ projects: [] }));
        if (url === "/auth/me")
          return new Response(JSON.stringify({ authenticated: false }));
        if (url.endsWith("/decision-inbox"))
          return new Response(JSON.stringify(inbox));
        if (url.endsWith("/history"))
          return new Response(JSON.stringify(history));
        if (url.endsWith("/answer"))
          return new Response(
            JSON.stringify({
              id: "event-1",
              decision_id: "decision-1",
              answer: "email",
              subject: "cedric",
              created_at: "2026-01-02T00:00:00Z",
            }),
          );
        if (url.endsWith("/decision-answers"))
          return new Response(
            JSON.stringify([
              {
                id: "event-2",
                decision_id: "decision-2",
                answer: "approved",
                subject: "cedric",
                created_at: "2026-01-02T00:00:00Z",
              },
            ]),
          );
        if (url.endsWith("/board"))
          return new Response(
            JSON.stringify({
              project_id: "project-1",
              stages: [
                {
                  id: "stage-1",
                  project_id: "project-1",
                  name: "Backlog",
                  position: 0,
                  auto_start: false,
                  on_success_stage_id: null,
                  max_retries: 3,
                  created_at: "2026-01-01T00:00:00Z",
                  updated_at: "2026-01-01T00:00:00Z",
                  items: [
                    {
                      id: "decision-1",
                      project_id: "project-1",
                      board_stage_id: "stage-1",
                      title: "Which sign-in method?",
                      description: "",
                      priority: "normal",
                      labels: [],
                      assignee: null,
                      position: 0,
                      retry_count: 0,
                      decision: {
                        kind: "direction",
                        question: "Which sign-in method?",
                        options: [{ value: "email", label: "Email" }],
                        default_applied: null,
                        blocking: "blocks-work",
                        audience: "member",
                        answer_state: "answered",
                        answer: "email",
                        answered_by: "cedric",
                        answered_at: "2026-01-02T00:00:00Z",
                        dedupe_key: "key",
                        previous_decision_id: null,
                      },
                      latest_attempt: null,
                    },
                  ],
                },
              ],
            }),
          );
        if (url.endsWith("/work-items/decision-1"))
          return new Response(
            JSON.stringify({
              ...history.decision,
              description: "",
              priority: "normal",
              labels: [],
              assignee: null,
              board_stage_id: "stage-1",
              position: 0,
              retry_count: 0,
              decision: {
                kind: "direction",
                question: "Which sign-in method?",
                options: [{ value: "email", label: "Email" }],
                default_applied: null,
                blocking: "blocks-work",
                audience: "member",
                answer_state: "answered",
                answer: "email",
                answered_by: "cedric",
                answered_at: "2026-01-02T00:00:00Z",
                dedupe_key: "key",
                previous_decision_id: null,
              },
              attempts: [],
            }),
          );
        if (String(init?.method) === "POST")
          return new Response("{}", { status: 201 });
        return new Response("{}");
      },
    );
    vi.stubGlobal("fetch", fetchMock);
    render(
      <LiveProvider>
        <App />
      </LiveProvider>,
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Decision Inbox" }),
    );
    expect(window.location.pathname).toBe("/decision-inbox");
    expect(
      await screen.findByText("Which sign-in method?"),
    ).toBeInTheDocument();
    expect(screen.getByText("Changed")).toBeInTheDocument();
    fireEvent.click(
      screen.getByRole("checkbox", {
        name: "Select Approve the button wording?",
      }),
    );
    fireEvent.click(
      screen.getByRole("button", {
        name: "Approve all selected wording changes",
      }),
    );
    await waitFor(() =>
      expect(
        screen.queryByRole("checkbox", {
          name: "Select Approve the button wording?",
        }),
      ).not.toBeInTheDocument(),
    );
    fireEvent.click(
      screen.getByRole("button", { name: /Which sign-in method/ }),
    );
    expect(
      await screen.findByText(
        (_content, element) =>
          element?.tagName === "PRE" &&
          element.textContent?.includes("Need simple login") === true,
      ),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("group", { name: "Choose an option" }),
    ).toBeInTheDocument();
    const freeText = screen.getByRole("textbox", {
      name: /Or enter a free-text answer/,
    });
    fireEvent.change(freeText, { target: { value: "€".repeat(1334) } });
    expect(
      screen.getByRole("button", { name: "Submit answer" }),
    ).toBeDisabled();
    fireEvent.click(screen.getByRole("radio", { name: "Email" }));
    fireEvent.click(screen.getByRole("button", { name: "Submit answer" }));
    await screen.findByText("answered · email");
    expect(
      fetchMock.mock.calls.filter(([url]) =>
        String(url).endsWith("/decision-inbox"),
      ),
    ).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "← Decision Inbox" }));
    expect(await screen.findAllByText(/answered by cedric/)).toHaveLength(2);
    fireEvent.click(
      screen.getByRole("button", { name: /Which sign-in method/ }),
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Open board item" }),
    );
    expect(window.location.pathname).toBe("/projects/coffee/board");
    expect(
      await screen.findByRole("button", { name: /Backlog/ }),
    ).toBeInTheDocument();
  });

  it("shows empty, unchanged, and inaccessible inbox states", async () => {
    localStorage.clear();
    window.history.pushState({}, "", "/decision-inbox");
    let inboxResponse = new Response(
      JSON.stringify({ groups: [], answered_since_last_look: [] }),
    );
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url === "/api/orgs")
          return new Response(JSON.stringify(orgs.slice(0, 1)));
        if (url === "/api/overview")
          return new Response(JSON.stringify({ projects: [] }));
        if (url.startsWith("/api/orgs/") && url.includes("/projects"))
          return new Response(JSON.stringify([project]));
        if (url.endsWith("/decision-inbox")) return inboxResponse;
        if (url === "/auth/me")
          return new Response(JSON.stringify({ authenticated: false }));
        return new Response("{}");
      }),
    );
    render(
      <LiveProvider>
        <App />
      </LiveProvider>,
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Decision Inbox" }),
    );
    expect(await screen.findByText("All clear")).toBeInTheDocument();

    inboxResponse = new Response(
      JSON.stringify({
        groups: [
          {
            blocking: "informational",
            kind: "spec-mismatch",
            decisions: [
              {
                id: "decision-2",
                project_id: "project-1",
                project_slug: "coffee",
                project_name: "Coffee",
                question: "Check the export",
                kind: "spec-mismatch",
                blocking: "informational",
                audience: "operator",
                options: [],
                default_applied: null,
                answer_state: "open",
                evidence: [],
                source_attempt_ids: [],
                affected_work_item_ids: [],
                created_at: "2026-01-01T00:00:00Z",
                updated_at: "2026-01-01T00:00:00Z",
                changed: false,
              },
            ],
          },
        ],
        answered_since_last_look: [],
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Refresh inbox" }));
    expect(await screen.findByText("Check the export")).toBeInTheDocument();
    expect(screen.queryByText("Changed")).not.toBeInTheDocument();

    inboxResponse = new Response(JSON.stringify({ error: "not found" }), {
      status: 404,
    });
    fireEvent.click(screen.getByRole("button", { name: "Refresh inbox" }));
    expect(
      await screen.findByText("This organization is unavailable."),
    ).toBeInTheDocument();
  });
});
