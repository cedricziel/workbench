import { expect, test } from "@playwright/test";
import { org, stubDiscoveryRoutes, stubOrganizations } from "./api";

const project = {
  id: "project-1",
  org_id: org.id,
  slug: "coffee-shop",
  name: "Coffee Shop",
  url: `/apps/${org.slug}/coffee-shop/`,
  repository_url: "file:///data/repos/coffee-shop.git",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  deleted_at: null,
};

const attempt = {
  id: "attempt-1",
  project_id: project.id,
  prompt: "add a page",
  stage: "deployed",
  logs: [{ at: "2026-01-01T00:00:00Z", message: "attempt queued" }],
  error: null,
  deployment: {
    url: `/apps/${org.slug}/coffee-shop/`,
    adapter: "local",
    target: "/data/deployments/project-1/attempt-1",
  },
};

const chat = [
  'data: {"content":[',
  '{"type":"tool-call","toolCallId":"call-1","toolName":"submit_attempt","args":{"project_id":"project-1"},"result":',
  JSON.stringify(attempt),
  "},",
  '{"type":"tool-call","toolCallId":"call-2","toolName":"submit_attempt","args":{},"result":{"error":"attempt not found"},"isError":true}',
  ',{"type":"tool-call","toolCallId":"call-3","toolName":"write_discovery","args":{"operations":[{"type":"create_persona","arguments":{"name":"Dana"}},{"type":"create_story","arguments":{"title":"Open a tab"}}]},"result":{"applied":2},"approval":{"id":"appr-allowed","approved":true}}',
  ',{"type":"tool-call","toolCallId":"call-4","toolName":"write_discovery","args":{"operations":[{"type":"create_persona","arguments":{"name":"Denied persona"}}]},"result":{"error":"write declined"},"isError":true,"approval":{"id":"appr-denied","approved":false}}',
  ',{"type":"tool-call","toolCallId":"call-5","toolName":"write_discovery","args":{"operations":[{"type":"create_story","arguments":{"title":"Broken story"}}]},"result":{"error":"persona is not on the roster"},"isError":true,"approval":{"id":"appr-error","approved":true}}',
  ',{"type":"tool-call","toolCallId":"call-6","toolName":"get_discovery","args":{"project_id":"project-1"},"result":{"roster":[{}],"stories":[{},{}],"jobs":[]}}',
  ',{"type":"tool-call","toolCallId":"call-7","toolName":"search_personas","args":{"query":"cafe"},"result":[{}]}',
  '],"status":"complete"}',
].join("");

test("renders the console, a tool card, and an error card", async ({
  page,
}) => {
  await page.route("**/auth/me", (route) =>
    route.fulfill({
      json: { authenticated: false, mode: "disabled" },
    }),
  );
  await stubOrganizations(page, [project]);
  await page.route(`**/api/projects/${project.id}/discovery`, (route) =>
    route.fulfill({ json: {
      roster: [], stories: [], jobs: [], newest_revision: null,
      newest_approved_revision: null,
    } }),
  );
  const thread = {
    id: "thread-1",
    title: "Coffee Shop",
    project_id: null,
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
  };
  await page.route(/\/api\/threads/, (route) => {
    const url = new URL(route.request().url());
    const body =
      route.request().method() === "POST"
        ? thread
        : url.pathname.endsWith("/threads")
          ? [thread]
          : { ...thread, messages: [] };
    return route.fulfill({ json: body });
  });
  await page.route("**/api/events", (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: ": connected\n\n",
    }),
  );
  await page.route("**/api/chat", (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: `${chat}\n\ndata: [DONE]\n\n`,
    }),
  );

  await page.goto("/projects/coffee-shop/chat");

  await expect(page.getByRole("heading", { name: "workbench" })).toBeVisible();
  await expect(
    page.getByText("Coffee Shop", { exact: true }).first(),
  ).toBeVisible();

  await page.getByRole("button", { name: "Chat" }).click();

  await page
    .getByPlaceholder("Describe the app or the change…")
    .fill("add a page");
  await page.getByRole("button", { name: "Send" }).click();

  await expect(page.getByText("Attempt deployed")).toBeVisible();
  await expect(page.getByRole("alert").filter({ hasText: "attempt not found" })).toBeVisible();
  await expect(page.getByText("Allowed. These records are in the unapproved working set.")).toBeVisible();
  await expect(page.getByText("Dana")).toBeVisible();
  await expect(page.getByText("Open a tab")).toBeVisible();
  await expect(page.getByRole("alert").filter({ hasText: "write declined" })).toBeVisible();
  await expect(page.getByRole("alert").filter({ hasText: "persona is not on the roster" })).toBeVisible();
  await expect(page.getByText("1 roster · 2 stories · 0 jobs")).toBeVisible();
  await expect(page.getByText("1 matching personas")).toBeVisible();
});

