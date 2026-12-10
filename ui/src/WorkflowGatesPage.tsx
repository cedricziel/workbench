import { useCallback, useEffect, useState } from "react";
import {
  getProjectWorkflowSettings,
  getWorkflowPolicy,
  updateProjectWorkflowSettings,
  updateWorkflowPolicy,
  workflowGates,
  type ProjectWorkflowSettings,
  type WorkflowGate,
  type WorkflowPolicy,
} from "./workflowGates";

const gateTitle: Record<WorkflowGate, string> = {
  spec: "Spec",
  preview: "Preview",
  "operator-review": "Operator review",
  promote: "Promote",
};

export function OrgWorkflowSettingsPage({
  orgId,
  role,
}: {
  orgId: string;
  role?: string;
}) {
  const [policy, setPolicy] = useState<WorkflowPolicy | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const canEdit = role === "owner" || role === "admin";
  const load = useCallback(async () => {
    try {
      setPolicy(await getWorkflowPolicy(orgId));
      setError(null);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Could not load workflow policy.");
    }
  }, [orgId]);
  useEffect(() => { void load(); }, [load]);

  const update = async (gate: WorkflowGate, field: "enabled" | "locked", value: boolean) => {
    if (!policy || !canEdit) return;
    setBusy(true);
    setError(null);
    try {
      setPolicy(await updateWorkflowPolicy(orgId, {
        [gate]: { ...policy[gate], [field]: value },
      }));
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Could not update workflow policy.");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="page workflow-settings">
      <div className="page-head"><div><h2>Organization workflow gates</h2><p className="muted">Choose which gates apply across this organization.</p></div></div>
      {error ? <p className="banner" role="alert">{error}</p> : null}
      {!policy ? <p className="muted">Loading workflow policy…</p> : (
        <div className="workflow-gate-list">
          {workflowGates.map((gate) => (
            <section className="workflow-gate" key={gate}>
              <h3>{gateTitle[gate]}</h3>
              <label><input aria-label={`${gateTitle[gate]} enabled`} type="checkbox" checked={policy[gate].enabled} disabled={!canEdit || busy} onChange={(event) => void update(gate, "enabled", event.target.checked)} /> Enabled</label>
              <label><input aria-label={`${gateTitle[gate]} locked`} type="checkbox" checked={policy[gate].locked} disabled={!canEdit || busy} onChange={(event) => void update(gate, "locked", event.target.checked)} /> Lock project setting</label>
            </section>
          ))}
        </div>
      )}
      {!canEdit ? <p className="muted">Only org owners and admins can edit workflow policy.</p> : null}
    </div>
  );
}

export function ProjectWorkflowSettingsPage({ projectId }: { projectId: string }) {
  const [settings, setSettings] = useState<ProjectWorkflowSettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const load = useCallback(async () => {
    try {
      setSettings(await getProjectWorkflowSettings(projectId));
      setError(null);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Could not load project workflow gates.");
    }
  }, [projectId]);
  useEffect(() => { void load(); }, [load]);

  const update = async (gate: WorkflowGate, value: boolean | null) => {
    if (!settings || settings[gate].locked) return;
    setBusy(true);
    setError(null);
    try {
      setSettings(await updateProjectWorkflowSettings(projectId, { [gate]: value }));
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Could not update project workflow gates.");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="page workflow-settings">
      <div className="page-head"><div><h2>Project workflow gates</h2><p className="muted">Use the organization value or set a project override.</p></div></div>
      {error ? <p className="banner" role="alert">{error}</p> : null}
      {!settings ? <p className="muted">Loading project workflow gates…</p> : (
        <div className="workflow-gate-list">
          {workflowGates.map((gate) => {
            const setting = settings[gate];
            return <section className="workflow-gate" key={gate}>
              <h3>{gateTitle[gate]}</h3>
              <p>Organization: {setting.org_enabled ? "enabled" : "disabled"}</p>
              <p>Effective: {setting.enabled ? "enabled" : "disabled"}</p>
              {setting.locked ? <p className="muted">Locked by organization: {setting.org_enabled ? "enabled" : "disabled"}</p> : null}
              <label htmlFor={`${gate}-setting`}>{gateTitle[gate]} project setting</label>
              <select id={`${gate}-setting`} aria-label={`${gateTitle[gate]} project setting`} value={setting.project_override === null ? "inherit" : String(setting.project_override)} disabled={busy || setting.locked} onChange={(event) => void update(gate, event.target.value === "inherit" ? null : event.target.value === "true")}>
                <option value="inherit">Inherit · {setting.org_enabled ? "enabled" : "disabled"} by organization</option>
                <option value="true">Enabled</option>
                <option value="false">Disabled</option>
              </select>
            </section>;
          })}
        </div>
      )}
    </div>
  );
}
