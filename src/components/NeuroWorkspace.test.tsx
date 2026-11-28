// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { PermissionPayload } from "@/lib/session/types";
import { NeuroWorkspaceNavButton, NeuroWorkspacePane } from "./NeuroWorkspace";
import {
  activateTab,
  addFolder,
  closeTab,
  focusNeuroWorkspace,
  getNeuroWorkspace,
  handToChat,
  hidePath,
  isHidden,
  joinPath,
  openFile,
  openPath,
  ownerFolder,
  removeFolder,
  renameTabs,
  resetNeuroWorkspace,
  setDirty,
  setWorkspaceRoot,
  tabPath,
  unhidePath,
} from "@/lib/neuroWorkspaceStore";
import { getNeuroChat, insertIntoNeuroChat, newNeuroChat, permissionChoices, resetNeuroChat } from "@/lib/neuroChat";

afterEach(() => {
  act(() => {
    resetNeuroWorkspace();
    resetNeuroChat();
  });
  cleanup();
});

describe("Neurosymbolic pane", () => {
  it("the sidebar entry navigates like any pane and lights up when active", () => {
    const seen: string[] = [];
    const on = () => seen.push("neuro");
    window.addEventListener("bb:navigate-neuro", on);
    const { rerender } = render(<NeuroWorkspaceNavButton active={false} />);
    fireEvent.click(screen.getByTestId("nav-neuro-workspace"));
    expect(seen).toEqual(["neuro"]);
    expect(screen.getByTestId("nav-neuro-workspace").className).not.toContain("nav-item--active");
    rerender(<NeuroWorkspaceNavButton active />);
    expect(screen.getByTestId("nav-neuro-workspace").className).toContain("nav-item--active");
    window.removeEventListener("bb:navigate-neuro", on);
  });

  it("is open while mounted and seeds its first folder from the current project", () => {
    const { unmount } = render(<NeuroWorkspacePane cliProject="C:/proj/demo" />);
    expect(screen.getByLabelText("Coding Agent")).toBeTruthy();
    expect(getNeuroWorkspace().open).toBe(true);
    expect(getNeuroWorkspace().folders).toEqual(["C:/proj/demo"]);
    expect(getNeuroWorkspace().root).toBe("C:/proj/demo");
    expect(screen.getByText("The workspace runs in the desktop app.")).toBeTruthy();
    unmount();
    expect(getNeuroWorkspace().open).toBe(false);
  });
});

describe("workspace store", () => {
  it("opens, refocuses, reveals and closes file tabs", () => {
    setWorkspaceRoot("C:/proj/demo");
    openFile({ rel: "src/a.ts" });
    openFile({ rel: "src\\b.rs", line: 10, end: 14 });
    focusNeuroWorkspace({ path: "src/a.ts", line: 3 });
    const s = getNeuroWorkspace();
    expect(s.tabs.map((t) => t.rel)).toEqual(["src/a.ts", "src/b.rs"]);
    expect(s.active).toBe(0);
    expect(s.reveal).toMatchObject({ line: 3, end: 3 });
    activateTab(1);
    expect(getNeuroWorkspace().active).toBe(1);
    closeTab(0);
    expect(getNeuroWorkspace().tabs.map((t) => t.rel)).toEqual(["src/b.rs"]);
  });

  it("hands text to the workspace's own CLI chat, never the regular composer", () => {
    const own: string[] = [];
    const regular: string[] = [];
    const onOwn = (e: Event) => own.push((e as CustomEvent<{ text: string }>).detail.text);
    const onRegular = () => regular.push("x");
    window.addEventListener("bb:neuro-chat-insert", onOwn);
    window.addEventListener("bb:composer-insert", onRegular);
    handToChat("About C:\\a.ts lines 3-9: ");
    handToChat("   ");
    window.removeEventListener("bb:neuro-chat-insert", onOwn);
    window.removeEventListener("bb:composer-insert", onRegular);
    expect(own).toEqual(["About C:\\a.ts lines 3-9: "]);
    expect(regular).toEqual([]);
  });
});

