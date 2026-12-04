import { useState, type FormEvent } from "react";
import { AppLink } from "./applink";
import { slugPreview, type Project } from "./projects";

type Props = {
  projects: Project[];
  activeId: string;
  busy: boolean;
  error: string | null;
  onSelect: (id: string) => void;
  /** Resolves to an error message when the create was rejected, else null. */
  onCreate: (name: string) => Promise<string | null>;
  onRename: (id: string, name: string) => Promise<void>;
  onDelete: (id: string) => Promise<void>;
  onDismissError: () => void;
};

export function ProjectSidebar({
  projects,
  activeId,
  busy,
  error,
  onSelect,
  onCreate,
  onRename,
  onDelete,
  onDismissError,
}: Props) {
  const [draft, setDraft] = useState("");
  const [createError, setCreateError] = useState<string | null>(null);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editName, setEditName] = useState("");
  const [confirmId, setConfirmId] = useState<string | null>(null);

  const active = projects.find((project) => project.id === activeId);

  const canCreate = draft.trim() !== "";
  const slug = slugPreview(draft);

  async function create(event: FormEvent) {
    event.preventDefault();
    if (!canCreate) return;
    const failure = await onCreate(draft);
    setCreateError(failure);
    if (failure === null) setDraft("");
  }

  function startRename(project: Project) {
    setConfirmId(null);
    setEditingId(project.id);
    setEditName(project.name);
  }

  async function commitRename(id: string) {
    const name = editName.trim();
    setEditingId(null);
    if (!name) return;
    await onRename(id, name);
  }

  async function remove(id: string) {
    setConfirmId(null);
    await onDelete(id);
  }

  return (
    <aside className="projects" aria-label="Projects">
      <div className="projects-head">
        <h2>Projects</h2>
        <span className="projects-count">{projects.length}</span>
      </div>

      <div className="project-list">
        <button
          type="button"
          className={`project-row auto ${activeId ? "" : "active"}`}
          aria-current={activeId ? undefined : "true"}
          onClick={() => onSelect("")}
        >
          <span className="project-name">Auto</span>
          <span className="project-slug">let the assistant choose</span>
        </button>

        {projects.map((project) => {
          const selected = project.id === activeId;
          const editing = editingId === project.id;
          return (
            <div
              key={project.id}
              className={`project-row ${selected ? "active" : ""}`}
            >
              {editing ? (
                <div className="project-edit">
                  <input
                    autoFocus
                    aria-label={`New name for ${project.name}`}
                    value={editName}
                    onChange={(event) => setEditName(event.target.value)}
                    onBlur={() => void commitRename(project.id)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") void commitRename(project.id);
                      if (event.key === "Escape") setEditingId(null);
                    }}
                  />
                  <button
                    type="button"
                    className="ghost"
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={() => void commitRename(project.id)}
                  >
                    save
                  </button>
                </div>
              ) : (
                <button
                  type="button"
                  className="project-select"
                  aria-current={selected ? "true" : undefined}
                  onClick={() => onSelect(project.id)}
                >
                  <span className="project-name">{project.name}</span>
                  <span className="project-slug">{project.slug}</span>
                </button>
              )}

              {selected && !editing ? (
                <div className="project-actions">
                  <button
                    type="button"
                    className="ghost"
                    onClick={() => startRename(project)}
                    disabled={busy}
                  >
                    rename
                  </button>
                  {confirmId === project.id ? (
                    <>
                      <button
                        type="button"
                        className="danger"
                        onClick={() => void remove(project.id)}
                        disabled={busy}
                      >
                        confirm
                      </button>
                      <button
                        type="button"
                        className="ghost"
                        onClick={() => setConfirmId(null)}
                      >
                        cancel
                      </button>
                    </>
                  ) : (
                    <button
                      type="button"
                      className="ghost"
                      onClick={() => setConfirmId(project.id)}
                      disabled={busy}
                    >
                      delete
                    </button>
                  )}
                </div>
              ) : null}
            </div>
          );
        })}

        {projects.length === 0 ? (
          <p className="projects-empty">
            No projects yet. Create one below, or ask the assistant.
          </p>
        ) : null}
      </div>

      <form className="create-project" onSubmit={(event) => void create(event)}>
        <div className="create-project-row">
          <input
            aria-label="New project name"
            aria-describedby="create-project-help"
            aria-invalid={createError ? true : undefined}
            placeholder="New project name"
            value={draft}
            onChange={(event) => {
              setDraft(event.target.value);
              setCreateError(null);
            }}
            disabled={busy}
          />
          <button
            type="submit"
            className="primary"
            disabled={busy || !canCreate}
          >
            {busy ? "working…" : "create"}
          </button>
        </div>
        <div id="create-project-help" className="create-project-help">
          {createError ? (
            <p className="create-project-error" role="alert">
              {createError}
            </p>
          ) : slug ? (
            <p className="create-project-slug">
              Slug: <code>{slug}</code>
            </p>
          ) : null}
        </div>
      </form>

      {error ? (
        <p className="projects-error" role="alert">
          {error}
          <button type="button" className="ghost" onClick={onDismissError}>
            dismiss
          </button>
        </p>
      ) : null}

      {active ? (
        <div className="projects-links">
          <AppLink url={active.url} />
          <a href={active.repository_url} target="_blank" rel="noreferrer">
            repository
          </a>
        </div>
      ) : null}
    </aside>
  );
}
