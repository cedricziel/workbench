import { expect, test } from "@playwright/test";
import { stubOrganizations } from "./api";

test("is installable and opens offline from the cached shell", async ({
  page,
  context,
}) => {
  await page.route("**/auth/me", (route) =>
    route.fulfill({ json: { authenticated: false, mode: "disabled" } }),
  );
  await stubOrganizations(page, []);
  await page.route("**/api/overview", (route) =>
    route.fulfill({ json: { projects: [] } }),
  );

  await page.goto("/");
  const manifest = await page.evaluate(async () => {
    const link = document.querySelector<HTMLLinkElement>('link[rel="manifest"]');
    return (await fetch(link!.href)).json();
  });
  expect(manifest).toMatchObject({ start_url: "/", display: "standalone" });

  const scope = await page.evaluate(
    async () => (await navigator.serviceWorker.ready).scope,
  );
  expect(new URL(scope).pathname).toBe("/");
  await page.waitForFunction(() => navigator.serviceWorker.controller !== null);

  await context.setOffline(true);
  await page.reload();
  await expect(page.getByRole("heading", { name: "workbench" })).toBeVisible();
  await expect(page.getByRole("status")).toHaveText(/offline/i);
});