describe("workspace folders and files on this PC", () => {
  it("adds, remembers and removes folders without duplicates", () => {
    addFolder("C:\\Users\\me\\proj");
    addFolder("c:/users/me/proj/");
    expect(getNeuroWorkspace().folders).toEqual(["C:\\Users\\me\\proj"]);
    expect(JSON.parse(localStorage.getItem("blackbox-build.ws-folders") ?? "[]")).toEqual(["C:\\Users\\me\\proj"]);
    removeFolder("C:\\Users\\me\\proj");
    expect(getNeuroWorkspace().folders).toEqual([]);
  });

  it("opens any file relative to its workspace folder, or from its own folder", () => {
    addFolder("C:\\work\\app");
    openPath("C:\\work\\app\\src\\main.rs", 12);
    openPath("D:\\notes\\todo.md");
    const s = getNeuroWorkspace();
    expect(s.tabs[0]).toEqual({ root: "C:\\work\\app", rel: "src/main.rs" });
    expect(s.tabs[1]).toEqual({ root: "D:\\notes", rel: "todo.md" });
    expect(tabPath(s.tabs[0]!)).toBe("C:\\work\\app\\src\\main.rs");
    expect(ownerFolder("c:/work/app/src/x.ts")).toBe("C:\\work\\app");
    expect(joinPath("C:\\work\\app", "src/lib/a.ts")).toBe("C:\\work\\app\\src\\lib\\a.ts");
  });

  it("follows renames and tracks unsaved buffers", () => {
    addFolder("C:\\work\\app");
    openPath("C:\\work\\app\\src\\old.ts");
    setDirty("C:\\work\\app\\src\\old.ts", true);
    expect(getNeuroWorkspace().dirty).toEqual(["C:\\work\\app\\src\\old.ts"]);
    renameTabs("C:\\work\\app\\src\\old.ts", "C:\\work\\app\\src\\new.ts");
    expect(getNeuroWorkspace().tabs[0]?.rel).toBe("src/new.ts");
  });

  it("removes files from the workspace without touching them on disk, and restores them", () => {
    hidePath("C:\\work\\app\\notes.txt");
    hidePath("c:/work/app/notes.txt");
    expect(getNeuroWorkspace().hidden).toEqual(["C:\\work\\app\\notes.txt"]);
    expect(isHidden("C:/WORK/app/notes.txt")).toBe(true);
    expect(JSON.parse(localStorage.getItem("blackbox-build.ws-hidden") ?? "[]")).toEqual(["C:\\work\\app\\notes.txt"]);
    unhidePath("C:\\work\\app\\notes.txt");
    expect(getNeuroWorkspace().hidden).toEqual([]);
  });
});

describe("workspace chat engine", () => {
  it("maps CLI permission options onto the host's decisions", () => {
    const p = {
      rpcId: 7,
      sessionId: "s",
      toolCallId: "t",
      toolName: "edit",
      title: "Edit a.ts",
      preview: "",
      scopeKey: "k",
      options: [
        { optionId: "a1", name: "Allow once", kind: "allow_once" },
        { optionId: "a2", name: "Always allow", kind: "allow_always" },
        { optionId: "r1", name: "Reject", kind: "reject_once" },
      ],
    } as PermissionPayload;
    expect(permissionChoices(p).map((c) => [c.optionId, c.decision])).toEqual([
      ["a1", "allow_once"],
      ["a2", "allow_session"],
      ["r1", "deny"],
    ]);
    expect(permissionChoices({ ...p, options: null }).map((c) => c.decision)).toEqual(["allow_once", "deny"]);
  });

  it("collects hand-offs in its own draft and starts fresh on demand", () => {
    insertIntoNeuroChat("About a.ts: ");
    insertIntoNeuroChat("and the plan");
    expect(getNeuroChat().draft).toBe("About a.ts:\n\nand the plan");
    newNeuroChat();
    expect(getNeuroChat().sessionId).toBeNull();
    expect(getNeuroChat().items).toEqual([]);
  });
});

describe("Blackbox Code chat controls", () => {
  it("switches model and keeps the reasoning level valid for it", async () => {
    const { setNeuroChatModel, setNeuroChatEffort, effortChoices, currentModel } = await import("@/lib/neuroChat");
    const first = getNeuroChat().models[0]!;
    await setNeuroChatModel(first.id);
    expect(currentModel()?.id).toBe(first.id);
    const efforts = effortChoices();
    expect(efforts.length).toBeGreaterThan(0);
    await setNeuroChatEffort(efforts[0]!.id);
    expect(getNeuroChat().effort).toBe(efforts[0]!.id);
    expect(localStorage.getItem("blackbox-build.code-model")).toBe(first.id);
  });

  it("collects attached files without duplicates and toggles skills", async () => {
    const { addNeuroChatFiles, removeNeuroChatFile, toggleNeuroChatSkill } = await import("@/lib/neuroChat");
    addNeuroChatFiles(["C:\\work\\a.ts", "c:\\work\\A.ts", "C:\\work\\b.png"]);
    expect(getNeuroChat().files.map((f) => f.name)).toEqual(["a.ts", "b.png"]);
    removeNeuroChatFile("C:\\work\\b.png");
    expect(getNeuroChat().files.map((f) => f.name)).toEqual(["a.ts"]);
    toggleNeuroChatSkill("review");
    toggleNeuroChatSkill("tests");
    toggleNeuroChatSkill("review");
    expect(getNeuroChat().skills).toEqual(["tests"]);
  });
});

