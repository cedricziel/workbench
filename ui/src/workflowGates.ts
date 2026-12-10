import { requireOk } from "./auth";

export const workflowGates = [
  "spec",
  "preview",
  "operator-review",
  "promote",
] as const;

export type WorkflowGate = (typeof workflowGates)[number];
export type GatePolicy = { enabled: boolean; locked: boolean };
export type WorkflowPolicy = Record<WorkflowGate, GatePolicy> & {
  org_id: string;
};
export type EffectiveGate = {
  org_enabled: boolean;
  locked: boolean;
  project_override: boolean | null;
  enabled: boolean;
};
export type ProjectWorkflowSettings = Record<WorkflowGate, EffectiveGate> & {
  project_id: string;
};

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = requireOk(await fetch(path, init));
  const body = (await response.json().catch(() => null)) as
    | (T & { error?: string })
    | null;
  if (!response.ok) throw new Error(body?.error ?? `request failed (${response.status})`);
  return body as T;
}

const patch = (body: unknown): RequestInit => ({
  method: "PATCH",
  headers: { "content-type": "application/json" },
  body: JSON.stringify(body),
});

export const getWorkflowPolicy = (orgId: string) =>
  request<WorkflowPolicy>(`/api/orgs/${encodeURIComponent(orgId)}/workflow-policy`);

export const updateWorkflowPolicy = (orgId: string, body: Partial<WorkflowPolicy>) =>
  request<WorkflowPolicy>(
    `/api/orgs/${encodeURIComponent(orgId)}/workflow-policy`,
    patch(body),
  );

export const getProjectWorkflowSettings = (projectId: string) =>
  request<ProjectWorkflowSettings>(
    `/api/projects/${encodeURIComponent(projectId)}/workflow-gates`,
  );

export const updateProjectWorkflowSettings = (
  projectId: string,
  body: Partial<Record<WorkflowGate, boolean | null>>,
) =>
  request<ProjectWorkflowSettings>(
    `/api/projects/${encodeURIComponent(projectId)}/workflow-gates`,
    patch(body),
  );

export function gateFromQuestion(question: string): WorkflowGate | null {
  const match = question.match(/the (spec|preview|promote|operator-review) workflow gate/i);
  return (match?.[1].toLowerCase() as WorkflowGate | undefined) ?? null;
}
