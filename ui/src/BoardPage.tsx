import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  type DragEvent,
  type FormEvent,
} from "react";
import type { Attempt } from "./attempts";
import {
  createStage,
  createWorkItem,
  deleteStage,
  deleteWorkItem,
  getBoard,
  getWorkItem,
  moveWorkItem,
  startWorkItem,
  updateStage,
  updateWorkItem,
  type Board,
  type BoardItem,
  type BoardStage,
  type BoardStageColumn,
  type Priority,
  type WorkItemDetail,
} from "./board";
import { AttemptList, stageLabel } from "./AttemptViews";
import { useLiveProjects } from "./live";
import { useShell } from "./shell";
import { GateDecisionControls } from "./GateDecisionControls";
import { gateForAttemptStage } from "./workflowGates";

const PRIORITIES: Priority[] = ["low", "normal", "high", "urgent"];

function isActive(attempt: Attempt | null | undefined): boolean {
  return Boolean(
    attempt &&
      (["queued", "generating", "building", "deploying"].includes(
        attempt.stage,
      ) ||
        attempt.stage.startsWith("awaiting_")),
  );
}

function updateLatest(board: Board, attempt: Attempt): Board {
  const itemId = attempt.work_item_id;
  if (!itemId) return board;
  return {
    ...board,
    stages: board.stages.map((stage) => ({
      ...stage,
      items: stage.items.map((item) =>
        item.id === itemId ? { ...item, latest_attempt: attempt } : item,
      ),
    })),
  };
}