describe("Blackbox Build defaults", () => {
  it("starts the Colour setting on the RGB cycle, once, keeping chosen colours", async () => {
    const { applyBrandAccentOnce } = await import("@/lib/brand");
    const { DEFAULT_ACCENT, loadAccentPrefs } = await import("@/lib/accentColors");
    expect(DEFAULT_ACCENT.mode).toBe("rgb");
    localStorage.removeItem("blackbox-build.accent-defaults.v1");
    localStorage.setItem("blackbox-build.accent.v1", JSON.stringify({ mode: "skin", primary: "#123456" }));
    expect(applyBrandAccentOnce(localStorage)).toBe(true);
    expect(loadAccentPrefs(localStorage)).toMatchObject({ mode: "rgb", primary: "#123456" });
    localStorage.setItem("blackbox-build.accent.v1", JSON.stringify({ mode: "preset" }));
    expect(applyBrandAccentOnce(localStorage)).toBe(false);
    expect(loadAccentPrefs(localStorage).mode).toBe("preset");
  });

  it("only treats the rebrand's auto-installed wallpaper as removable", async () => {
    const { isAutoBrandWallpaper } = await import("@/lib/brand");
    localStorage.removeItem("blackbox-build.default-wallpaper.v1");
    expect(isAutoBrandWallpaper(localStorage)).toBe(false);
    localStorage.setItem("blackbox-build.default-wallpaper.v1", "existing");
    expect(isAutoBrandWallpaper(localStorage)).toBe(false);
  });
});

describe("Blackbox Code access level", () => {
  it("keeps the chosen access level", async () => {
    const { getNeuroChat: chat, newNeuroChat, setNeuroChatPolicy } = await import("@/lib/neuroChat");
    newNeuroChat();
    await setNeuroChatPolicy("accept_edits");
    expect(chat().policy).toBe("accept_edits");
  });
});

describe("Blackbox Code autopilot", () => {
  const run = { task: "build it", turns: 0, idle: 0, status: "running" as const, next: null };

  it("stops when the model says done and verify is clean", async () => {
    const { nextAutopilotStep } = await import("@/lib/neuroChat");
    const step = nextAutopilotStep({ text: "All set.\nNEURO-DONE", edits: 3, failing: [], reason: "end_turn", run });
    expect(step.action).toBe("done");
    expect(step.note).toBe("✓ Done.");
  });

  it("continues with the next step, and fixes verify first even after a premature done", async () => {
    const { nextAutopilotStep } = await import("@/lib/neuroChat");
    const next = nextAutopilotStep({ text: "Shell done.\nNEURO-NEXT: add the window manager", edits: 2, failing: [], reason: "end_turn", run });
    expect(next.action).toBe("continue");
    expect(next.prompt).toBe("Continue the task. Next step: add the window manager");
    const doneLeft = nextAutopilotStep({ text: "NEURO-DONE", edits: 1, failing: [{ path: "os/app.js" }], reason: "end_turn", run });
    expect(doneLeft.action).toBe("done");
    expect(doneLeft.note).toContain("Verify still reports problems in os/app.js");
    const fix = nextAutopilotStep({ text: "NEURO-NEXT: wire the dock", edits: 1, failing: [{ path: "os/app.js" }], reason: "end_turn", run });
    expect(fix.action).toBe("continue");
    expect(fix.prompt).toContain("First fix what verify reported in os/app.js.");
  });

  it("pauses on Stop and on two idle turns, with no turn limit", async () => {
    const { nextAutopilotStep } = await import("@/lib/neuroChat");
    expect(nextAutopilotStep({ text: "", edits: 0, failing: [], reason: "cancelled", run }).action).toBe("stop");
    const idle1 = nextAutopilotStep({ text: "thinking out loud", edits: 0, failing: [], reason: "end_turn", run });
    expect(idle1.action).toBe("continue");
    expect(idle1.idle).toBe(1);
    const idle2 = nextAutopilotStep({ text: "still nothing", edits: 0, failing: [], reason: "end_turn", run: { ...run, idle: 1 } });
    expect(idle2.action).toBe("stop");
    // Not done means keep going, however many turns it has taken.
    const long = nextAutopilotStep({ text: "NEURO-NEXT: more", edits: 1, failing: [], reason: "end_turn", run: { ...run, turns: 200 } });
    expect(long.action).toBe("continue");
    expect(long.note).toBe("next: more");
  });
});

