import { afterEach, describe, expect, it, vi } from "vitest";
import {
  createProject,
  deleteProject,
  listProjects,
  renameProject,
  type Project,
} from "./projects";

const project: Project = {
  id: "p1",
  slug: "coffee-shop",
  name: "Coffee Shop",
  url: "/apps/projects/coffee-shop/",
  repository_url: "file:///repos/coffee-shop.git",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  deleted_at: null,
};

function stubFetch(response: Response) {
  const fetchMock = vi.fn().mockResolvedValue(response);
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("project API", () => {
  it("lists projects", async () => {
    const fetchMock = stubFetch(
      new Response(JSON.stringify([project]), { status: 200 }),
    );
    await expect(listProjects()).resolves.toEqual([project]);
    expect(fetchMock).toHaveBeenCalledWith("/api/projects", undefined);
  });

  it("posts a trimmed name, or an empty object for the default", async () => {
    let fetchMock = stubFetch(
      new Response(JSON.stringify(project), { status: 201 }),
    );
    await createProject("  Coffee Shop  ");
    expect(fetchMock).toHaveBeenCalledWith("/api/projects", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ name: "Coffee Shop" }),
    });

    fetchMock = stubFetch(
      new Response(JSON.stringify(project), { status: 201 }),
    );
    await createProject("   ");
    expect(JSON.parse(fetchMock.mock.calls[0][1].body as string)).toEqual({});
  });

  it("patches a rename and deletes a project", async () => {
    let fetchMock = stubFetch(
      new Response(JSON.stringify(project), { status: 200 }),
    );
    await renameProject("p1", " Roastery ");
    expect(fetchMock).toHaveBeenCalledWith("/api/projects/p1", {
      method: "PATCH",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ name: "Roastery" }),
    });

    fetchMock = stubFetch(
      new Response(JSON.stringify({ ...project, deleted_at: "now" }), {
        status: 200,
      }),
    );
    await deleteProject("p1");
    expect(fetchMock).toHaveBeenCalledWith("/api/projects/p1", {
      method: "DELETE",
    });
  });

  it("surfaces server error messages", async () => {
    stubFetch(
      new Response(JSON.stringify({ error: "project not found: p1" }), {
        status: 404,
      }),
    );
    await expect(deleteProject("p1")).rejects.toThrow("project not found: p1");
  });

  it("falls back to the status when the body is not JSON", async () => {
    stubFetch(new Response("boom", { status: 502 }));
    await expect(listProjects()).rejects.toThrow("request failed (502)");
  });
});