test("opens Discovery and approves the mocked working set", async ({ page }) => {
  await page.route("**/auth/me", (route) =>
    route.fulfill({ json: { authenticated: false, mode: "disabled" } }),
  );
  await stubOrganizations(page, [project]);
  await page.route("**/api/events", (route) =>
    route.fulfill({ status: 200, contentType: "text/event-stream", body: ": connected\n\n" }),
  );
  const persona = {
    id: "persona-1", org_id: org.id, name: "Dana", role: "cafe owner",
    goals: [], pains: [], constraints: [], version: 2, origin: "human",
    created_by: "ada", updated_by: "ada", created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z", archived_at: null,
  };
  const rosterEntry = {
    project_id: project.id, persona_id: persona.id, persona_version: 2,
    persona, attached_at: "2026-01-01T00:00:00Z",
  };
  const view = {
    roster: [rosterEntry], stories: [], jobs: [], newest_revision: null,
    newest_approved_revision: null,
  };
  const revision = {
    id: "revision-1", project_id: project.id, counter: 1,
    snapshot: { roster: [rosterEntry], stories: [], jobs: [] }, digest: "sha256:one",
    persona_versions: [{ persona_id: persona.id, version: 2 }], created_by: "ada",
    created_at: "2026-01-01T00:00:00Z", approved_by: "Ada Lovelace",
    approved_at: "2026-01-02T00:00:00Z",
  };
  await stubDiscoveryRoutes(page, project.id, org.id, view, [persona], { revision, status: 201 });

  await page.goto("/projects/coffee-shop/discovery");

  await expect(page.getByRole("heading", { name: "Discovery" })).toBeVisible();
  await expect(page.getByText("Unapproved changes")).toBeVisible();
  await expect(page.getByRole("button", { name: /Discovery, unapproved changes/ })).toBeVisible();
  await page.getByRole("button", { name: "Approve working set" }).click();
  await expect(page.getByRole("status")).toHaveText("Approved as revision 1");
  await expect(page.getByRole("button", { name: /Discovery, unapproved changes/ })).toHaveCount(0);
});

test("lists, creates, renames, and deletes threads", async ({ page }) => {
  type Row = {
    id: string;
    title: string;
    project_id: string | null;
    created_at: string;
    updated_at: string;
  };
  let rows: Row[] = [
    {
      id: "thread-1",
      title: "First",
      project_id: null,
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
    },
    {
      id: "thread-2",
      title: "Second",
      project_id: null,
      created_at: "2026-01-01T00:00:01Z",
      updated_at: "2026-01-01T00:00:01Z",
    },
  ];

  await page.route("**/auth/me", (route) =>
    route.fulfill({ json: { authenticated: false, mode: "disabled" } }),
  );
  await stubOrganizations(page, []);
  await page.route(/\/api\/events/, (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: ": connected\n\n",
    }),
  );
  await page.route("**/api/chat", (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: 'data: {"content":[{"type":"text","text":"hi"}],"status":"complete"}\n\ndata: [DONE]\n\n',
    }),
  );
  await page.route(/\/api\/threads/, (route) => {
    const request = route.request();
    const url = new URL(request.url());
    const method = request.method();
    const parts = url.pathname.split("/").filter(Boolean);
    const id = parts[2];
    if (method === "GET" && !id) return route.fulfill({ json: rows });
    if (method === "GET" && id) {
      const row = rows.find((item) => item.id === id);
      return route.fulfill({ json: { ...row, messages: [] } });
    }
    if (method === "POST") {
      const now = new Date().toISOString();
      const row = {
        id: `thread-${rows.length + 1}`,
        title: "New conversation",
        project_id: null,
        created_at: now,
        updated_at: now,
      };
      rows.push(row);
      return route.fulfill({ json: row });
    }
    if (method === "PATCH" && id) {
      const body = request.postDataJSON() as { title?: string };
      rows = rows.map((item) =>
        item.id === id ? { ...item, title: body.title ?? item.title } : item,
      );
      return route.fulfill({ json: rows.find((item) => item.id === id) });
    }
    if (method === "DELETE" && id) {
      rows = rows.filter((item) => item.id !== id);
      return route.fulfill({ status: 204 });
    }
    return route.fulfill({ status: 404 });
  });

  await page.goto("/");
  await page.getByRole("button", { name: "Chat" }).click();

  await expect(page.getByRole("button", { name: "First" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Second" })).toBeVisible();

  await page.getByRole("button", { name: "New" }).click();
  await page
    .getByPlaceholder("Describe the app or the change…")
    .fill("hello");
  await page.getByRole("button", { name: "Send" }).click();
  await expect(page.getByRole("button", { name: "hello" })).toBeVisible();

  await page.getByRole("button", { name: "Rename" }).last().click();
  await page.getByLabel("Conversation title").fill("Renamed");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("button", { name: "Renamed" })).toBeVisible();

  await page.getByRole("button", { name: "Delete" }).last().click();
  await expect(page.getByRole("button", { name: "Renamed" })).toHaveCount(0);
});

