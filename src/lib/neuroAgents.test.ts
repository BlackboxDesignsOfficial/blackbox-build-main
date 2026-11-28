import { beforeEach, describe, expect, it, vi } from "vitest";
import type { NeuroMemoryHit } from "@/lib/api/neuroMemory";
import { resetContextPackLedgers, type PackFile } from "./contextPack";
import { packAgentPrompt } from "./contextPackSend";
import { PLAN_HEADER, runMicroAgents } from "./neuroAgents";
import {
  neuroFinishTurn,
  neuroNoteToolEvent,
  rememberSessionProject,
  resetNeuroTurnState,
} from "./neuroTurn";

const PROJECT = "C:/proj";
const GAME = [
  "export function renderTeamShop(team) {",
  "  const bonus = strengthBonus(team);",
  "  return bonus + team.cash;",
  "}",
  "",
  "export function strengthBonus(team) {",
  "  return team.strength * 2;",
  "}",
  "",
  "export function payWages(team) {",
  "  return renderTeamShop(team) - strengthBonus(team);",
  "}",
  "",
].join("\n");
const FILE: PackFile = { path: "C:/proj/src/game.ts", name: "game.ts", text: GAME };

function memory(byType: Partial<Record<string, NeuroMemoryHit[]>> = {}) {
  return vi.fn(async (input: { types?: string[] }) =>
    (input.types ?? []).flatMap((type) => byType[type] ?? []),
  );
}

function hit(type: string, content: string): NeuroMemoryHit {
  return {
    entry: { id: `m-${type}`, type, content, tags: [], metadata: {}, createdAt: 1, confirmations: 1, uses: 0 },
    score: 3,
    coverage: 0.5,
    matched: [],
    why: [],
  } as NeuroMemoryHit;
}

beforeEach(() => {
  resetNeuroTurnState();
  resetContextPackLedgers();
});

