import type { Page } from "@playwright/test";

export const org = { id: "org-1", slug: "one", name: "One" };

export async function stubOrganizations(
  page: Page,
  projects: unknown[],
): Promise<void> {
  await page.route(/\/api\/orgs(?:\/[^/]+\/projects)?$/, (route) => {
    const { pathname } = new URL(route.request().url());
    return route.fulfill({
      json: pathname === "/api/orgs" ? [org] : projects,
    });
  });
}

export async function stubDiscoveryRoutes(
  page: Page,
  projectId: string,
  orgId: string,
  view: unknown,
  personas: unknown[],
  approval: { revision: unknown; status: 200 | 201 },
): Promise<void> {
  let currentView = view;
  await page.route(`**/api/projects/${projectId}/discovery`, (route) =>
    route.fulfill({ json: currentView }),
  );
  await page.route(`**/api/orgs/${orgId}/personas`, (route) =>
    route.fulfill({ json: personas }),
  );
  await page.route(`**/api/projects/${projectId}/discovery/revisions`, (route) => {
    if (route.request().method() === "POST") {
      currentView = {
        ...(view as Record<string, unknown>),
        newest_revision: approval.revision,
        newest_approved_revision: approval.revision,
      };
      return route.fulfill({ json: approval.revision, status: approval.status });
    }
    return route.fulfill({ json: [] });
  });
}