test("selects the project created in an unscoped thread", async ({ page }) => {
  const project = {
    id: "project-9",
    org_id: org.id,
    slug: "new-shop",
    name: "New Shop",
    url: `/apps/${org.slug}/new-shop/`,
    repository_url: "file:///data/repos/new-shop.git",
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
    deleted_at: null,
  };
  const thread = {
    id: "thread-1",
    title: "New conversation",
    project_id: null,
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
  };

  await page.route("**/auth/me", (route) =>
    route.fulfill({ json: { authenticated: false, mode: "disabled" } }),
  );
  await stubOrganizations(page, [project]);
  await page.route(/\/api\/events/, (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: ": connected\n\n",
    }),
  );
  await page.route(/\/api\/threads/, (route) => {
    const url = new URL(route.request().url());
    return route.fulfill({
      json: url.pathname.endsWith("/threads")
        ? [thread]
        : { ...thread, messages: [] },
    });
  });
  await page.route("**/api/chat", (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: `data: {"content":[{"type":"tool-call","toolCallId":"call-1","toolName":"create_project","args":{},"result":${JSON.stringify(project)}}],"status":"complete"}\n\ndata: [DONE]\n\n`,
    }),
  );

  await page.goto("/");
  await page.getByRole("button", { name: "Chat" }).click();
  await page
    .getByPlaceholder("Describe the app or the change…")
    .fill("create a shop");
  await page.getByRole("button", { name: "Send" }).click();

  await expect(
    page.getByRole("button", { name: /New Shop/ }),
  ).toHaveAttribute("aria-current", "true");
});

test("asks for approval before a write tool", async ({ page }) => {
  const thread = {
    id: "thread-1",
    title: "Approval",
    project_id: null,
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
  };
  let approved: boolean | undefined;
  let calls = 0;

  await page.route("**/auth/me", (route) =>
    route.fulfill({ json: { authenticated: false, mode: "disabled" } }),
  );
  await stubOrganizations(page, []);
  await page.route(/\/api\/events/, (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: ": connected\n\n",
    }),
  );
  await page.route(/\/api\/threads/, (route) => {
    const url = new URL(route.request().url());
    return route.fulfill({
      json: url.pathname.endsWith("/threads")
        ? [thread]
        : { ...thread, messages: [] },
    });
  });
  await page.route("**/api/chat", (route) => {
    calls += 1;
    if (calls === 1) {
      return route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body: 'data: {"content":[{"type":"tool-call","toolCallId":"call-1","toolName":"create_project","args":{"name":"Shop"},"approval":{"id":"appr-1"}}],"status":"requires_action"}\n\n',
      });
    }
    const body = route.request().postDataJSON() as {
      messages: { content: { approval?: { approved?: boolean } }[] }[];
    };
    approved = body.messages
      .flatMap((message) => message.content)
      .find((part) => part.approval)?.approval?.approved;
    return route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: 'data: {"content":[{"type":"tool-call","toolCallId":"call-1","toolName":"create_project","args":{"name":"Shop"},"result":{"error":"boom"},"isError":true},{"type":"text","text":"done"}],"status":"complete"}\n\ndata: [DONE]\n\n',
    });
  });

  await page.goto("/");
  await page.getByRole("button", { name: "Chat" }).click();
  await page
    .getByPlaceholder("Describe the app or the change…")
    .fill("create a shop");
  await page.getByRole("button", { name: "Send" }).click();

  await expect(page.getByRole("button", { name: "Allow" })).toBeVisible();
  await page.getByRole("button", { name: "Allow" }).click();
  await expect.poll(() => approved).toBe(true);
  await expect(page.getByText("boom")).toBeVisible();
  await expect(page.getByText("done")).toBeVisible();
  await expect(page.getByRole("button", { name: "Allow" })).toHaveCount(0);
});

