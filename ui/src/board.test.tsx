import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Board, BoardItem } from "./board";
import { BoardPage } from "./BoardPage";
import { LiveStateContext, type LiveContextValue } from "./live";
import { ShellContext } from "./shell";
import type { Project } from "./projects";

vi.mock("./board", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./board")>();
  return { ...actual, getBoard: vi.fn(), getWorkItem: vi.fn() };
});

import { getBoard, getWorkItem } from "./board";

const project: Project = {
  id: "project-1",
  slug: "coffee-shop",
  name: "Coffee Shop",
  url: "/apps/projects/coffee-shop/",
  repository_url: "file:///repos/coffee-shop.git",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  deleted_at: null,
};

const board: Board = {
  project_id: project.id,
  stages: [
    {
      id: "backlog",
      project_id: project.id,
      name: "Backlog",
      position: 0,
      auto_start: false,
      on_success_stage_id: null,
      max_retries: 3,
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
      items: [
        {
          id: "item-1",
          project_id: project.id,
          board_stage_id: "backlog",
          title: "Write docs",
          description: "",
          priority: "normal",
          labels: ["ops"],
          assignee: "cedric",
          position: 0,
          retry_count: 0,
          created_at: "2026-01-01T00:00:00Z",
          updated_at: "2026-01-01T00:00:00Z",
          latest_attempt: null,
        },
      ],
    },
    {
      id: "progress",
      project_id: project.id,
      name: "In progress",
      position: 1,
      auto_start: true,
      on_success_stage_id: "done",
      max_retries: 3,
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
      items: [],
    },
    {
      id: "done",
      project_id: project.id,
      name: "Done",
      position: 2,
      auto_start: false,
      on_success_stage_id: null,
      max_retries: 3,
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
      items: [],
    },
  ],
};

function liveValue(): LiveContextValue {
  return {
    projects: [project],
    attempts: {},
    deleted: new Set(),
    loaded: true,
    error: null,
    connected: true,
    refreshProjects: async () => {},
    rememberProject: () => {},
    clearError: () => {},
    subscribe: () => () => {},
  };
}

function renderBoard() {
  return render(
    <ShellContext.Provider
      value={{
        projectId: project.id,
        projects: [project],
        selectProject: vi.fn(),
      }}
    >
      <LiveStateContext.Provider value={liveValue()}>
        <BoardPage />
      </LiveStateContext.Provider>
    </ShellContext.Provider>,
  );
}

