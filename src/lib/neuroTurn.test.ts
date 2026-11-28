import { beforeEach, describe, expect, it, vi } from "vitest";
import type { NeuroMemoryEntry, NeuroMemoryHit } from "@/lib/api/neuroMemory";
import { resetContextPackLedgers } from "./contextPack";
import { packAgentPrompt, packChatPrompt } from "./contextPackSend";
import { NEURO_MARKER_HELP } from "./neuroRecall";
import { CHAT_PROTOCOL_FULL, CHAT_PROTOCOL_REMINDER } from "./neuroProtocol";
import {
  claimDraftNeuroState,
  displayPath,
  lastExchange,
  neuroFinishTurn,
  noteCodingSession,
  neuroNoteToolEvent,
  neuroNoteTurnMessages,
  neuroNoteTurnStart,
  parseNeuroMarkers,
  peekVerifyNote,
  projectForSession,
  rememberSessionProject,
  resetNeuroTurnState,
} from "./neuroTurn";

const PROJECT = "C:/proj";

function entry(partial: Partial<NeuroMemoryEntry> & { id: string; content: string }): NeuroMemoryEntry {
  return {
    type: "rule",
    tags: [],
    metadata: {},
    createdAt: 1,
    confirmations: 1,
    uses: 0,
    ...partial,
  } as NeuroMemoryEntry;
}

function deps(files: Record<string, string>, rules: NeuroMemoryEntry[] = []) {
  const add = vi.fn(async (input: { type: string; content: string }) =>
    entry({ id: `n${input.content.length}`, content: input.content, type: input.type as never }),
  );
  return {
    add,
    read: vi.fn(async (path: string) => files[path] ?? null),
    list: vi.fn(async () => rules),
    search: vi.fn(async () => [] as NeuroMemoryHit[]),
    yieldFirst: false,
  };
}

function edit(sessionId: string, path: string, before: string | null, after: string | null, id = "t1") {
  neuroNoteToolEvent(sessionId, {
    toolCallId: id,
    kind: "search_replace",
    status: "completed",
    path,
    before,
    after,
  });
}

beforeEach(() => {
  resetNeuroTurnState();
  resetContextPackLedgers();
});

describe("neuro markers", () => {
  it("parses rule options and skips fenced examples", () => {
    const text = [
      "Done.",
      "NEURO-RULE: Use try_update, not fetch_update [forbid: /fetch_[a-z]+\\(/] [files: *.rs]",
      "- **NEURO-FAILURE:** Moving the counter broke the mirror reconnect test",
      "```",
      "NEURO-RULE: example only, not a memory",
      "```",
      "NEURO-RULE: <one sentence>",
    ].join("\n");
    const markers = parseNeuroMarkers(text);
    expect(markers).toHaveLength(2);
    expect(markers[0]).toMatchObject({
      type: "rule",
      content: "Use try_update, not fetch_update",
      metadata: { pattern: "/fetch_[a-z]+\\(/", polarity: "absent", files: "*.rs" },
    });
    expect(markers[1]).toMatchObject({ type: "failure" });
  });
});

describe("neuro turn loop", () => {
  it("verifies an edited file, records the failure, and queues a note until it is fixed", async () => {
    rememberSessionProject("s1", PROJECT);
    edit("s1", "src/a.ts", "  return 1;\n}", "  return 1;");
    const broken = "function a() {\n  return 1;\n";
    const d = deps({ "C:/proj/src/a.ts": broken });

    const first = await neuroFinishTurn("s1", d);
    expect(first.verdicts[0]?.issues).toHaveLength(1);
    expect(first.summary).toMatch(/^Neuro verify: a\.ts:1 Unclosed "\{"/);
    expect(peekVerifyNote("s1")).toContain("src/a.ts:1");
    expect(d.add).toHaveBeenCalledWith(
      expect.objectContaining({ type: "failure", project: PROJECT, tags: expect.arrayContaining(["verify"]) }),
    );

    // Next turn does not touch the file: it is re-checked, still blamed, not re-recorded.
    const second = await neuroFinishTurn("s1", d);
    expect(second.summary).toBeNull();
    expect(peekVerifyNote("s1")).toContain("src/a.ts:1");
    expect(d.add).toHaveBeenCalledTimes(1);

    // Fixed on disk: the note clears.
    const fixed = deps({ "C:/proj/src/a.ts": "function a() {\n  return 1;\n}\n" });
    await neuroFinishTurn("s1", fixed);
    expect(peekVerifyNote("s1")).toBeNull();
  });

  it("ignores failed and non-edit tool events", async () => {
    rememberSessionProject("s2", PROJECT);
    neuroNoteToolEvent("s2", { toolCallId: "x", kind: "search_replace", status: "failed", path: "src/a.ts" });
    neuroNoteToolEvent("s2", { toolCallId: "y", kind: "read_file", status: "completed", path: "src/a.ts" });
    const d = deps({ "C:/proj/src/a.ts": "function a( {" });
    const report = await neuroFinishTurn("s2", d);
    expect(report.verdicts).toHaveLength(0);
    expect(d.read).not.toHaveBeenCalled();
  });

  it("confirms a broken rule instead of writing a new failure", async () => {
    rememberSessionProject("s3", PROJECT);
    edit("s3", "src-tauri/src/ws.rs", "x.try_update()", "x.fetch_update()");
    const rule = entry({
      id: "r1",
      content: "Use try_update, not fetch_update",
      metadata: { pattern: "fetch_update", files: "*.rs" },
    });
    const d = deps({ "C:/proj/src-tauri/src/ws.rs": "fn a() { x.fetch_update(); }\n" }, [rule]);
    const report = await neuroFinishTurn("s3", d);
    expect(report.note).toContain("breaks rule");
    expect(d.add).toHaveBeenCalledWith(expect.objectContaining({ type: "rule", content: rule.content }));
  });

  it("records NEURO-* lines from the turn once", async () => {
    rememberSessionProject("s4", PROJECT);
    neuroNoteTurnMessages("s4", [
      { id: "u1", role: "user", content: "NEURO-RULE: Keep the bridge on 500ms polling" },
      { id: "a1", role: "assistant", content: "Done.\nNEURO-PATTERN: Every screen lives in one HTML file" },
    ]);
    const d = deps({});
    expect((await neuroFinishTurn("s4", d)).markers).toBe(2);
    expect((await neuroFinishTurn("s4", d)).markers).toBe(0);
    expect(d.add).toHaveBeenCalledTimes(2);
  });

  it("carries a draft's project to the real session id", () => {
    rememberSessionProject(null, PROJECT);
    claimDraftNeuroState("real-1");
    expect(projectForSession("real-1")).toBe(PROJECT);
    expect(displayPath("C:\\proj\\src\\a.ts", PROJECT)).toBe("src/a.ts");
  });
});