test("restores a pending approval after a reload and denies it", async ({
  page,
}) => {
  const thread = {
    id: "thread-1",
    title: "Pending",
    project_id: null,
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
  };
  const messages = [
    {
      id: "m1",
      thread_id: "thread-1",
      role: "user",
      content: [{ type: "text", text: "create a shop" }],
      status: "complete",
      created_at: "2026-01-01T00:00:00Z",
    },
    {
      id: "m2",
      thread_id: "thread-1",
      role: "assistant",
      content: [
        {
          type: "tool-call",
          toolCallId: "call-1",
          toolName: "create_project",
          args: { name: "Shop" },
          approval: { id: "appr-1" },
        },
      ],
      status: "incomplete",
      created_at: "2026-01-01T00:00:01Z",
    },
  ];
  let resumed: { role: string; content: { approval?: unknown }[] }[] = [];

  await page.route("**/auth/me", (route) =>
    route.fulfill({ json: { authenticated: false, mode: "disabled" } }),
  );
  await stubOrganizations(page, []);
  await page.route(/\/api\/events/, (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: ": connected\n\n",
    }),
  );
  await page.route(/\/api\/threads/, (route) => {
    const url = new URL(route.request().url());
    return route.fulfill({
      json: url.pathname.endsWith("/threads")
        ? [thread]
        : { ...thread, messages },
    });
  });
  await page.route("**/api/chat", (route) => {
    resumed = (
      route.request().postDataJSON() as { messages: typeof resumed }
    ).messages;
    return route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: 'data: {"content":[{"type":"tool-call","toolCallId":"call-1","toolName":"create_project","args":{"name":"Shop"},"result":{"error":"the action was denied"},"isError":true},{"type":"text","text":"Okay, I left it."}],"status":"complete"}\n\ndata: [DONE]\n\n',
    });
  });

  await page.goto("/");
  await page.getByRole("button", { name: "Chat" }).click();
  await page.getByRole("button", { name: "Pending" }).click();

  await expect(page.getByRole("button", { name: "Deny" })).toBeVisible();
  await page.getByRole("button", { name: "Deny" }).click();

  await expect(page.getByText("Okay, I left it.")).toBeVisible();
  await expect(page.getByText("the action was denied")).toBeVisible();
  expect(resumed.map((message) => message.role)).toEqual([
    "user",
    "assistant",
  ]);
  expect(resumed[1].content[0].approval).toEqual({
    id: "appr-1",
    approved: false,
  });
});

