import type { Attempt } from "./attempts";
import { requireOk } from "./auth";

export type Project = {
  id: string;
  org_id?: string;
  slug: string;
  name: string;
  url: string;
  repository_url: string;
  created_at: string;
  updated_at: string;
  deleted_at: string | null;
};

export type Org = {
  id: string;
  slug: string;
  name: string;
  role: "owner" | "admin" | "member";
};

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

export function isProject(value: unknown): value is Project {
  return (
    isRecord(value) &&
    typeof value.id === "string" &&
    typeof value.slug === "string" &&
    typeof value.name === "string" &&
    typeof value.url === "string" &&
    typeof value.repository_url === "string"
  );
}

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

export function listOrgs(): Promise<Org[]> {
  return request<Org[]>("/api/orgs");
}

export function listProjects(orgId: string): Promise<Project[]> {
  return request<Project[]>(`/api/orgs/${orgId}/projects`);
}

export function getAttempt(id: string): Promise<Attempt> {
  return request<Attempt>(`/api/attempts/${id}`);
}

export function listProjectAttempts(projectId: string): Promise<Attempt[]> {
  return request<Attempt[]>(`/api/projects/${projectId}/attempts`);
}

const MAX_SLUG_LEN = 48;
const DEFAULT_SLUG = "project";

/** Mirrors `slugify` in workbench-core so the preview matches the server. */
export function slugPreview(name: string): string {
  let out = "";
  let pendingDash = false;
  for (const ch of name) {
    if (/[A-Za-z0-9]/.test(ch)) {
      if (pendingDash && out !== "") out += "-";
      pendingDash = false;
      out += ch.toLowerCase();
    } else {
      pendingDash = true;
    }
    if (out.length >= MAX_SLUG_LEN) break; // after the push, as in Rust
  }
  return out.replace(/-+$/, "");
}

function truncateSlug(base: string, maxLen: number): string {
  return base.length <= maxLen ? base : base.slice(0, maxLen).replace(/-+$/, "");
}

/** Mirrors `allocate_slug`: first free slug, then -2, -3, …, stem shrunk to fit the suffix. */
export function slugAllocationPreview(
  name: string,
  taken: Iterable<string>,
): string {
  const takenSet = new Set(taken);
  const base = slugPreview(name) || DEFAULT_SLUG;
  if (!takenSet.has(base)) return base;
  for (let n = 2; ; n++) {
    const suffix = `-${n}`;
    const candidate = `${truncateSlug(base, MAX_SLUG_LEN - suffix.length)}${suffix}`;
    if (!takenSet.has(candidate)) return candidate;
  }
}

export function submitAttempt(
  projectId: string,
  prompt: string,
): Promise<Attempt> {
  return request<Attempt>(
    `/api/projects/${projectId}/attempts`,
    jsonInit("POST", { prompt }),
  );
}

export function createProject(orgId: string, name: string): Promise<Project> {
  const trimmed = name.trim();
  if (!trimmed) {
    return Promise.reject(new Error("project name must not be empty"));
  }
  return request<Project>(`/api/orgs/${orgId}/projects`, jsonInit("POST", { name: trimmed }));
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
