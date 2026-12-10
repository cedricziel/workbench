import type { Attempt } from "./attempts";
import { requireOk } from "./auth";

export type Priority = "low" | "normal" | "high" | "urgent";

export type BoardStage = {
  id: string;
  project_id: string;
  name: string;
  position: number;
  auto_start: boolean;
  on_success_stage_id: string | null;
  max_retries: number;
  created_at: string;
  updated_at: string;
};

export type WorkItem = {
  id: string;
  project_id: string;
  board_stage_id: string;
  title: string;
  description: string;
  priority: Priority;
  labels: string[];
  assignee: string | null;
  position: number;
  retry_count: number;
  decision?: {
    kind: string;
    question: string;
    options: { value: string; label: string }[];
    default_applied: string | null;
    blocking: string;
    audience: string;
    answer_state: "open" | "answered";
    answer: string | null;
    answered_by: string | null;
    answered_at: string | null;
    dedupe_key: string;
    previous_decision_id: string | null;
  } | null;
  created_at: string;
  updated_at: string;
};

export type BoardItem = WorkItem & {
  latest_attempt: Attempt | null;
};

export type BoardStageColumn = BoardStage & {
  items: BoardItem[];
};

export type Board = {
  project_id: string;
  stages: BoardStageColumn[];
};

export type WorkItemDetail = WorkItem & {
  attempts: Attempt[];
};

export type StageCount = {
  stage_id: string;
  name: string;
  count: number;
};

export type ProjectOverview = {
  id: string;
  slug: string;
  name: string;
  url: string;
  stages: StageCount[];
  running: number;
  needs_attention: number;
};

export type Overview = {
  projects: ProjectOverview[];
};

export type StageInput = {
  name?: string;
  position?: number;
  auto_start?: boolean;
  on_success_stage_id?: string | null;
  max_retries?: number;
};

export type WorkItemInput = {
  board_stage_id?: string;
  title?: string;
  description?: string;
  priority?: Priority;
  labels?: string[];
  assignee?: string | null;
  position?: number;
};

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = requireOk(await fetch(path, init));
  const body = (await response.json().catch(() => null)) as
    | (T & { error?: string })
    | null;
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

export function getOverview(): Promise<Overview> {
  return request<Overview>("/api/overview");
}

export function getBoard(projectId: string): Promise<Board> {
  return request<Board>(`/api/projects/${projectId}/board`);
}

export function createStage(
  projectId: string,
  input: StageInput & { name: string },
): Promise<BoardStage> {
  return request<BoardStage>(
    `/api/projects/${projectId}/stages`,
    jsonInit("POST", input),
  );
}

export function updateStage(
  projectId: string,
  stageId: string,
  input: StageInput,
): Promise<BoardStage> {
  return request<BoardStage>(
    `/api/projects/${projectId}/stages/${stageId}`,
    jsonInit("PATCH", input),
  );
}

export function deleteStage(
  projectId: string,
  stageId: string,
): Promise<{ deleted: boolean }> {
  return request(`/api/projects/${projectId}/stages/${stageId}`, {
    method: "DELETE",
  });
}

export function createWorkItem(
  projectId: string,
  input: WorkItemInput & { board_stage_id: string; title: string },
): Promise<WorkItem> {
  return request<WorkItem>(
    `/api/projects/${projectId}/work-items`,
    jsonInit("POST", input),
  );
}

export function getWorkItem(
  projectId: string,
  itemId: string,
): Promise<WorkItemDetail> {
  return request<WorkItemDetail>(
    `/api/projects/${projectId}/work-items/${itemId}`,
  );
}

export function updateWorkItem(
  projectId: string,
  itemId: string,
  input: WorkItemInput,
): Promise<WorkItem> {
  return request<WorkItem>(
    `/api/projects/${projectId}/work-items/${itemId}`,
    jsonInit("PATCH", input),
  );
}

export function moveWorkItem(
  projectId: string,
  itemId: string,
  boardStageId: string,
  position?: number,
): Promise<WorkItem> {
  return request<WorkItem>(
    `/api/projects/${projectId}/work-items/${itemId}/move`,
    jsonInit("POST", { board_stage_id: boardStageId, position }),
  );
}

export function deleteWorkItem(
  projectId: string,
  itemId: string,
): Promise<{ deleted: boolean }> {
  return request(`/api/projects/${projectId}/work-items/${itemId}`, {
    method: "DELETE",
  });
}

export function startWorkItem(
  projectId: string,
  itemId: string,
): Promise<Attempt> {
  return request<Attempt>(
    `/api/projects/${projectId}/work-items/${itemId}/start`,
    { method: "POST" },
  );
}