test("switching projects swaps the thread list without moving threads", async ({
  page,
}) => {
  const project = (id: string, name: string) => ({
    id,
    org_id: org.id,
    slug: name.toLowerCase(),
    name,
    url: `/apps/${org.slug}/${name.toLowerCase()}/`,
    repository_url: `file:///data/repos/${name.toLowerCase()}.git`,
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
    deleted_at: null,
  });
  const thread = (id: string, title: string, projectId: string) => ({
    id,
    title,
    project_id: projectId,
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
  });
  const threads = [
    thread("thread-a", "Alpha talk", "project-a"),
    thread("thread-b", "Beta talk", "project-b"),
  ];
  const writes: string[] = [];

  await page.route("**/auth/me", (route) =>
    route.fulfill({ json: { authenticated: false, mode: "disabled" } }),
  );
  await stubOrganizations(page, [
    project("project-a", "Alpha"),
    project("project-b", "Beta"),
  ]);
  await page.route(/\/api\/events/, (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: ": connected\n\n",
    }),
  );
  await page.route(/\/api\/threads/, (route) => {
    const request = route.request();
    if (request.method() !== "GET") writes.push(request.method());
    const url = new URL(request.url());
    const scope = url.searchParams.get("project_id");
    const id = url.pathname.split("/").filter(Boolean)[2];
    if (id) {
      const match = threads.find((item) => item.id === id);
      return route.fulfill({ json: { ...match, messages: [] } });
    }
    return route.fulfill({
      json: scope ? threads.filter((item) => item.project_id === scope) : [],
    });
  });

  await page.goto("/");
  await page.getByRole("button", { name: "Chat" }).click();
  await page.getByRole("button", { name: /Alpha/ }).first().click();
  await expect(page.getByRole("button", { name: "Alpha talk" })).toBeVisible();
  await page.getByRole("button", { name: "Alpha talk" }).click();
  await expect(page.getByRole("button", { name: "Beta talk" })).toHaveCount(0);

  await page.getByRole("button", { name: /Beta/ }).first().click();
  await expect(page.getByRole("button", { name: "Beta talk" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Alpha talk" })).toHaveCount(0);
  expect(writes).toEqual([]);
});

test("browses a project's attempts and reads an attempt's log", async ({
  page,
}) => {
  const failed = {
    ...attempt,
    stage: "failed",
    prompt: "add a menu page",
    logs: [
      { at: "2026-01-01T10:00:00Z", message: "attempt queued" },
      { at: "2026-01-01T10:00:30Z", message: "build exploded in step two" },
    ],
    error: "build exploded in step two",
    deployment: null,
    created_at: "2026-01-01T10:00:00Z",
    updated_at: "2026-01-01T10:02:05Z",
  };

  await page.route("**/auth/me", (route) =>
    route.fulfill({ json: { authenticated: false, mode: "disabled" } }),
  );
  await stubOrganizations(page, [project]);
  await page.route(`**/api/projects/${project.id}/attempts`, (route) =>
    route.fulfill({ json: [failed] }),
  );
  await page.route(`**/api/attempts/${failed.id}`, (route) =>
    route.fulfill({ json: failed }),
  );
  await page.route("**/api/events", (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: ": connected\n\n",
    }),
  );
  await page.route(`**/apps/${org.slug}/coffee-shop/`, (route) =>
    route.fulfill({ status: 404, body: "" }),
  );

  await page.goto("/projects/coffee-shop/attempts");

  const row = page.getByRole("listitem").filter({ hasText: "failed" });
  await expect(row).toContainText("add a menu page");
  await expect(page.getByText("not deployed yet").first()).toBeVisible();

  await row.getByRole("link").click();

  await expect(page).toHaveURL(/\/projects\/coffee-shop\/attempts\/attempt-1$/);
  await expect(page.getByText("add a menu page")).toBeVisible();
  await expect(page.locator("pre.log")).toContainText(
    "build exploded in step two",
  );

  await page.getByRole("link", { name: "← all attempts" }).click();
  await expect(page).toHaveURL(/\/projects\/coffee-shop\/attempts$/);
});

test("keeps the attempts screen readable at 375px", async ({ page }) => {
  const prompt = "add a menu page with seasonal drinks and opening hours";
  const failed = {
    ...attempt,
    stage: "failed",
    prompt,
    error: "build exploded in step two",
    deployment: null,
    created_at: "2026-01-01T10:00:00Z",
    updated_at: "2026-01-01T10:02:05Z",
  };

  await page.setViewportSize({ width: 375, height: 800 });
  await page.route("**/auth/me", (route) =>
    route.fulfill({ json: { authenticated: false, mode: "disabled" } }),
  );
  await stubOrganizations(page, [project]);
  await page.route(`**/api/projects/${project.id}/attempts`, (route) =>
    route.fulfill({ json: [failed] }),
  );
  await page.route("**/api/events", (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: ": connected\n\n",
    }),
  );
  await page.route(`**/apps/${org.slug}/coffee-shop/`, (route) =>
    route.fulfill({ status: 404, body: "" }),
  );

  await page.goto("/projects/coffee-shop/attempts");

  const rail = page.getByRole("navigation", { name: "Destinations" });
  for (const label of ["Overview", "Board", "Chat", "Attempts"]) {
    await expect(rail.getByRole("button", { name: label })).toBeVisible();
  }

  const row = page.getByRole("listitem").filter({ hasText: "failed" });
  await expect(row).toContainText(prompt);

  const promptLine = row.locator(".p");
  const clipped = await promptLine.evaluate(
    (element) => element.scrollWidth > element.clientWidth,
  );
  expect(clipped).toBe(false);

  const overflow = await page.locator("main").evaluate((main) => {
    const box = main.getBoundingClientRect();
    return [main, ...main.querySelectorAll("*")].filter(
      (element) => element.getBoundingClientRect().right > box.right + 1,
    ).length;
  });
  expect(overflow).toBe(0);
});
