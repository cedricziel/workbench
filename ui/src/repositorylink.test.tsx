import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { RepositoryLink, isWebUrl } from "./repositorylink";

describe("RepositoryLink", () => {
  it("links an absolute https URL", () => {
    render(
      <RepositoryLink reference="https://code.example.test/acme/shop.git" />,
    );
    const link = screen.getByRole("link", { name: "repository" });
    expect(link).toHaveAttribute(
      "href",
      "https://code.example.test/acme/shop.git",
    );
  });

  it("renders the same label as plain text for a host-free reference", () => {
    render(<RepositoryLink reference="acme/shop" />);
    expect(screen.getByText("repository")).toBeInTheDocument();
    expect(screen.queryByRole("link")).not.toBeInTheDocument();
  });

  it("never links a file URL or a relative path", () => {
    for (const reference of ["file:///data/repos/shop.git", "/acme/shop.git"]) {
      expect(isWebUrl(reference)).toBe(false);
    }
    expect(isWebUrl("http://code.example.test/acme/shop.git")).toBe(true);
  });
});
