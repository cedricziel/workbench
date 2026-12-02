import { isAttempt, type Attempt } from "./attempts";
import { isProject, type Project } from "./projects";

export type LiveState = {
  projects: Project[];
  attempts: Record<string, Attempt>;
  deleted: ReadonlySet<string>;
};

export const initialLiveState: LiveState = {
  projects: [],
  attempts: {},
  deleted: new Set(),
};

export type LiveEvent =
  | { type: "project.created"; project: Project }
  | { type: "project.updated"; project: Project }
  | { type: "project.deleted"; project: Project }
  | { type: "attempt.queued"; attempt: Attempt }
  | { type: "attempt.updated"; attempt: Attempt }
  | { type: "board.updated"; project_id: string }
  | {
      type: "deployment.activated";
      project_id: string;
      attempt_id: string;
      url: string;
    }
  | { type: "resync"; seq: number };

export type LiveAction =
  | LiveEvent
  | { type: "snapshot"; projects: Project[] }
  | { type: "attemptSnapshot"; attempt: Attempt }
  | { type: "rememberProject"; project: Project };

export const LIVE_EVENT_NAMES = [
  "project.created",
  "project.updated",
  "project.deleted",
  "attempt.queued",
  "attempt.updated",
  "board.updated",
  "deployment.activated",
  "resync",
] as const;

export function applyLiveEvent(
  state: LiveState,
  action: LiveAction,
): LiveState {
  switch (action.type) {
    case "resync":
    case "board.updated":
      return state;
    case "snapshot": {
      const present = new Set(action.projects.map((project) => project.id));
      const deleted = new Set(state.deleted);
      for (const project of state.projects) {
        if (!present.has(project.id)) deleted.add(project.id);
      }
      for (const project of action.projects) deleted.delete(project.id);
      return { ...state, projects: action.projects, deleted };
    }
    case "rememberProject":
      return {
        ...state,
        projects: upsertProject(state.projects, action.project),
        deleted: without(state.deleted, action.project.id),
      };
    case "project.created":
      return {
        ...state,
        projects: upsertProject(state.projects, action.project, true),
        deleted: without(state.deleted, action.project.id),
      };
    case "project.updated":
      return {
        ...state,
        projects: upsertProject(state.projects, action.project),
        deleted: without(state.deleted, action.project.id),
      };
    case "project.deleted": {
      const deleted = new Set(state.deleted);
      deleted.add(action.project.id);
      return {
        ...state,
        projects: state.projects.filter(
          (project) => project.id !== action.project.id,
        ),
        deleted,
      };
    }
    case "attempt.queued":
    case "attempt.updated":
    case "attemptSnapshot":
      return {
        ...state,
        attempts: { ...state.attempts, [action.attempt.id]: action.attempt },
      };
    case "deployment.activated": {
      const attempt = state.attempts[action.attempt_id];
      if (!attempt) return state;
      return {
        ...state,
        attempts: {
          ...state.attempts,
          [attempt.id]: {
            ...attempt,
            deployment: {
              url: action.url,
              adapter: attempt.deployment?.adapter ?? "local",
              target: attempt.deployment?.target ?? "",
            },
          },
        },
      };
    }
    default:
      return state;
  }
}

function upsertProject(
  projects: Project[],
  project: Project,
  front = false,
): Project[] {
  const index = projects.findIndex((item) => item.id === project.id);
  if (index >= 0) {
    const next = projects.slice();
    next[index] = project;
    return next;
  }
  return front ? [project, ...projects] : [...projects, project];
}

function without(
  deleted: ReadonlySet<string>,
  id: string,
): ReadonlySet<string> {
  if (!deleted.has(id)) return deleted;
  const next = new Set(deleted);
  next.delete(id);
  return next;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

/** Parses one SSE frame; unknown names and malformed payloads return null. */
export function parseLiveEvent(name: string, raw: string): LiveEvent | null {
  let payload: unknown;
  try {
    payload = JSON.parse(raw);
  } catch {
    return null;
  }

  switch (name) {
    case "resync":
      return {
        type: "resync",
        seq:
          isRecord(payload) && typeof payload.seq === "number"
            ? payload.seq
            : 0,
      };
    case "project.created":
    case "project.updated":
    case "project.deleted":
      return isProject(payload) ? { type: name, project: payload } : null;
    case "attempt.queued":
    case "attempt.updated":
      return isAttempt(payload) ? { type: name, attempt: payload } : null;
    case "board.updated":
      return isRecord(payload) && typeof payload.project_id === "string"
        ? { type: "board.updated", project_id: payload.project_id }
        : null;
    case "deployment.activated":
      return isRecord(payload) &&
        typeof payload.project_id === "string" &&
        typeof payload.attempt_id === "string" &&
        typeof payload.url === "string"
        ? {
            type: "deployment.activated",
            project_id: payload.project_id,
            attempt_id: payload.attempt_id,
            url: payload.url,
          }
        : null;
    default:
      return null;
  }
}