export function BoardPage({
  focusItemId,
  onFocused,
  onOpenDecision,
  role,
}: {
  focusItemId?: string | null;
  onFocused?: () => void;
  onOpenDecision?: (decisionId: string) => void;
  role?: string;
} = {}) {
  const { projectId, projects, selectProject } = useShell();
  const { subscribe } = useLiveProjects();
  const [board, setBoard] = useState<Board | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);
  const [labelFilter, setLabelFilter] = useState("");
  const [assigneeFilter, setAssigneeFilter] = useState("");

  const project = projects.find((item) => item.id === projectId);
  const gateAttemptsByDecisionId = useMemo(() => {
    const attempts = new Map<string, Attempt>();
    for (const item of board?.stages.flatMap((stage) => stage.items) ?? []) {
      const attempt = item.latest_attempt;
      if (attempt?.gate_decision_id) attempts.set(attempt.gate_decision_id, attempt);
    }
    return attempts;
  }, [board]);
  const openItem = useCallback(
    (item: BoardItem) => {
      if (
        item.decision &&
        !gateAttemptsByDecisionId.has(item.id) &&
        onOpenDecision
      ) onOpenDecision(item.id);
      else setSelected(item.id);
    },
    [gateAttemptsByDecisionId, onOpenDecision],
  );

  const load = useCallback(async () => {
    if (!projectId) {
      setBoard(null);
      return;
    }
    setLoading(true);
    try {
      setBoard(await getBoard(projectId));
      setError(null);
    } catch (failure) {
      setError(
        failure instanceof Error ? failure.message : "failed to load the board",
      );
    } finally {
      setLoading(false);
    }
  }, [projectId]);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    if (!focusItemId) return;
    setSelected(focusItemId);
    onFocused?.();
  }, [focusItemId, onFocused]);

  useEffect(
    () =>
      subscribe((event) => {
        if (!projectId) return;
        if (event.type === "resync") {
          void load();
          return;
        }
        if (event.type === "board.updated" && event.project_id === projectId) {
          void load();
          return;
        }
        if (
          event.type === "project.deleted" &&
          event.project.id === projectId
        ) {
          setBoard(null);
          setError("this project was deleted");
          return;
        }
        if (
          event.type === "attempt.queued" ||
          event.type === "attempt.updated"
        ) {
          setBoard((current) =>
            current ? updateLatest(current, event.attempt) : current,
          );
        }
      }),
    [load, projectId, subscribe],
  );

  const filtered = useMemo(() => {
    if (!board) return null;
    const label = labelFilter.trim().toLowerCase();
    const assignee = assigneeFilter.trim().toLowerCase();
    const items = (stage: BoardStageColumn) =>
      stage.items.filter(
        (item) =>
          (!label ||
            item.labels.some((value) => value.toLowerCase().includes(label))) &&
          (!assignee || (item.assignee ?? "").toLowerCase().includes(assignee)),
      );
    return {
      ...board,
      stages: board.stages.map((stage) => ({ ...stage, items: items(stage) })),
    };
  }, [assigneeFilter, board, labelFilter]);

  if (!projectId) {
    return (
      <div className="page">
        <div className="empty">
          <h3>Select a project</h3>
          <p>The board belongs to a project. Pick one from the sidebar.</p>
          {projects.length > 0 ? (
            <button
              type="button"
              className="ghost"
              onClick={() => selectProject(projects[0])}
            >
              Open {projects[0].slug}
            </button>
          ) : null}
        </div>
      </div>
    );
  }

  return (
    <div className="page board-page">
      <div className="page-head">
        <div>
          <h2>{project?.name ?? "Board"}</h2>
          <p className="muted">
            {project ? project.slug : "select a project"} · drag cards between
            stages
          </p>
        </div>
        <div className="board-filters">
          <input
            type="search"
            placeholder="filter label"
            value={labelFilter}
            onChange={(event) => setLabelFilter(event.target.value)}
            aria-label="Filter by label"
          />
          <input
            type="search"
            placeholder="filter assignee"
            value={assigneeFilter}
            onChange={(event) => setAssigneeFilter(event.target.value)}
            aria-label="Filter by assignee"
          />
          <button type="button" className="ghost" onClick={() => void load()}>
            {loading ? "refreshing…" : "refresh"}
          </button>
        </div>
      </div>

      {error ? <p className="banner">{error}</p> : null}

      {!filtered ? (
        <p className="muted">Loading the board…</p>
      ) : filtered.stages.length === 0 ? (
        <div className="empty">
          <h3>No stages</h3>
          <p>Create a stage to start planning work.</p>
          <NewStage projectId={projectId} onCreated={() => void load()} />
        </div>
      ) : (
        <div className="board">
          {filtered.stages.map((stage, index) => (
            <StageColumn
              key={stage.id}
              projectId={projectId}
              stage={stage}
              stages={filtered.stages}
              decisionIds={new Set(
                (board?.stages ?? [])
                  .flatMap((column) => column.items)
                  .filter((item) => item.decision)
                  .map((item) => item.id),
              )}
              index={index}
              onChanged={() => void load()}
              onOpen={openItem}
              onOpenDecision={onOpenDecision}
              gateAttemptsByDecisionId={gateAttemptsByDecisionId}
            />
          ))}
          <div className="board-add-stage">
            <NewStage projectId={projectId} onCreated={() => void load()} />
          </div>
        </div>
      )}

      {selected ? (
        <CardPanel
          key={selected}
          projectId={projectId}
          slug={project?.slug ?? projectId}
          itemId={selected}
          gateAttempt={gateAttemptsByDecisionId.get(selected)}
          orgId={project?.org_id ?? ""}
          role={role}
          stages={filtered?.stages ?? board?.stages ?? []}
          subscribe={subscribe}
          onClose={() => setSelected(null)}
          onChanged={() => void load()}
          onOpenDecision={onOpenDecision}
        />
      ) : null}
    </div>
  );
}

