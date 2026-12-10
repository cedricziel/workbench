import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { StageTimeline, StatusBadge, stageLabel, stageRole } from "./AttemptViews";

describe("StatusBadge", () => {
  it.each([
    ["queued", "queued"],
    ["specifying", "running"],
    ["generating", "running"],
    ["building", "running"],
    ["deploying", "running"],
    ["deployed", "deployed"],
    ["failed", "failed"],
    ["cancelled", "queued"],
  ])("renders %s with the %s role", (stage, role) => {
    render(<StatusBadge stage={stage} />);
    const badge = screen.getByText(stage);
    expect(badge).toHaveClass("badge", role);
    expect(stageRole(stage)).toBe(role);
  });

  it("falls back to the queued colours for a stage it does not know", () => {
    render(<StatusBadge stage="paused" />);
    expect(screen.getByText("paused")).toHaveClass("badge", "queued");
  });

  it.each([
    ["awaiting_spec", "Waiting for spec review"],
    ["awaiting_preview", "Waiting for preview review"],
    ["awaiting_operator_review", "Waiting for operator review"],
    ["awaiting_promote", "Waiting for promotion"],
  ])("labels %s as %s", (stage, label) => {
    render(<StatusBadge stage={stage} />);
    expect(screen.getByText(label)).toBeInTheDocument();
    expect(stageLabel(stage)).toBe(label);
  });

  it("keeps a waiting stage current in the attempt timeline", () => {
    render(<StageTimeline stage="awaiting_preview" />);

    expect(screen.getByText("Waiting for preview review").closest("li")).toHaveAttribute(
      "aria-current",
      "step",
    );
    expect(screen.queryByText("failed")).not.toBeInTheDocument();
  });
});
