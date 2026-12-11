import { expect, test } from "@playwright/test";
import { org, stubOrganizations } from "./api";

const project = {
  id: "project-customer",
  org_id: org.id,
  slug: "customer-project",
  name: "Customer Project",
  url: `/apps/${org.slug}/customer-project/`,
  repository_url: "file:///data/repos/customer-project.git",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  deleted_at: null,
};

test("manages customer sheets without reopening their one-time link", async ({ page }) => {
  let contacts: Array<Record<string, unknown>> = [];
  let sheets: Array<Record<string, unknown>> = [];
  let profile: Record<string, unknown> | null = null;

  await page.route("**/auth/me", (route) =>
    route.fulfill({ json: { authenticated: false, mode: "disabled" } }),
  );
  await stubOrganizations(page, [project]);
  await page.route("**/api/events", (route) =>
    route.fulfill({ status: 200, contentType: "text/event-stream", body: ": connected\n\n" }),
  );
  await page.route(`**/api/projects/${project.id}/board`, (route) =>
    route.fulfill({ json: { stages: [{
      id: "stage-1", name: "Backlog", position: 0, auto_start: false,
      on_success_stage_id: null, retry_budget: 0, items: [{
        id: "decision-1", title: "Customer decision", description: "",
        priority: 0, labels: [], assignee: null, board_stage_id: "stage-1",
        position: 0, retry_count: 0, decision: {
          kind: "customer-question", question: "Which option?", audience: "customer",
          answer_state: "open", options: [{ value: "yes", label: "Yes" }],
        }, attempt: null,
      }],
    }] } }),
  );
  await page.route(`**/api/projects/${project.id}/customer-contacts`, async (route) => {
    if (route.request().method() === "POST") {
      const body = route.request().postDataJSON() as { label: string; language_tag: string };
      contacts.push({ id: "contact-1", project_id: project.id, ...body });
      return route.fulfill({ status: 201, json: contacts.at(-1) });
    }
    return route.fulfill({ json: contacts });
  });
  await page.route(`**/api/projects/${project.id}/customer-intake/profile`, async (route) => {
    if (route.request().method() === "PUT") {
      const body = route.request().postDataJSON() as { required_fields: string[] };
      profile = { id: "profile-1", project_id: project.id, ...body };
      return route.fulfill({ json: profile });
    }
    return profile
      ? route.fulfill({ json: profile })
      : route.fulfill({ status: 404, json: { error: "profile not found" } });
  });
  await page.route(`**/api/projects/${project.id}/customer-intakes`, (route) =>
    route.fulfill({ json: [] }),
  );
  await page.route(`**/api/projects/${project.id}/customer-sheets`, async (route) => {
    if (route.request().method() === "POST") {
      const body = route.request().postDataJSON() as { contact_id: string; decision_ids: string[] };
      const sheet = {
        id: "sheet-1", project_id: project.id, contact_id: body.contact_id,
        language_tag: "de", decisions: [{ decision_id: "decision-1", question: "Which option?", options: [], answer_state: "open" }],
        intake_profile_id: "profile-1", created_at: "2026-01-01T00:00:00Z",
        expires_at: "2099-01-08T00:00:00Z", link_status: "active",
      };
      sheets = [sheet];
      return route.fulfill({ status: 201, json: { sheet, token: "one-time-secret" } });
    }
    return route.fulfill({ json: sheets });
  });
  await page.route(`**/api/projects/${project.id}/customer-sheets/sheet-1/revoke`, async (route) => {
    sheets = sheets.map((sheet) => ({ ...sheet, link_status: "revoked" }));
    return route.fulfill({ json: { revoked: true } });
  });

  await page.goto(`/projects/${project.slug}/customers`);
  await expect(page.getByRole("heading", { name: "Customers" })).toBeVisible();
  await expect(page.getByText("No customer contacts yet.")).toBeVisible();

  await page.getByLabel("Contact label").fill("<img src=x onerror=alert(1)>");
  await page.getByLabel("Preferred language").fill("de");
  await page.getByRole("button", { name: "Add contact" }).click();
  await expect(page.getByRole("listitem").first()).toContainText("<img src=x onerror=alert(1)>");
  await expect(page.locator("img")).toHaveCount(0);

  await page.getByLabel("Required fields").fill("name, email");
  await page.getByRole("button", { name: "Save intake profile" }).click();
  await expect(page.getByText("name, email")).toBeVisible();

  await page.getByLabel("Which option?").check();
  await page.getByRole("button", { name: "Create customer sheet" }).click();
  await expect(page.getByLabel("Customer link")).toHaveValue(/one-time-secret/);
  await expect(page.getByText("Expires", { exact: true })).toBeVisible();

  await page.reload();
  await expect(page.getByText("Customer sheet", { exact: true })).toBeVisible();
  await expect(page.getByText("one-time-secret")).toHaveCount(0);
  await expect(page.getByText("active", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Revoke link" }).click();
  await expect(page.getByText("revoked", { exact: true })).toBeVisible();
});

test("shows public sheet error and answered states as text", async ({ page }) => {
  await page.route("**/customer/sheets/**", (route) => {
    const url = new URL(route.request().url());
    const body = url.pathname.includes("expired") || url.pathname.includes("revoked")
      ? "<!doctype html><title>Link unavailable</title><p>not found</p>"
      : url.pathname.includes("limited")
        ? "<!doctype html><title>Rate limited</title><p>rate limited</p>"
      : url.pathname.endsWith("/empty")
        ? "<!doctype html><title>Questions</title><main><h1>Questions</h1><p>No questions on this sheet.</p></main>"
        : "<!doctype html><title>Questions</title><main><h1>&lt;script&gt;customer&lt;/script&gt;</h1><p>Answer state: answered</p><p>&lt;img src=x onerror=alert(1)&gt;</p></main>";
    return route.fulfill({
      status: url.pathname.includes("limited") ? 429 : url.pathname.includes("expired") || url.pathname.includes("revoked") ? 404 : 200,
      contentType: "text/html; charset=utf-8",
      headers: { "referrer-policy": "no-referrer" },
      body,
    });
  });

  await page.goto("/customer/sheets/empty");
  await expect(page.getByText("No questions on this sheet.")).toBeVisible();
  await page.goto("/customer/sheets/valid");
  await expect(page.getByText("Answer state: answered")).toBeVisible();
  await expect(page.locator("script")).toHaveCount(0);
  await expect(page.getByText("<img src=x onerror=alert(1)>")).toBeVisible();

  for (const token of ["expired", "revoked"]) {
    await page.goto(`/customer/sheets/${token}`);
    await expect(page.getByText("not found")).toBeVisible();
  }
  await page.goto("/customer/sheets/limited");
  await expect(page.getByText("rate limited")).toBeVisible();
});