function StageColumn({
  projectId,
  stage,
  stages,
  decisionIds,
  index,
  onChanged,
  onOpen,
  onOpenDecision,
  gateAttemptsByDecisionId,
}: {
  projectId: string;
  stage: BoardStageColumn;
  stages: BoardStageColumn[];
  decisionIds: ReadonlySet<string>;
  index: number;
  onChanged: () => void;
  onOpen: (item: BoardItem) => void;
  onOpenDecision?: (decisionId: string) => void;
  gateAttemptsByDecisionId: ReadonlyMap<string, Attempt>;
}) {
  const [title, setTitle] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [settings, setSettings] = useState(false);

  const add = async (event: FormEvent) => {
    event.preventDefault();
    if (!title.trim()) return;
    setBusy(true);
    setError(null);
    try {
      await createWorkItem(projectId, {
        board_stage_id: stage.id,
        title: title.trim(),
      });
      setTitle("");
      onChanged();
    } catch (failure) {
      setError(
        failure instanceof Error ? failure.message : "failed to add card",
      );
    } finally {
      setBusy(false);
    }
  };

  const drop = async (event: DragEvent, position: number) => {
    event.preventDefault();
    event.stopPropagation();
    const itemId = event.dataTransfer.getData("text/work-item");
    if (!itemId) return;
    if (stage.auto_start && decisionIds.has(itemId)) return;
    try {
      await moveWorkItem(projectId, itemId, stage.id, position);
      onChanged();
    } catch (failure) {
      setError(
        failure instanceof Error ? failure.message : "failed to move card",
      );
    }
  };

  return (
    <section
      className="column"
      onDragOver={(event) => event.preventDefault()}
      onDrop={(event) => void drop(event, stage.items.length)}
    >
      <header className="column-head">
        <button
          type="button"
          className="column-title"
          onClick={() => setSettings((value) => !value)}
          title="Stage settings"
        >
          {stage.name}
          <span className="count-badge">{stage.items.length}</span>
        </button>
        <span className="stage-flags">
          {stage.auto_start ? <span className="flag">auto</span> : null}
          {stage.on_success_stage_id ? (
            <span className="flag">route</span>
          ) : null}
        </span>
      </header>

      {settings ? (
        <StageSettings
          projectId={projectId}
          stage={stage}
          stages={stages}
          index={index}
          onChanged={onChanged}
          onClose={() => setSettings(false)}
        />
      ) : null}

      {error ? (
        <p className="banner small" role="alert">
          {error}
        </p>
      ) : null}

      <div className="cards">
        {stage.items.map((item, position) => (
          <Card
            key={item.id}
            item={item}
            gateAttempt={gateAttemptsByDecisionId.get(item.id)}
            onOpen={() => onOpen(item)}
            onOpenDecision={onOpenDecision}
            onDrop={(event) => void drop(event, position)}
          />
        ))}
      </div>

      <form className="add-card" onSubmit={add}>
        <input
          value={title}
          onChange={(event) => setTitle(event.target.value)}
          placeholder="new card"
          aria-label={`Add a card to ${stage.name}`}
        />
        <button type="submit" className="ghost" disabled={busy}>
          add
        </button>
      </form>
    </section>
  );
}

function Card({
  item,
  gateAttempt,
  onOpen,
  onOpenDecision,
  onDrop,
}: {
  item: BoardItem;
  gateAttempt?: Attempt;
  onOpen: () => void;
  onOpenDecision?: (decisionId: string) => void;
  onDrop: (event: DragEvent) => void;
}) {
  const attempt = item.latest_attempt;
  const active = isActive(attempt);
  const running = active && !attempt?.stage.startsWith("awaiting_");
  const gate = gateForAttemptStage(gateAttempt?.stage ?? attempt?.stage ?? "");
  return (
    <article
      className={`card ${item.decision ? "decision-card" : (attempt?.stage ?? "idle")}`}
      draggable={!item.decision}
      onDragStart={(event) => {
        if (item.decision) {
          event.preventDefault();
          return;
        }
        event.dataTransfer.setData("text/work-item", item.id);
        event.dataTransfer.effectAllowed = "move";
      }}
      onDragOver={(event) => event.preventDefault()}
      onDrop={onDrop}
      onClick={onOpen}
      tabIndex={0}
      onKeyDown={(event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          onOpen();
        }
      }}
    >
      <div className="card-top">
        {item.decision ? (
          <span className="decision-kind">Decision · {item.decision.kind}</span>
        ) : (
          <span className={`priority ${item.priority}`}>{item.priority}</span>
        )}
        {attempt ? (
          <span className={`stage-badge ${attempt.stage}`}>
            {running ? <span className="spinner" aria-hidden="true" /> : null}
            {stageLabel(attempt.stage)}
          </span>
        ) : null}
      </div>
      {gate && item.decision ? (
        <p className="muted">
          {gate} gate · Attempt {gateAttempt?.id ?? "unknown"} · Audience {item.decision.audience}
        </p>
      ) : null}
      {attempt?.gate_decision_id ? (
        <button
          type="button"
          className="ghost"
          onClick={(event) => {
            event.stopPropagation();
            onOpenDecision?.(attempt.gate_decision_id!);
          }}
        >
          Open gate decision
        </button>
      ) : null}
      <p className="card-title">{item.title}</p>
      {item.labels.length > 0 ? (
        <div className="chips">
          {item.labels.map((label) => (
            <span key={label} className="chip">
              {label}
            </span>
          ))}
        </div>
      ) : null}
      <div className="card-meta">
        <span className="muted">{item.assignee ?? "unassigned"}</span>
        {attempt?.error ? <span className="failure">failed</span> : null}
      </div>
    </article>
  );
}