describe("Blackbox Code checkpoints and reasoning ladder", () => {
  it("continues after its own checkpoint stop instead of treating it as the user's Stop", async () => {
    const { nextAutopilotStep } = await import("@/lib/neuroChat");
    const run = { task: "build it", turns: 2, idle: 0, status: "running" as const, next: null };
    const step = nextAutopilotStep({ text: "Shell half done.\nNEURO-NEXT: finish the window manager", edits: 4, failing: [], reason: "app_stop", run });
    expect(step.action).toBe("continue");
    expect(step.prompt).toBe("Continue the task. Next step: finish the window manager");
    expect(nextAutopilotStep({ text: "", edits: 0, failing: [], reason: "cancelled", run }).action).toBe("stop");
  });

  it("offers the main chat's reasoning ladder for the model", async () => {
    const { effortSlots, defaultEffort, getNeuroChat: chat } = await import("@/lib/neuroChat");
    // grok-4.7-build-fast is what the real Blackbox Code sessions ran on.
    const s = { ...chat(), models: [{ id: "grok-4.7-build-fast", label: "Grok 4.7 Fast" }], model: "grok-4.7-build-fast" } as ReturnType<typeof chat>;
    expect(effortSlots(s).map((o) => o.uiId)).toEqual(["low", "medium", "high", "xhigh"]);
    expect(effortSlots(s).map((o) => o.spawnId)).toContain(defaultEffort(s));
    expect(defaultEffort(s)).toBe("xhigh");
  });
});

describe("Blackbox Code stops and learning loop", () => {
  it("pauses when verify keeps failing on the same files after two fix attempts", async () => {
    const { nextAutopilotStep } = await import("@/lib/neuroChat");
    const failing = [{ path: "os/app.js" }];
    const base = { task: "build it", turns: 2, idle: 0, status: "running" as const, next: null };
    const first = nextAutopilotStep({ text: "NEURO-NEXT: fix it", edits: 1, failing, reason: "end_turn", run: base });
    expect(first.action).toBe("continue");
    expect(first.failRepeats).toBe(0);
    const second = nextAutopilotStep({ text: "NEURO-NEXT: fix it", edits: 1, failing, reason: "end_turn", run: { ...base, failKey: first.failKey, failRepeats: first.failRepeats } });
    expect(second.action).toBe("continue");
    expect(second.failRepeats).toBe(1);
    const third = nextAutopilotStep({ text: "NEURO-NEXT: fix it", edits: 1, failing, reason: "end_turn", run: { ...base, failKey: second.failKey, failRepeats: second.failRepeats } });
    expect(third.action).toBe("stop");
    expect(third.note).toContain("os/app.js");
    // A different failing set starts the count again.
    const moved = nextAutopilotStep({ text: "NEURO-NEXT: next", edits: 1, failing: [{ path: "os/ui.js" }], reason: "end_turn", run: { ...base, failKey: second.failKey, failRepeats: 1 } });
    expect(moved.failRepeats).toBe(0);
  });

  it("tells the CLI what the active file deserves, once per file type per session", async () => {
    const { toolingSection } = await import("@/lib/contextPackSend");
    const { ledgerFor } = await import("@/lib/contextPack");
    addFolder("C:\\work\\os");
    openPath("C:\\work\\os\\index.html");
    const ledger = ledgerFor("tooling-test");
    const first = toolingSection(ledger);
    expect(first).toContain("=== TOOLING FOR THIS FILE (index.html) ===");
    expect(first).toContain("lints the markup");
    expect(toolingSection(ledger)).toBeNull();
    openPath("C:\\work\\os\\about.html");
    expect(toolingSection(ledger)).toBeNull();
    openPath("C:\\work\\os\\kernel.ts");
    expect(toolingSection(ledger)).toContain("tsserver");
    openPath("C:\\work\\os\\notes.txt");
    expect(toolingSection(ledger)).toBeNull();
  });
});
