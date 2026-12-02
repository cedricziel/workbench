import { requireOk } from "./auth";

export type Project = {
  id: string;
  slug: string;
  name: string;
  url: string;
  repository_url: string;
  created_at: string;
  updated_at: string;
  deleted_at: string | null;
};

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = requireOk(await fetch(path, init));
  const body = (await response.json().catch(() => null)) as
    (T & { error?: string }) | null;
  if (!response.ok) {
    const message =
      body && typeof body === "object" && typeof body.error === "string"
        ? body.error
        : `request failed (${response.status})`;
    throw new Error(message);
  }
  return body as T;
}

function jsonInit(method: string, body: unknown): RequestInit {
  return {
    method,
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  };
}

export function listProjects(): Promise<Project[]> {
  return request<Project[]>("/api/projects");
}

export function createProject(name: string): Promise<Project> {
  const trimmed = name.trim();
  return request<Project>(
    "/api/projects",
    jsonInit("POST", trimmed ? { name: trimmed } : {}),
  );
}

export function renameProject(id: string, name: string): Promise<Project> {
  return request<Project>(
    `/api/projects/${id}`,
    jsonInit("PATCH", { name: name.trim() }),
  );
}

export function deleteProject(id: string): Promise<Project> {
  return request<Project>(`/api/projects/${id}`, { method: "DELETE" });
}