function StageSettings({
  projectId,
  stage,
  stages,
  index,
  onChanged,
  onClose,
}: {
  projectId: string;
  stage: BoardStage;
  stages: BoardStageColumn[];
  index: number;
  onChanged: () => void;
  onClose: () => void;
}) {
  const [name, setName] = useState(stage.name);
  const [autoStart, setAutoStart] = useState(stage.auto_start);
  const [target, setTarget] = useState(stage.on_success_stage_id ?? "");
  const [retries, setRetries] = useState(String(stage.max_retries));
  const [error, setError] = useState<string | null>(null);

  const save = async (position = stage.position) => {
    setError(null);
    try {
      await updateStage(projectId, stage.id, {
        name: name.trim(),
        auto_start: autoStart,
        on_success_stage_id: target || null,
        max_retries: Number(retries),
        position,
      });
      onChanged();
      onClose();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "failed to save");
    }
  };

  const move = async (delta: number) => {
    const next = Math.max(0, Math.min(stages.length - 1, index + delta));
    if (next === index) return;
    await save(next);
  };

  const remove = async () => {
    if (!window.confirm(`Delete the ${stage.name} stage?`)) return;
    setError(null);
    try {
      await deleteStage(projectId, stage.id);
      onChanged();
      onClose();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "failed to delete");
    }
  };

  return (
    <div className="stage-settings">
      <input
        value={name}
        onChange={(event) => setName(event.target.value)}
        aria-label="Stage name"
      />
      <label className="check">
        <input
          type="checkbox"
          checked={autoStart}
          onChange={(event) => setAutoStart(event.target.checked)}
        />
        auto-start
      </label>
      <label className="field">
        success target
        <select
          value={target}
          onChange={(event) => setTarget(event.target.value)}
        >
          <option value="">none</option>
          {stages
            .filter((item) => item.id !== stage.id)
            .map((item) => (
              <option key={item.id} value={item.id}>
                {item.name}
              </option>
            ))}
        </select>
      </label>
      <label className="field">
        max retries
        <input
          type="number"
          min={0}
          value={retries}
          onChange={(event) => setRetries(event.target.value)}
        />
      </label>
      <div className="settings-actions">
        <button type="button" className="ghost" onClick={() => void move(-1)}>
          ←
        </button>
        <button type="button" className="ghost" onClick={() => void move(1)}>
          →
        </button>
        <button type="button" onClick={() => void save()}>
          save
        </button>
        <button type="button" className="danger" onClick={() => void remove()}>
          delete
        </button>
      </div>
      {error ? <p className="banner small">{error}</p> : null}
    </div>
  );
}

