import { afterEach, describe, expect, it, vi } from "vitest";
import {
  createProject,
  deleteProject,
  listProjects,
  renameProject,
  slugPreview,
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

  it("posts a trimmed name", async () => {
    const fetchMock = stubFetch(
      new Response(JSON.stringify(project), { status: 201 }),
    );
    await createProject("  Coffee Shop  ");
    expect(fetchMock).toHaveBeenCalledWith("/api/projects", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ name: "Coffee Shop" }),
    });
  });

  it("never sends a create with an empty or whitespace-only name", async () => {
    const fetchMock = stubFetch(
      new Response(JSON.stringify(project), { status: 201 }),
    );
    await expect(createProject("")).rejects.toThrow(
      "project name must not be empty",
    );
    await expect(createProject("  \t ")).rejects.toThrow(
      "project name must not be empty",
    );
    expect(fetchMock).not.toHaveBeenCalled();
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

describe("slugPreview", () => {
  it("mirrors the server slugify", () => {
    expect(slugPreview("Coffee Shop")).toBe("coffee-shop");
    expect(slugPreview("  --Hello,   World!!  ")).toBe("hello-world");
    expect(slugPreview("Café Ünï")).toBe("caf-n");
    expect(slugPreview("!!!")).toBe("");
    expect(slugPreview("")).toBe("");
  });

  it("caps the slug at 48 characters without a trailing dash", () => {
    expect(slugPreview("a".repeat(60))).toBe("a".repeat(48));
    expect(slugPreview(`${"a".repeat(47)} b`)).toBe("a".repeat(47));
  });
});
