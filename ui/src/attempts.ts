export type LogLine = { at: string; message: string };

export type Deployment = {
  url: string;
  adapter: string;
  target: string;
};

export type Attempt = {
  id: string;
  project_id: string;
  prompt: string;
  stage: string;
  logs: LogLine[];
  error?: string | null;
  deployment?: Deployment | null;
  work_item_id?: string | null;
  gate_decision_id?: string | null;
  origin_stage_id?: string | null;
  discovery_revision: number;
  created_at?: string;
  updated_at?: string;
};

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

export function isAttempt(value: unknown): value is Attempt {
  return (
    isRecord(value) &&
    typeof value.id === "string" &&
    typeof value.project_id === "string" &&
    typeof value.prompt === "string" &&
    typeof value.stage === "string" &&
    Array.isArray(value.logs)
  );
}
