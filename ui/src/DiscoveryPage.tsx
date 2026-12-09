import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  approveDiscovery,
  getDiscovery,
  isUnapproved,
  listPersonas,
  type DiscoveryView,
  type Persona,
  type UserStory,
} from "./discovery";
import { useShell } from "./shell";

function formatTime(value: string): string {
  return new Date(value).toLocaleString();
}

export function DiscoveryPage({
  onUnapprovedChange,
}: {
  onUnapprovedChange?: (unapproved: boolean) => void;
}) {
  const { projectId, projects, selectProject } = useShell();
  const project = projects.find((item) => item.id === projectId);
  const [discovery, setDiscovery] = useState<DiscoveryView | null>(null);
  const [personas, setPersonas] = useState<Persona[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [approving, setApproving] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const requestId = useRef(0);
  const approvingRef = useRef(false);
  const currentProjectId = useRef(projectId);
  currentProjectId.current = projectId;

  const load = useCallback(async () => {
    const loadId = ++requestId.current;
    if (!projectId) {
      setDiscovery(null);
      setPersonas([]);
      setError(null);
      setLoading(false);
      onUnapprovedChange?.(false);
      return;
    }
    setLoading(true);
    try {
      const [current, currentPersonas] = await Promise.all([
        getDiscovery(projectId),
        project?.org_id ? listPersonas(project.org_id).catch(() => []) : [],
      ]);
      if (requestId.current !== loadId) return;
      setDiscovery(current);
      setPersonas(currentPersonas);
      setError(null);
      onUnapprovedChange?.(isUnapproved(current));
    } catch (failure) {
      if (requestId.current !== loadId) return;
      setError(
        failure instanceof Error ? failure.message : "failed to load discovery",
      );
    } finally {
      if (requestId.current === loadId) setLoading(false);
    }
  }, [onUnapprovedChange, project?.org_id, projectId]);

  useEffect(() => {
    requestId.current += 1;
    setDiscovery(null);
    setPersonas([]);
    setError(null);
    setNotice(null);
    setLoading(Boolean(projectId));
    setApproving(false);
    approvingRef.current = false;
    if (!projectId) onUnapprovedChange?.(false);
    void load();
    return () => {
      requestId.current += 1;
    };
  }, [load]);

  const latestVersions = useMemo(
    () => new Map(personas.map((persona) => [persona.id, persona.version])),
    [personas],
  );
  const storiesByPersona = useMemo(() => {
    const groups = new Map<string, UserStory[]>();
    for (const story of discovery?.stories ?? []) {
      groups.set(story.persona_id, [...(groups.get(story.persona_id) ?? []), story]);
    }
    return groups;
  }, [discovery?.stories]);
  const hasRecords = Boolean(
    discovery &&
      (discovery.roster.length || discovery.stories.length || discovery.jobs.length),
  );
  const unapproved = discovery ? isUnapproved(discovery) : false;
  const approvedRevision = discovery?.newest_approved_revision ?? null;

  const approve = async () => {
    if (!projectId || !hasRecords || error || loading || approvingRef.current) return;
    const approvedProjectId = projectId;
    approvingRef.current = true;
    setApproving(true);
    setNotice(null);
    try {
      const result = await approveDiscovery(projectId);
      if (currentProjectId.current === approvedProjectId) {
        setNotice(
          result.created
            ? `Approved as revision ${result.revision.counter}`
            : `Already approved as revision ${result.revision.counter}`,
        );
        await load();
      }
    } catch (failure) {
      if (currentProjectId.current === approvedProjectId) {
        setError(failure instanceof Error ? failure.message : "approval failed");
      }
    } finally {
      approvingRef.current = false;
      setApproving(false);
    }
  };

  if (!projectId) {
    return (
      <div className="page">
        <div className="empty">
          <h2>Select a project</h2>
          <p>Discovery belongs to a project. Pick one from the sidebar.</p>
          {projects[0] ? (
            <button type="button" className="ghost" onClick={() => selectProject(projects[0])}>
              Open {projects[0].slug}
            </button>
          ) : null}
        </div>
      </div>
    );
  }

  return (
    <div className="page discovery-page" aria-busy={loading || approving}>
      <div className="page-head">
        <div>
          <h2>Discovery</h2>
          <p className="muted">{project?.name ?? "Selected project"} · what the next attempt will read</p>
        </div>
        <button
          type="button"
          className="primary"
          onClick={() => void approve()}
          disabled={!hasRecords || !unapproved || approving || loading || Boolean(error)}
        >
          {approving ? "Approving…" : "Approve working set"}
        </button>
      </div>

      {error ? (
        <div className="banner" role="alert">
          <span>{error}</span>
          <button type="button" className="ghost" onClick={() => void load()}>Retry</button>
        </div>
      ) : null}
      {notice ? <p className="discovery-notice" role="status">{notice}</p> : null}

      {loading && !discovery ? <p className="muted">Loading discovery…</p> : null}

      {discovery ? (
        <>
          <section className={`revision-strip ${unapproved ? "unapproved" : ""}`} aria-label="Discovery revision">
            {unapproved ? (
              <>
                <strong>Unapproved changes</strong>
                <span>
                  {approvedRevision
                    ? `since revision ${approvedRevision.counter}`
                    : "This working set has not been approved."}
                </span>
              </>
            ) : approvedRevision ? (
              <span>
                Revision {approvedRevision.counter} approved{approvedRevision.approved_by ? ` by ${approvedRevision.approved_by}` : ""} · {formatTime(approvedRevision.approved_at ?? approvedRevision.created_at)}
              </span>
            ) : (
              <span>No approved revision yet.</span>
            )}
          </section>

          {!hasRecords ? (
            <div className="empty discovery-empty">
              <h3>Who it's for</h3>
              <p>Describe who the app is for in Chat. The assistant can record personas, stories, and jobs from that conversation.</p>
            </div>
          ) : (
            <div className="discovery-grid">
              <section className="discovery-section">
                <h3>Who it's for</h3>
                {discovery.roster.length ? (
                  <ul className="discovery-list">
                    {discovery.roster.map((entry) => {
                      const latest = latestVersions.get(entry.persona_id);
                      return (
                        <li className="discovery-card" key={entry.persona_id}>
                          <div className="discovery-card-head">
                            <strong>{entry.persona.name}</strong>
                            <span className="muted">v{entry.persona_version}</span>
                          </div>
                          <p>{entry.persona.role}</p>
                          {latest && latest > entry.persona_version ? (
                            <span className="version-marker">v{latest} available</span>
                          ) : null}
                        </li>
                      );
                    })}
                  </ul>
                ) : <p className="muted">No one is on the project roster yet.</p>}
              </section>

              <section className="discovery-section">
                <h3>What they need</h3>
                {discovery.stories.length ? (
                  <div className="discovery-groups">
                    {discovery.roster.map((entry) => {
                      const stories = storiesByPersona.get(entry.persona_id) ?? [];
                      return stories.length ? (
                        <div className="discovery-group" key={entry.persona_id}>
                          <h4>{entry.persona.name}</h4>
                          <ul className="discovery-list">
                            {stories.map((story) => (
                              <li className="discovery-card" key={story.id}>
                                <div className="discovery-card-head">
                                  <strong>{story.title}</strong>
                                  <span className={`priority ${story.priority}`}>{story.priority}</span>
                                </div>
                                <p>As {story.as_a}, I want {story.i_want}, so that {story.so_that}.</p>
                                <ul className="criteria-list">
                                  {story.acceptance_criteria.map((criterion, index) => <li key={`${story.id}-${index}`}>{criterion}</li>)}
                                </ul>
                              </li>
                            ))}
                          </ul>
                        </div>
                      ) : null;
                    })}
                  </div>
                ) : <p className="muted">No stories have been recorded.</p>}
              </section>

              <section className="discovery-section discovery-jobs">
                <h3>Jobs</h3>
                {discovery.jobs.length ? (
                  <ul className="discovery-list">
                    {discovery.jobs.map((job) => (
                      <li className="discovery-card" key={job.id}>
                        <strong>{job.situation}</strong>
                        <p>{job.motivation}</p>
                        <p><span className="muted">Outcome:</span> {job.outcome}</p>
                        {job.workaround ? <p><span className="muted">Current workaround:</span> {job.workaround}</p> : null}
                      </li>
                    ))}
                  </ul>
                ) : <p className="muted">No jobs have been recorded.</p>}
              </section>
            </div>
          )}
        </>
      ) : null}
    </div>
  );
}
