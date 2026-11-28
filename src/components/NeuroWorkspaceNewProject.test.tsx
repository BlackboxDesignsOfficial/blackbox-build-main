// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const fsNewProject = vi.hoisted(() =>
  vi.fn(async (name: string) => {
    if (name.includes("?")) throw new Error("A project name cannot contain '?'.");
    return `C:/Users/dev/Documents/Blackbox Code Projects/${name.trim()}`;
  }),
);
vi.mock("@/lib/api/neuroFs", async (orig) => ({ ...(await orig<typeof import("@/lib/api/neuroFs")>()), fsNewProject }));

import { NeuroWorkspacePane } from "./NeuroWorkspace";
import { Dock } from "./NeuroWorkspaceTools";
import { getNeuroWorkspace, resetNeuroWorkspace, setNeuroWorkspaceTab } from "@/lib/neuroWorkspaceStore";

afterEach(() => {
  act(() => resetNeuroWorkspace());
  cleanup();
  fsNewProject.mockClear();
});

describe("Coding Agent header", () => {
  it("has New Project and no Open file button", () => {
    render(<NeuroWorkspacePane cliProject={null} />);
    expect(screen.getByRole("button", { name: "New Project" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Open file" })).toBeNull();
  });

  it("New Project names an empty folder in Documents › Blackbox Code Projects and opens it", async () => {
    render(<NeuroWorkspacePane cliProject={null} />);
    fireEvent.click(screen.getByRole("button", { name: "New Project" }));
    expect(screen.getByText("Saved in Documents › Blackbox Code Projects")).toBeTruthy();
    const create = screen.getByRole("button", { name: "Create" }) as HTMLButtonElement;
    expect(create.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("Project name"), { target: { value: "Space Shooter" } });
    await act(async () => {
      fireEvent.click(create);
    });
    expect(fsNewProject).toHaveBeenCalledWith("Space Shooter");
    const path = "C:/Users/dev/Documents/Blackbox Code Projects/Space Shooter";
    expect(getNeuroWorkspace().folders).toContain(path);
    expect(getNeuroWorkspace().root).toBe(path);
    expect(screen.queryByLabelText("Project name")).toBeNull();
    expect(screen.getByRole("status").textContent).toContain("Created Space Shooter");
  });

  it("keeps the form open with the reason when a name is not usable", async () => {
    render(<NeuroWorkspacePane cliProject={null} />);
    fireEvent.click(screen.getByRole("button", { name: "New Project" }));
    fireEvent.change(screen.getByLabelText("Project name"), { target: { value: "what?" } });
    await act(async () => {
      fireEvent.keyDown(screen.getByLabelText("Project name"), { key: "Enter" });
    });
    expect(screen.getByText("A project name cannot contain '?'.")).toBeTruthy();
    expect(getNeuroWorkspace().folders).toEqual([]);
    fireEvent.keyDown(screen.getByLabelText("Project name"), { key: "Escape" });
    expect(screen.queryByLabelText("Project name")).toBeNull();
  });
});

describe("Tools without a project", () => {
  it("lists every tool; Check and Graph say they need a project, the others open", () => {
    render(<Dock root="" />);
    const check = screen.getByRole("tab", { name: "Check" });
    expect(check.className).toContain("is-dim");
    expect(screen.getByText(/Check runs the five checks on a project's files\./)).toBeTruthy();
    expect(screen.getByRole("tab", { name: "Memory" }).className).not.toContain("is-dim");
    act(() => setNeuroWorkspaceTab("packs"));
    expect(screen.queryByText(/needs a project|Check runs the five checks/)).toBeNull();
    act(() => setNeuroWorkspaceTab("overview"));
    expect(screen.getByText(/No project open: memory and training sets\./)).toBeTruthy();
    expect(screen.queryByText("Files indexed")).toBeNull();
    expect(screen.getByText("Training sets", { selector: ".nw-card__label" })).toBeTruthy();
  });
});
