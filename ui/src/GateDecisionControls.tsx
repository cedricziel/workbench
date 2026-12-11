import { useState } from "react";
import { answerDecision, type AnswerEvent } from "./decisions";
import type { WorkflowGate } from "./workflowGates";

export function GateDecisionControls({
  orgId,
  decisionId,
  gate,
  attemptId,
  attemptStage,
  audience,
  role,
  disabled = false,
  onAnswered,
}: {
  orgId: string;
  decisionId: string;
  gate: WorkflowGate;
  attemptId: string;
  attemptStage: string;
  audience: string;
  role?: string;
  disabled?: boolean;
  onAnswered?: (result: AnswerEvent) => void;
}) {
  const [stage, setStage] = useState(attemptStage);
  const [busy, setBusy] = useState(false);
  const [savingVerdict, setSavingVerdict] = useState<"proceed" | "stop" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const canAnswer = audience === "member" || role === "owner" || role === "admin";

  const answer = async (verdict: "proceed" | "stop") => {
    if (verdict === "stop" && !window.confirm("Stop this attempt? It will be marked failed.")) return;
    setBusy(true);
    setSavingVerdict(verdict);
    setError(null);
    try {
      const result = await answerDecision(orgId, decisionId, verdict);
      if (result.attempt) setStage(result.attempt.stage);
      onAnswered?.(result);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Could not answer the gate.");
    } finally {
      setBusy(false);
      setSavingVerdict(null);
    }
  };

  return (
    <fieldset className="gate-decision">
      <legend>{gate} gate decision</legend>
      <p><strong>{gate}</strong> · Attempt {attemptId}</p>
      <p>Attempt {stage}</p>
      <p>Audience: {audience}</p>
      {canAnswer && !disabled ? (
        <div className="settings-actions">
          <button type="button" disabled={busy} onClick={() => void answer("proceed")}>
            {savingVerdict === "proceed" ? "Saving…" : "Proceed"}
          </button>
          <button type="button" className="danger" disabled={busy} onClick={() => void answer("stop")}>
            {savingVerdict === "stop" ? "Saving…" : "Stop"}
          </button>
        </div>
      ) : !canAnswer ? (
        <p className="muted">An org owner or admin must answer this gate.</p>
      ) : null}
      {error ? <p className="banner small" role="alert">{error}</p> : null}
    </fieldset>
  );
}
