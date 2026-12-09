import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import App from "./App";
import { LiveProvider } from "./live";

const orgs = [
  { id: "org-1", slug: "one", name: "One" },
  { id: "org-2", slug: "two", name: "Two" },
];
const project = {
  id: "project-1", org_id: "org-1", slug: "coffee", name: "Coffee",
  url: "/apps/one/coffee/", repository_url: "file:///coffee.git",
  created_at: "2026-01-01T00:00:00Z", updated_at: "2026-01-01T00:00:00Z", deleted_at: null,
};

function renderConsole(orgCount: number) {
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url === "/api/orgs") return new Response(JSON.stringify(orgs.slice(0, orgCount)));
    if (url === "/api/orgs/org-1/projects") return new Response(JSON.stringify([project]));
    if (url.startsWith("/api/orgs/") && url.endsWith("/projects")) return new Response("[]");
    if (url === "/api/overview") return new Response(JSON.stringify({ projects: [] }));
    if (url === "/auth/me") return new Response(JSON.stringify({ authenticated: false, mode: "disabled" }));
    return new Response("{}", { status: 200 });
  }));
  return render(<LiveProvider><App /></LiveProvider>);
}

afterEach(() => vi.unstubAllGlobals());

describe("organization switcher", () => {
  it("shows the only organization without offering another choice", async () => {
    renderConsole(1);
    const select = await screen.findByRole("combobox", { name: "Organization" });
    await waitFor(() => expect(select).toHaveValue("org-1"));
    expect(select.querySelectorAll("option")).toHaveLength(1);
    expect(await screen.findByText("Coffee")).toBeInTheDocument();
  });

  it("loads the selected organization's projects and clears the project on switch", async () => {
    localStorage.setItem("workbench.project", "project-1");
    renderConsole(2);
    const select = await screen.findByRole("combobox", { name: "Organization" });
    await screen.findByText("Coffee");
    fireEvent.change(select, { target: { value: "org-2" } });
    await waitFor(() => expect(select).toHaveValue("org-2"));
    expect(screen.queryByText("Coffee")).not.toBeInTheDocument();
    expect(localStorage.getItem("workbench.project")).toBeNull();
  });
});
