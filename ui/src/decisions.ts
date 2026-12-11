import { request, type RequestFailure } from "./api";
import type { Attempt } from "./attempts";

export type DecisionOption = { value: string; label: string };
export type DecisionEvidence = {
  attempt_id: string | null;
  evidence: unknown;
  created_at: string;
};
export type DecisionGate = {
  name: "spec" | "preview" | "operator-review" | "promote";
  attempt_id: string;
  attempt_stage: string | null;
};
export type DecisionInboxItem = {
  id: string;
  project_id: string;
  project_slug: string;
  project_name: string;
  question: string;
  kind: string;
  blocking: string;
  audience: string;
  gate: DecisionGate | null;
  options: DecisionOption[];
  default_applied: string | null;
  answer_state: "open" | "answered";
  evidence: unknown[];
  source_attempt_ids: string[];
  affected_work_item_ids: string[];
  created_at: string;
  updated_at: string;
  changed: boolean;
};
export type DecisionHistory = {
  decision: Omit<DecisionInboxItem, "evidence" | "changed" | "source_attempt_ids"> & {
    title: string;
    evidence: DecisionEvidence[];
    answer: string | null;
    answered_by: string | null;
    answered_at: string | null;
    previous_decision_id: string | null;
    affected_work_items: { id: string; title: string }[];
  };
  events: {
    id: string;
    subject: string;
    actor_context?: { contact_id: string; sheet_id: string } | null;
    answer: string;
    resulting_work_item_ids: string[];
    created_at: string;
  }[];
};
export type AnswerEvent = {
  id: string;
  decision_id: string;
  answer: string;
  subject: string;
  actor_context?: { contact_id: string; sheet_id: string } | null;
  created_at: string;
  attempt: Attempt | null;
};
export type BulkFailure = RequestFailure;

const json = (body: unknown): RequestInit => ({
  method: "POST",
  headers: { "content-type": "application/json" },
  body: JSON.stringify(body),
});

export function getDecisionInbox(
  orgId: string,
): Promise<{
  groups: { blocking: string; kind: string; decisions: DecisionInboxItem[] }[];
  answered_since_last_look: {
    id: string;
    project_id: string;
    project_slug: string;
    project_name: string;
    question: string;
    kind: string;
    answered_by: string;
    answered_at: string;
  }[];
}> {
  return request(`/api/orgs/${encodeURIComponent(orgId)}/decision-inbox`);
}

export function getDecisionHistory(
  orgId: string,
  decisionId: string,
): Promise<DecisionHistory> {
  return request(
    `/api/orgs/${encodeURIComponent(orgId)}/decisions/${encodeURIComponent(decisionId)}/history`,
  );
}

export function answerDecision(
  orgId: string,
  decisionId: string,
  answer: string,
): Promise<AnswerEvent> {
  return request(
    `/api/orgs/${encodeURIComponent(orgId)}/decisions/${encodeURIComponent(decisionId)}/answer`,
    json({ answer }),
  );
}

export function answerDecisions(
  orgId: string,
  decisionIds: string[],
  kind: "wording-drift" | "default-applied",
): Promise<AnswerEvent[]> {
  return request(
    `/api/orgs/${encodeURIComponent(orgId)}/decision-answers`,
    json({ decision_ids: decisionIds, kind }),
  );
}
