import { expect, type Page, test } from "@playwright/test";
import { stubOrganizations } from "./api";

const settings = {
  serviceName: "workbench-ui",
  serviceVersion: "0.1.0",
  resourceAttributes: {},
  traces: true,
  logs: true,
};

async function stubApi(page: Page) {
  await page.route("**/auth/me", (route) =>
    route.fulfill({ json: { authenticated: false, mode: "disabled" } }),
  );
  await stubOrganizations(page, []);
  await page.route(/\/api\/threads/, (route) => route.fulfill({ json: [] }));
  await page.route(/\/api\/events/, (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: ": connected\n\n",
    }),
  );
}

test("loads no telemetry code when the page carries no settings", async ({
  page,
}) => {
  const telemetryRequests: string[] = [];
  page.on("request", (request) => {
    const url = request.url();
    if (url.includes("/otlp/") || url.includes("telemetry-sdk")) {
      telemetryRequests.push(url);
    }
  });
  await stubApi(page);

  await page.goto("/");
  await expect(page.getByRole("heading", { name: "workbench" })).toBeVisible();
  await page.waitForLoadState("networkidle");

  expect(telemetryRequests).toEqual([]);
});

test("exports browser spans through the relay and propagates trace context", async ({
  page,
}) => {
  await page.route("/", async (route) => {
    const response = await route.fetch();
    const script = `<script type="application/json" id="workbench-telemetry">${JSON.stringify(settings)}</script>`;
    const body = (await response.text()).replace("</head>", `${script}</head>`);
    await route.fulfill({ response, body });
  });
  await stubApi(page);
  const exports: { url: string; contentType: string | null; body: string }[] =
    [];
  await page.route("**/otlp/v1/**", async (route) => {
    const request = route.request();
    exports.push({
      url: new URL(request.url()).pathname,
      contentType: await request.headerValue("content-type"),
      body: request.postData() ?? "",
    });
    await route.fulfill({ status: 200, json: {} });
  });
  const traceparents: (string | null)[] = [];
  page.on("request", (request) => {
    if (new URL(request.url()).pathname === "/auth/me") {
      void request
        .headerValue("traceparent")
        .then((value) => traceparents.push(value));
    }
  });

  await page.goto("/");
  await expect(page.getByRole("heading", { name: "workbench" })).toBeVisible();
  await page.getByRole("button", { name: "Chat" }).click();

  await expect
    .poll(() => exports.some((entry) => entry.url === "/otlp/v1/traces"), {
      timeout: 20_000,
    })
    .toBe(true);
  const traces = exports.find((entry) => entry.url === "/otlp/v1/traces");
  expect(traces?.contentType).toContain("application/json");
  expect(traces?.body).toContain("workbench-ui");
  expect(traceparents.some((value) => value?.startsWith("00-"))).toBe(true);
});
