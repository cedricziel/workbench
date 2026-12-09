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
