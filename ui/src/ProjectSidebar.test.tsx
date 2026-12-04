import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { ProjectSidebar } from "./ProjectSidebar";
import type { Project } from "./projects";

const existing: Project = {
  id: "p1",
  slug: "coffee-shop",
  name: "Coffee Shop",
  url: "/apps/projects/coffee-shop/",
  repository_url: "file:///repos/coffee-shop.git",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  deleted_at: null,
};

function Harness({
  onCreate,
}: {
  onCreate: (name: string) => Promise<string | null>;
}) {
  const [projects, setProjects] = useState<Project[]>([existing]);
  return (
    <ProjectSidebar
      projects={projects}
      activeId=""
      busy={false}
      error={null}
      onSelect={() => {}}
      onCreate={async (name) => {
        const failure = await onCreate(name);
        if (failure === null) {
          setProjects((current) => [
            ...current,
            { ...existing, id: "p2", name, slug: "new" },
          ]);
        }
        return failure;
      }}
      onRename={async () => {}}
      onDelete={async () => {}}
      onDismissError={() => {}}
    />
  );
}

const input = () => screen.getByLabelText("New project name");
const helper = () => document.getElementById("create-project-help");
const create = () => screen.getByRole("button", { name: "create" });

describe("ProjectSidebar create form", () => {
  it("explains the disabled create under the field for an empty or blank name", () => {
    render(<Harness onCreate={async () => null} />);
    expect(create()).toBeDisabled();
    expect(helper()).toHaveTextContent("Enter a name to create the project.");
    expect(input()).toHaveAttribute("aria-describedby", "create-project-help");
    expect(input()).not.toHaveAttribute("aria-invalid");

    fireEvent.change(input(), { target: { value: "   " } });
    expect(create()).toBeDisabled();
    expect(helper()).toHaveTextContent("Enter a name to create the project.");
  });

  it("does not submit an empty name even on form submit", () => {
    const onCreate = vi.fn().mockResolvedValue(null);
    render(<Harness onCreate={onCreate} />);
    fireEvent.submit(input().closest("form")!);
    expect(onCreate).not.toHaveBeenCalled();
  });

  it("enables create once the name is non-empty and shows the slug and URL as typed", () => {
    render(<Harness onCreate={async () => null} />);
    fireEvent.change(input(), { target: { value: "Coffee" } });
    expect(create()).toBeEnabled();
    expect(helper()).toHaveTextContent(
      "slug: coffee — the app will live at /apps/projects/coffee/",
    );

    fireEvent.change(input(), { target: { value: "Tea Shop!" } });
    expect(helper()?.textContent).toBe(
      "slug: tea-shop — the app will live at /apps/projects/tea-shop/",
    );
  });

  it("previews the suffixed slug when the name's slug is taken, without an error state", () => {
    render(<Harness onCreate={async () => null} />);
    fireEvent.change(input(), { target: { value: "Coffee Shop" } });
    expect(helper()?.textContent).toBe(
      "slug: coffee-shop-2 (coffee-shop is taken) — the app will live at /apps/projects/coffee-shop-2/",
    );
    expect(helper()).not.toHaveClass("invalid");
    expect(helper()).not.toHaveAttribute("role");
    expect(input()).not.toHaveAttribute("aria-invalid");
    expect(create()).toBeEnabled();

    fireEvent.change(input(), { target: { value: "Tea Shop" } });
    expect(helper()?.textContent).toBe(
      "slug: tea-shop — the app will live at /apps/projects/tea-shop/",
    );
  });

  it("previews the default slug for a name with no letters or digits", () => {
    render(<Harness onCreate={async () => null} />);
    fireEvent.change(input(), { target: { value: "!!!" } });
    expect(create()).toBeEnabled();
    expect(helper()?.textContent).toBe(
      "slug: project — the app will live at /apps/projects/project/",
    );
  });

  it("clears the draft after a successful create", async () => {
    const onCreate = vi.fn().mockResolvedValue(null);
    render(<Harness onCreate={onCreate} />);
    fireEvent.change(input(), { target: { value: " Bakery " } });
    fireEvent.click(create());
    await waitFor(() => expect(input()).toHaveValue(""));
    expect(onCreate).toHaveBeenCalledWith(" Bakery ");
    expect(screen.getAllByText("Bakery").length).toBeGreaterThan(0);
  });

  it("shows a rejected create inline, keeps the draft and adds no row", async () => {
    const onCreate = vi
      .fn()
      .mockResolvedValue("project name must not be empty");
    render(<Harness onCreate={onCreate} />);
    fireEvent.change(input(), { target: { value: "Bakery" } });
    fireEvent.click(create());

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("project name must not be empty");
    expect(alert).toBe(helper());
    expect(create()).toBeEnabled();
    expect(input()).toHaveValue("Bakery");
    expect(input()).toHaveAttribute("aria-invalid", "true");
    expect(screen.queryByText("Bakery", { selector: ".project-name" })).toBeNull();
    expect(screen.getByText("1")).toBeInTheDocument();

    fireEvent.change(input(), { target: { value: "Bakery 2" } });
    expect(screen.queryByRole("alert")).toBeNull();
    expect(input()).not.toHaveAttribute("aria-invalid");
  });
});