describe("build and test runs", () => {
  const failing = (finishedAt: number) => ({
    slot: "pnpm: build",
    command: "pnpm run build",
    job: "j1-a",
    finishedAt,
    exitCode: 1,
    problems: [
      { path: "C:/proj/src/a.ts", rel: "src/a.ts", line: 12, column: 5, severity: "error", code: "TS2322", message: "Type 'string' is not assignable to type 'number'.", source: "tsc" },
      { path: "C:/proj/src/b.ts", rel: "src/b.ts", line: 3, severity: "warning", message: "unused", source: "tsc" },
    ],
  });

  it("puts a run that failed this turn into the next VERIFY note until a clean run", async () => {
    // Only Date is faked: the turn clock moves, timers stay real.
    vi.useFakeTimers({ toFake: ["Date"] });
    try {
      const start = Date.UTC(2026, 9, 28, 10, 0, 0);
      vi.setSystemTime(start);
      rememberSessionProject("s9", PROJECT);
      neuroNoteTurnStart("s9");
      const run = failing(start + 4_000);
      const base = deps({});
      vi.setSystemTime(start + 5_000);
      const first = await neuroFinishTurn("s9", { ...base, taskProblems: vi.fn(async () => [run]) });
      expect(first.note).toContain("=== BUILD / TEST");
      expect(first.note).toContain("`pnpm: build` exited 1 with 1 error");
      expect(first.note).toContain("src/a.ts:12:5 TS2322");
      expect(first.note).not.toContain("src/b.ts");
      expect(first.summary).toContain("`pnpm: build` failed (1 error)");

      // A minute later, next turn: the failure is still on record, so it stays
      // in the note, but it is not announced again.
      vi.setSystemTime(start + 60_000);
      neuroNoteTurnStart("s9");
      const second = await neuroFinishTurn("s9", { ...base, taskProblems: vi.fn(async () => [run]) });
      expect(second.note).toContain("`pnpm: build`");
      expect(second.summary).toBeNull();

      // A clean run removes the slot from the record: the note clears.
      const third = await neuroFinishTurn("s9", { ...base, taskProblems: vi.fn(async () => []) });
      expect(third.note).toBeNull();
      expect(peekVerifyNote("s9")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("ignores failed runs from before this session's turn", async () => {
    rememberSessionProject("s10", PROJECT);
    neuroNoteTurnStart("s10");
    const report = await neuroFinishTurn("s10", { ...deps({}), taskProblems: vi.fn(async () => [failing(Date.now() - 60 * 60 * 1000)]) });
    expect(report.note).toBeNull();
  });
});

describe("send path", () => {
  const rule = entry({ id: "r9", content: "Never touch the release workflow without a version bump" });
  const neuro = {
    search: vi.fn(async () => [
      { entry: rule, score: 3, coverage: 0.5, matched: ["release", "workflow"], why: [] },
    ]),
    list: vi.fn(async () => [] as NeuroMemoryEntry[]),
  };

  it("adds recalled rules and the marker help to a plain message, once per session", async () => {
    const first = await packAgentPrompt({
      agentText: "update the release workflow",
      attachments: [],
      sessionId: "s5",
      projectPath: PROJECT,
      neuro,
    });
    expect(first.startsWith("update the release workflow\n\n=== NEUROSYMBOLIC")).toBe(true);
    expect(first).toContain("ACTIVE RULES");
    expect(first).toContain(rule.content);
    expect(first).toContain(NEURO_MARKER_HELP);

    const second = await packAgentPrompt({
      agentText: "and the changelog",
      attachments: [],
      sessionId: "s5",
      projectPath: PROJECT,
      neuro,
    });
    // Later turns: no repeated rules, only the one-line division-of-labour reminder.
    expect(second.startsWith("and the changelog\n\n[symbolic side: recall/plan done, verify after your turn.")).toBe(true);
    expect(second).not.toContain("ACTIVE RULES");

    const resent = await packAgentPrompt({
      agentText: "and the changelog",
      attachments: [],
      sessionId: "s5",
      projectPath: PROJECT,
      force: true,
      neuro,
    });
    expect(resent).toContain(rule.content);
  });

  it("puts the verify note first and leaves a non-coding chat alone", async () => {
    rememberSessionProject("s6", PROJECT);
    edit("s6", "src/a.ts", "}", "");
    await neuroFinishTurn("s6", deps({ "C:/proj/src/a.ts": "function a() {\n" }));
    const prompt = await packAgentPrompt({
      agentText: "continue",
      attachments: [],
      sessionId: "s6",
      neuro: { search: vi.fn(async () => []), list: vi.fn(async () => []) },
    });
    expect(prompt).toMatch(/=== NEUROSYMBOLIC[^\n]*\n\n=== VERIFY/);

    const chat = await packAgentPrompt({
      agentText: "what's a good name for a cat",
      attachments: [],
      sessionId: "s7",
      neuro: { search: vi.fn(async () => []), list: vi.fn(async () => []) },
    });
    expect(chat).toBe("what's a good name for a cat");
  });

  it("keeps a regular chat a conversation: its own memory and the chat protocol, nothing about code", async () => {
    const recall = vi.fn(async () => [
      { id: "m1", type: "insight", content: 'Asked "what is my cat called"; answered: Your cat is called Miso.', tags: ["chat"], project: "general" },
    ]);
    const first = await packChatPrompt({ agentText: "what's a good toy for my cat", sessionId: "c8", scope: "C:/data/workspaces/general", recall });
    expect(recall).toHaveBeenCalledWith("what's a good toy for my cat", "C:/data/workspaces/general", 12, { only: "general" });
    expect(first).toBe(
      `what's a good toy for my cat\n\n=== MEMORY (from your earlier chats: words and meaning) ===\n• [insight] Asked "what is my cat called"; answered: Your cat is called Miso.\n\n${CHAT_PROTOCOL_FULL}`,
    );
    expect(first).not.toContain(NEURO_MARKER_HELP);
    const later = await packChatPrompt({ agentText: "@C:/pics/cat.png\nwhat breed is this", sessionId: "c8", scope: "C:/data/workspaces/general", recall: async () => [] });
    // The image stays as the model's own attachment; no plan, pack or tool help is added.
    expect(later).toBe(`@C:/pics/cat.png\nwhat breed is this\n\n${CHAT_PROTOCOL_REMINDER}`);
  });
});

describe("cross-chat memory", () => {
  it("takes the turn's user message and every answer after it", () => {
    expect(
      lastExchange([
        { id: "u0", role: "user", content: "old" },
        { id: "a0", role: "assistant", content: "old answer" },
        { id: "u1", role: "user", content: "new question" },
        { id: "t1", role: "tool", content: "ran" },
        { id: "a1", role: "assistant", content: "part one" },
        { id: "a2", role: "assistant", content: "part two" },
      ]),
    ).toEqual({ id: "u1", prompt: "new question", answer: "part one\n\npart two" });
    expect(lastExchange([{ id: "u1", role: "user", content: "no answer yet" }])).toBeNull();
  });

  it("keeps a regular chat's exchange once, and never a Coding Agent turn", async () => {
    const remember = vi.fn(async () => true);
    rememberSessionProject("c1", PROJECT);
    neuroNoteTurnMessages("c1", [
      { id: "u1", role: "user", content: "which port does the dev server use" },
      { id: "a1", role: "assistant", content: "Port 1420, set in vite.config.ts." },
    ]);
    await neuroFinishTurn("c1", { ...deps({}), remember });
    await neuroFinishTurn("c1", { ...deps({}), remember });
    expect(remember).toHaveBeenCalledTimes(1);
    expect(remember).toHaveBeenCalledWith({
      project: PROJECT,
      prompt: "which port does the dev server use",
      answer: "Port 1420, set in vite.config.ts.",
      sessionId: "c1",
    });

    noteCodingSession("k1");
    neuroNoteTurnMessages("k1", [
      { id: "u2", role: "user", content: "rename the cart helper everywhere" },
      { id: "a2", role: "assistant", content: "Renamed it in 4 files." },
    ]);
    await neuroFinishTurn("k1", { ...deps({}), remember });
    expect(remember).toHaveBeenCalledTimes(1);
  });
});