describe("BoardPage", () => {
  beforeEach(() => {
    vi.mocked(getBoard).mockResolvedValue(board);
    vi.mocked(getWorkItem).mockResolvedValue({
      ...board.stages[0].items[0],
      attempts: [],
    });
  });

  it("renders stages in order with their cards", async () => {
    renderBoard();
    expect(await screen.findByText("Backlog")).toBeInTheDocument();
    expect(screen.getByText("In progress")).toBeInTheDocument();
    expect(screen.getByText("Done")).toBeInTheDocument();
    expect(screen.getByText("Write docs")).toBeInTheDocument();
    expect(screen.getByText("ops")).toBeInTheDocument();
  });

  it("opens the card side panel", async () => {
    renderBoard();
    fireEvent.click(await screen.findByText("Write docs"));
    expect(await screen.findByText("Attempts")).toBeInTheDocument();
    expect(screen.getByText("No attempts yet.")).toBeInTheDocument();
  });

  it("keeps decision cards out of auto-start moves", async () => {
    const decisionCard: BoardItem = {
      ...board.stages[0].items[0],
      id: "decision-1",
      title: "Choose a sign-in method",
      decision: {
        kind: "direction",
        question: "Choose a sign-in method",
        options: [],
        default_applied: null,
        blocking: "blocks-work",
        audience: "member",
        answer_state: "open",
        answer: null,
        answered_by: null,
        answered_at: null,
        dedupe_key: "decision-key",
        previous_decision_id: null,
      },
    };
    vi.mocked(getBoard).mockResolvedValueOnce({
      ...board,
      stages: board.stages.map((stage, index) =>
        index === 0 ? { ...stage, items: [decisionCard] } : stage,
      ),
    });
    vi.mocked(getWorkItem).mockResolvedValueOnce({
      ...decisionCard,
      attempts: [],
    });
    renderBoard();
    const card = await screen.findByText("Choose a sign-in method");
    expect(card.closest("article")).toHaveAttribute("draggable", "false");
    fireEvent.click(card);
    const stagePicker = await screen.findByRole("combobox", {
      name: "Move to stage",
    });
    expect(stagePicker.querySelector("option[value='progress']")).toBeNull();
  });

  it("filters cards by label", async () => {
    renderBoard();
    await screen.findByText("Write docs");
    fireEvent.change(screen.getByLabelText("Filter by label"), {
      target: { value: "nothing" },
    });
    expect(screen.queryByText("Write docs")).not.toBeInTheDocument();
    expect(screen.getByText("Backlog")).toBeInTheDocument();
  });

  it("marks decision cards and does not offer a start action", async () => {
    const decisionBoard = structuredClone(board);
    decisionBoard.stages[0].items.push({
      ...board.stages[0].items[0],
      id: "decision-1",
      title: "Pick a login method",
      decision: {
        kind: "direction",
        question: "Pick a login method",
        options: [{ value: "email", label: "Email" }],
        default_applied: null,
        blocking: "blocks-work",
        audience: "member",
        answer_state: "open",
        answer: null,
        answered_by: null,
        answered_at: null,
        dedupe_key: "key",
        previous_decision_id: null,
      },
    });
    vi.mocked(getBoard).mockResolvedValue(decisionBoard);
    vi.mocked(getWorkItem).mockImplementation(async (_projectId, itemId) => ({
      ...(itemId === "decision-1"
        ? decisionBoard.stages[0].items[1]
        : decisionBoard.stages[0].items[0]),
      attempts: [],
    }));
    renderBoard();
    expect(await screen.findByText("Decision · direction")).toBeInTheDocument();
    fireEvent.click(screen.getByText("Pick a login method"));
    expect(
      await screen.findByText("Decision cards cannot be started."),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "start" }),
    ).not.toBeInTheDocument();
  });

  it("connects a gate card to its waiting attempt on another work item", async () => {
    const decisionCard: BoardItem = {
      ...board.stages[0].items[0],
      id: "decision-1",
      title: "Preview candidate",
      decision: {
        kind: "direction",
        question: "Can we review this candidate?",
        options: [
          { value: "proceed", label: "Proceed" },
          { value: "stop", label: "Stop" },
        ],
        default_applied: null,
        blocking: "blocks-release",
        audience: "member",
        answer_state: "open",
        answer: null,
        answered_by: null,
        answered_at: null,
        dedupe_key: "gate-decision",
        previous_decision_id: null,
      },
    };
    const waitingCard: BoardItem = {
      ...board.stages[0].items[0],
      id: "work-1",
      title: "Build candidate",
      latest_attempt: {
        id: "attempt-1",
        project_id: project.id,
        prompt: "Build candidate",
        stage: "awaiting_preview",
        logs: [],
        deployment: null,
        work_item_id: "work-1",
        gate_decision_id: "decision-1",
        discovery_revision: 0,
      },
    };
    const gateBoard: Board = {
      ...board,
      stages: board.stages.map((stage, index) =>
        index === 0 ? { ...stage, items: [decisionCard, waitingCard] } : stage,
      ),
    };
    vi.mocked(getBoard).mockResolvedValueOnce(gateBoard);
    vi.mocked(getWorkItem).mockImplementation(async (_projectId, itemId) => ({
      ...(itemId === decisionCard.id ? decisionCard : waitingCard),
      attempts: itemId === decisionCard.id ? [] : [waitingCard.latest_attempt!],
    }));
    const onOpenDecision = vi.fn();
    render(
      <ShellContext.Provider
        value={{ projectId: project.id, projects: [project], selectProject: vi.fn() }}
      >
        <LiveStateContext.Provider value={liveValue()}>
          <BoardPage role="admin" onOpenDecision={onOpenDecision} />
        </LiveStateContext.Provider>
      </ShellContext.Provider>,
    );

    expect(await screen.findByText(/preview gate · Attempt attempt-1/)).toBeInTheDocument();
    fireEvent.click(screen.getByText("Preview candidate"));
    expect(await screen.findByText("Audience: member")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Proceed" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Open gate decision" }));
    expect(onOpenDecision).toHaveBeenCalledWith("decision-1");
  });
});