function NewStage({
  projectId,
  onCreated,
}: {
  projectId: string;
  onCreated: () => void;
}) {
  const [name, setName] = useState("");
  const [open, setOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const add = async (event: FormEvent) => {
    event.preventDefault();
    if (!name.trim()) return;
    setError(null);
    try {
      await createStage(projectId, { name: name.trim() });
      setName("");
      setOpen(false);
      onCreated();
    } catch (failure) {
      setError(
        failure instanceof Error ? failure.message : "failed to add stage",
      );
    }
  };

  if (!open) {
    return (
      <button type="button" className="ghost" onClick={() => setOpen(true)}>
        + stage
      </button>
    );
  }

  return (
    <form className="add-stage" onSubmit={add}>
      <input
        value={name}
        onChange={(event) => setName(event.target.value)}
        placeholder="stage name"
        aria-label="New stage name"
      />
      <button type="submit">add</button>
      <button type="button" className="ghost" onClick={() => setOpen(false)}>
        cancel
      </button>
      {error ? <p className="banner small">{error}</p> : null}
    </form>
  );
}

function CardPanel({
  projectId,
  gateAttempt: linkedGateAttempt,
  orgId,
  role,
  slug,
  itemId,
  stages,
  subscribe,
  onClose,
  onChanged,
  onOpenDecision,
}: {
  projectId: string;
  gateAttempt?: Attempt;
  orgId: string;
  role?: string;
  slug: string;
  itemId: string;
  stages: BoardStageColumn[];
  subscribe: ReturnType<typeof useLiveProjects>["subscribe"];
  onClose: () => void;
  onChanged: () => void;
  onOpenDecision?: (decisionId: string) => void;
}) {
  const [detail, setDetail] = useState<WorkItemDetail | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [priority, setPriority] = useState<Priority>("normal");
  const [labels, setLabels] = useState("");
  const [assignee, setAssignee] = useState("");
  const [stageId, setStageId] = useState("");
  const [position, setPosition] = useState("0");

  const load = useCallback(async () => {
    try {
      const loaded = await getWorkItem(projectId, itemId);
      setDetail(loaded);
      setTitle(loaded.title);
      setDescription(loaded.description);
      setPriority(loaded.priority);
      setLabels(loaded.labels.join(", "));
      setAssignee(loaded.assignee ?? "");
      setStageId(loaded.board_stage_id);
      setPosition(String(loaded.position));
      setError(null);
    } catch (failure) {
      setError(
        failure instanceof Error ? failure.message : "failed to load the card",
      );
    }
  }, [itemId, projectId]);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(
    () =>
      subscribe((event) => {
        if (
          (event.type === "attempt.queued" ||
            event.type === "attempt.updated") &&
          event.attempt.work_item_id === itemId
        ) {
          void load();
        }
      }),
    [itemId, load, subscribe],
  );

  const active = detail?.attempts.some((attempt) => isActive(attempt)) ?? false;
  const gateAttempt = linkedGateAttempt;
  const gate = gateForAttemptStage(gateAttempt?.stage ?? "");
  const movableStages = detail?.decision
    ? stages.filter((stage) => !stage.auto_start)
    : stages;

  const save = async (event: FormEvent) => {
    event.preventDefault();
    setError(null);
    try {
      await updateWorkItem(projectId, itemId, {
        title: title.trim(),
        description,
        priority,
        labels: labels
          .split(",")
          .map((value) => value.trim())
          .filter(Boolean),
        assignee: assignee.trim() || null,
      });
      setEditing(false);
      await load();
      onChanged();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "failed to save");
    }
  };

  const move = async () => {
    if (
      detail?.decision &&
      stages.find((stage) => stage.id === stageId)?.auto_start
    ) {
      setError("Decision cards cannot be moved into auto-start stages.");
      return;
    }
    setError(null);
    try {
      await moveWorkItem(
        projectId,
        itemId,
        stageId,
        Math.max(0, Number(position)),
      );
      await load();
      onChanged();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "failed to move");
    }
  };

  const start = async () => {
    setError(null);
    try {
      await startWorkItem(projectId, itemId);
      await load();
      onChanged();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "failed to start");
    }
  };

  const remove = async () => {
    if (!window.confirm("Delete this card?")) return;
    setError(null);
    try {
      await deleteWorkItem(projectId, itemId);
      onChanged();
      onClose();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "failed to delete");
    }
  };

  return (
    <aside className="card-panel" aria-label="Card detail">
      <header className="panel-head">
        <h3>{detail?.title ?? "Card"}</h3>
        <button type="button" className="ghost" onClick={onClose}>
          close
        </button>
      </header>

      {error ? <p className="banner small">{error}</p> : null}

      {!detail ? (
        <p className="muted">Loading…</p>
      ) : (
        <>
          {editing ? (
            <form className="card-form" onSubmit={save}>
              <label className="field">
                title
                <input
                  value={title}
                  onChange={(event) => setTitle(event.target.value)}
                />
              </label>
              <label className="field">
                description
                <textarea
                  rows={4}
                  value={description}
                  onChange={(event) => setDescription(event.target.value)}
                />
              </label>
              <label className="field">
                priority
                <select
                  value={priority}
                  onChange={(event) =>
                    setPriority(event.target.value as Priority)
                  }
                >
                  {PRIORITIES.map((value) => (
                    <option key={value} value={value}>
                      {value}
                    </option>
                  ))}
                </select>
              </label>
              <label className="field">
                labels (comma separated)
                <input
                  value={labels}
                  onChange={(event) => setLabels(event.target.value)}
                />
              </label>
              <label className="field">
                assignee
                <input
                  value={assignee}
                  onChange={(event) => setAssignee(event.target.value)}
                />
              </label>
              <div className="settings-actions">
                <button type="submit">save</button>
                <button
                  type="button"
                  className="ghost"
                  onClick={() => setEditing(false)}
                >
                  cancel
                </button>
              </div>
            </form>
          ) : (
            <>
              <p className={detail.description ? "" : "muted"}>
                {detail.description || "No description."}
              </p>
              <dl className="meta">
                <dt>priority</dt>
                <dd>{detail.priority}</dd>
                <dt>labels</dt>
                <dd>{detail.labels.join(", ") || "—"}</dd>
                <dt>assignee</dt>
                <dd>{detail.assignee ?? "unassigned"}</dd>
                <dt>retries</dt>
                <dd>{detail.retry_count}</dd>
              </dl>
              <div className="settings-actions">
                <button type="button" onClick={() => setEditing(true)}>
                  edit
                </button>
                {!detail.decision ? (
                  <button
                    type="button"
                    onClick={() => void start()}
                    disabled={active}
                  >
                    start
                  </button>
                ) : (
                  <span className="muted">
                    Decision cards cannot be started.
                  </span>
                )}
              </div>
              {detail.decision ? (
                <section
                  className="decision-summary"
                  aria-label="Decision details"
                >
                  <h4>
                    {detail.decision.kind} · {detail.decision.blocking}
                  </h4>
                  <p>{detail.decision.question}</p>
                  {gate && gateAttempt ? (
                    <GateDecisionControls
                      orgId={orgId}
                      decisionId={itemId}
                      gate={gate}
                      attemptId={gateAttempt.id}
                      attemptStage={gateAttempt.stage}
                      audience={detail.decision.audience}
                      role={role}
                      disabled={detail.decision.answer_state !== "open"}
                      onAnswered={async () => {
                        await load();
                        onChanged();
                      }}
                    />
                  ) : null}
                  <p>
                    Audience: {detail.decision.audience} · Answer:{" "}
                    {detail.decision.answer_state}
                  </p>
                  {detail.decision.default_applied ? (
                    <p>Default applied: {detail.decision.default_applied}</p>
                  ) : null}
                  {detail.decision.options.length ? (
                    <p>
                      Options:{" "}
                      {detail.decision.options
                        .map((option) => option.label)
                        .join(", ")}
                    </p>
                  ) : null}
                  {onOpenDecision ? (
                    <button
                      type="button"
                      className="ghost"
                      onClick={() => onOpenDecision(itemId)}
                    >
                      Open in Decision Inbox
                    </button>
                  ) : null}
                </section>
              ) : null}
              <div className="move-row">
                <select
                  value={stageId}
                  onChange={(event) => setStageId(event.target.value)}
                  aria-label="Move to stage"
                >
                  {movableStages.map((stage) => (
                    <option key={stage.id} value={stage.id}>
                      {stage.name}
                    </option>
                  ))}
                </select>
                <input
                  type="number"
                  min={0}
                  value={position}
                  onChange={(event) => setPosition(event.target.value)}
                  aria-label="Position"
                />
                <button
                  type="button"
                  className="ghost"
                  onClick={() => void move()}
                  disabled={Boolean(
                    detail.decision && movableStages.length === 0,
                  )}
                >
                  move
                </button>
              </div>
              <button
                type="button"
                className="danger"
                onClick={() => void remove()}
                disabled={active}
              >
                delete
              </button>
            </>
          )}

          <h4>Attempts</h4>
          {detail.attempts.length === 0 ? (
            <p className="muted">No attempts yet.</p>
          ) : (
            <AttemptList
              attempts={detail.attempts}
              detailHref={(attempt) =>
                `/projects/${slug}/attempts/${attempt.id}`
              }
            />
          )}
        </>
      )}
    </aside>
  );
}