describe("micro agents", () => {
  it("proposes an in-place fix at the real symbol and counts its callers", async () => {
    const plan = await runMicroAgents(
      { task: "fix the team shop total, it double counts strength", files: [FILE], sessionId: "a1", project: PROJECT },
      { search: memory() },
    );
    expect(plan).toContain(PLAN_HEADER);
    expect(plan).toContain("Recommended: Edit the existing implementation");
    expect(plan).toContain("src/game.ts:1-4 renderTeamShop");
    expect(plan).toContain("renderTeamShop has 1 call site(s)");
  });

  it("rules out writing a second copy of something that already exists", async () => {
    const plan = await runMicroAgents(
      { task: "add a new strengthBonus helper for morale", files: [FILE], sessionId: "a2", project: PROJECT },
      { search: memory() },
    );
    expect(plan).not.toMatch(/Recommended: Write something new/);
    expect(plan).toMatch(/Write something new, beside its neighbours \(ruled out: strengthBonus already exists at src\/game\.ts:6/);
  });

  it("puts repairing a broken file first and flags the other approaches", async () => {
    rememberSessionProject("a3", PROJECT);
    neuroNoteToolEvent("a3", {
      toolCallId: "t",
      kind: "search_replace",
      status: "completed",
      path: "src/game.ts",
      before: "}",
      after: "",
    });
    await neuroFinishTurn("a3", {
      read: async () => "export function renderTeamShop(team) {\n",
      add: vi.fn(async () => null),
      list: vi.fn(async () => []),
      search: vi.fn(async () => []),
      yieldFirst: false,
    });
    const plan = await runMicroAgents(
      { task: "fix the team shop total", files: [FILE], sessionId: "a3", project: PROJECT },
      { search: memory() },
    );
    expect(plan).toContain("Recommended: Fix the parse break before anything else");
    expect(plan).toContain("src/game.ts:1-11");
    expect(plan).toMatch(/Edit the existing implementation \(src\/game\.ts does not parse at line 1\)/);
  });

  it("weighs a recorded failure against the approach that touches it", async () => {
    const plan = await runMicroAgents(
      { task: "fix the team shop total", files: [FILE], sessionId: "a4", project: PROJECT },
      { search: memory({ failure: [hit("failure", "Inlining renderTeamShop broke the payroll totals")] }) },
    );
    expect(plan).toContain("failure on record: Inlining renderTeamShop broke the payroll totals");
  });

  it("stays quiet without attached files", async () => {
    const plan = await runMicroAgents(
      { task: "fix it", files: [], sessionId: "a5", project: PROJECT },
      { search: memory() },
    );
    expect(plan).toBeNull();
  });
});

describe("send path with micro agents", () => {
  it("adds the plan between the memory block and the pack, once per identical plan", async () => {
    const send = () =>
      packAgentPrompt({
        agentText: "fix the team shop total\n\n@C:/proj/src/game.ts",
        attachments: [{ path: FILE.path, name: FILE.name } as never],
        sessionId: "p1",
        projectPath: PROJECT,
        readText: async () => ({ text: GAME }),
        neuro: { search: vi.fn(async () => []), list: vi.fn(async () => []) },
        agents: { search: memory() },
      });
    const first = await send();
    const planAt = first.indexOf(PLAN_HEADER);
    expect(planAt).toBeGreaterThan(first.indexOf("=== NEUROSYMBOLIC"));
    expect(planAt).toBeLessThan(first.indexOf("=== CONTEXT PACK"));
    const second = await send();
    expect(second).not.toContain(PLAN_HEADER);
  });
});

describe("always-on workspace plan", () => {
  const send = (agentText: string, plan: ReturnType<typeof vi.fn>) =>
    packAgentPrompt({
      agentText,
      attachments: [],
      sessionId: "w1",
      projectPath: PROJECT,
      neuro: { search: vi.fn(async () => []), list: vi.fn(async () => []) },
      workspace: { plan, warm: vi.fn(async () => 0) },
    });

  it("adds the workspace plan to a coding send with nothing attached", async () => {
    const plan = vi.fn(async () => "=== PLAN (symbolic propose → critique over the workspace) ===\nWhere: src/lib/x.ts:1-9 run");
    const out = await send("fix the wallpaper blur default", plan);
    expect(plan).toHaveBeenCalledWith(PROJECT, "fix the wallpaper blur default");
    expect(out).toContain("=== PLAN (symbolic propose → critique over the workspace)");
    // The same plan is not paid for twice in one conversation.
    const again = await send("fix the wallpaper blur default please", plan);
    expect(again).not.toContain("=== PLAN");
  });

  it("does not ask for a plan on a two-word message, and survives a slow or failing index", async () => {
    const plan = vi.fn(async () => null);
    await send("thanks mate", plan);
    expect(plan).not.toHaveBeenCalled();
    const failing = vi.fn(async () => {
      throw new Error("index busy");
    });
    const out = await send("refactor the composer send path", failing);
    expect(out.startsWith("refactor the composer send path")).toBe(true);
    expect(out).not.toContain("=== PLAN");
  });
});

describe("workspace awareness in the CLI prompt", () => {
  it("tells the CLI what is open beside the chat, once per change", async () => {
    const {
      openFile,
      openNeuroWorkspace,
      resetNeuroWorkspace,
      setSelection,
      setWorkspaceRoot,
    } = await import("@/lib/neuroWorkspaceStore");
    resetNeuroWorkspace();
    openNeuroWorkspace();
    setWorkspaceRoot(PROJECT);
    openFile({ rel: "src/a.ts" });
    openFile({ rel: "src/b.ts" });
    openFile({ rel: "src/a.ts" });
    setSelection({ root: PROJECT, rel: "src/a.ts", start: 3, end: 4, text: "const a = 1;\nconst b = 2;" });
    const send = (text: string) =>
      packAgentPrompt({
        agentText: text,
        attachments: [],
        sessionId: "ws-1",
        projectPath: PROJECT,
        neuro: { search: vi.fn(async () => []), list: vi.fn(async () => []) },
        workspace: { plan: vi.fn(async () => null), warm: vi.fn(async () => 0) },
        includeWorkspace: true,
      });
    const first = await send("explain the selection please");
    expect(first).toContain("=== WORKSPACE (open in the Neurosymbolic Workspace beside this chat) ===");
    expect(first).toContain(`Active file: ${PROJECT}/src/a.ts`);
    expect(first).toContain(`Also open: ${PROJECT}/src/b.ts`);
    expect(first).toContain(`Selected ${PROJECT}/src/a.ts:3-4:`);
    expect(first).toContain("const a = 1;");
    const again = await send("and now make it shorter");
    expect(again).not.toContain("=== WORKSPACE");
    setSelection({ root: PROJECT, rel: "src/a.ts", start: 3, end: 3, text: "const a = 1;" });
    const changed = await send("only this line");
    expect(changed).toContain(`Selected ${PROJECT}/src/a.ts:3-3:`);
    // Regular chats never get the workspace block, even while the workspace is open.
    const regular = await packAgentPrompt({
      agentText: "an unrelated regular chat message",
      attachments: [],
      sessionId: "regular-1",
      projectPath: PROJECT,
      neuro: { search: vi.fn(async () => []), list: vi.fn(async () => []) },
      workspace: { plan: vi.fn(async () => null), warm: vi.fn(async () => 0) },
    });
    expect(regular).not.toContain("=== WORKSPACE");
    resetNeuroWorkspace();
  });
});
