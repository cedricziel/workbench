import { useEffect, useState } from "react";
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
  useEffect(() => {
    let cancelled = false;
    setPolicy(null);
    setError(null);
    setBusy(false);
    if (!orgId) return () => { cancelled = true; };
    void getWorkflowPolicy(orgId)
      .then((value) => {
        if (cancelled) return;
        setPolicy(value);
      })
      .catch((failure: unknown) => {
        if (cancelled) return;
        setError(failure instanceof Error ? failure.message : "Could not load workflow policy.");
      });
    return () => { cancelled = true; };
  }, [orgId]);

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
      {!orgId ? <p className="muted">Select an organization to configure workflow gates.</p> : !policy ? <p className="muted">Loading workflow policy…</p> : (
        <div className="workflow-gate-list">
          {workflowGates.map((gate) => (
            <fieldset className="workflow-gate" key={gate}>
              <legend>{gateTitle[gate]}</legend>
              <label><input type="checkbox" checked={policy[gate].enabled} disabled={!canEdit || busy} onChange={(event) => void update(gate, "enabled", event.target.checked)} /> Enabled</label>
              <label><input type="checkbox" checked={policy[gate].locked} disabled={!canEdit || busy} onChange={(event) => void update(gate, "locked", event.target.checked)} /> Lock project setting</label>
            </fieldset>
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
  useEffect(() => {
    let cancelled = false;
    setSettings(null);
    setError(null);
    setBusy(false);
    if (!projectId) return () => { cancelled = true; };
    void getProjectWorkflowSettings(projectId)
      .then((value) => {
        if (cancelled) return;
        setSettings(value);
      })
      .catch((failure: unknown) => {
        if (cancelled) return;
        setError(failure instanceof Error ? failure.message : "Could not load project workflow gates.");
      });
    return () => { cancelled = true; };
  }, [projectId]);

  const update = async (gate: WorkflowGate, value: boolean | null) => {
    if (!settings || settings[gate].locked) return;
    setBusy(true);
    setError(null);
    try {
      setSettings(await updateProjectWorkflowSettings(projectId, { [gate]: value }));
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Could not update project workflow gates.");
      if ((failure as Error & { status?: number }).status === 409) {
        try {
          setSettings(await getProjectWorkflowSettings(projectId));
        } catch {
          return;
        }
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="page workflow-settings">
      <div className="page-head"><div><h2>Project workflow gates</h2><p className="muted">Use the organization value or set a project override.</p></div></div>
      {error ? <p className="banner" role="alert">{error}</p> : null}
      {!projectId ? <p className="muted">Select a project to configure workflow gates.</p> : !settings ? <p className="muted">Loading project workflow gates…</p> : (
        <div className="workflow-gate-list">
          {workflowGates.map((gate) => {
            const setting = settings[gate];
            return <fieldset className="workflow-gate" key={gate}>
              <legend>{gateTitle[gate]}</legend>
              <p>Organization: {setting.org_enabled ? "enabled" : "disabled"}</p>
              <p>Effective: {setting.enabled ? "enabled" : "disabled"}</p>
              {setting.locked ? <p className="muted">Locked by organization: {setting.org_enabled ? "enabled" : "disabled"}</p> : null}
              <label htmlFor={`${gate}-setting`}>{gateTitle[gate]} project setting</label>
              <select id={`${gate}-setting`} value={setting.project_override === null ? "inherit" : String(setting.project_override)} disabled={busy || setting.locked} onChange={(event) => void update(gate, event.target.value === "inherit" ? null : event.target.value === "true")}>
                <option value="inherit">Inherit · {setting.org_enabled ? "enabled" : "disabled"} by organization</option>
                <option value="true">Enabled</option>
                <option value="false">Disabled</option>
              </select>
            </fieldset>;
          })}
        </div>
      )}
    </div>
  );
}
