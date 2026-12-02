import { expect, test } from "@playwright/test";

const project = {
  id: "project-1",
  slug: "coffee-shop",
  name: "Coffee Shop",
  url: "/apps/projects/coffee-shop/",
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
    url: "/apps/projects/coffee-shop/",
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
  await page.route("**/api/projects", (route) =>
    route.fulfill({ json: [project] }),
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
  await expect(page.getByRole("alert")).toContainText("attempt not found");
});
