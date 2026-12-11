import { request } from "./api";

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

export function gateForAttemptStage(stage: string): WorkflowGate | null {
  switch (stage) {
    case "awaiting_spec": return "spec";
    case "awaiting_preview": return "preview";
    case "awaiting_operator_review": return "operator-review";
    case "awaiting_promote": return "promote";
    default: return null;
  }
}
