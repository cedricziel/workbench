import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { StatusBadge, stageRole } from "./AttemptViews";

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
});
