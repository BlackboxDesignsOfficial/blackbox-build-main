// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

const handlers: Record<string, (e: { payload: unknown }) => void> = {};
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, cb: (e: { payload: unknown }) => void) => {
    handlers[name] = cb;
    return () => undefined;
  }),
}));
vi.mock("@/lib/api/host", () => ({ isTauri: () => true, invoke: vi.fn(async () => null) }));
const api = vi.hoisted(() => ({
  projectsList: vi.fn(async () => []),
  sessionCreate: vi.fn(async () => ({ id: "s1" })),
  sessionSetArchived: vi.fn(async () => null),
  composerPrefsSet: vi.fn(async () => null),
  sessionConnect: vi.fn(async () => null),
  sessionSend: vi.fn(async () => null),
  sessionStop: vi.fn(async () => null),
  sessionInterject: vi.fn(async () => null),
  sessionSetModel: vi.fn(async () => null),
  sessionSetPolicy: vi.fn(async () => null),
  sessionResolvePermission: vi.fn(async () => null),
  modelsListAvailable: vi.fn(async () => null),
}));
vi.mock("@/lib/api", () => api);
vi.mock("@/lib/api/neuroFs", () => ({ fsList: vi.fn(async () => [{ name: "index.html" }]), fsReadText: vi.fn(async () => null) }));
vi.mock("@/lib/api/neuroMemory", () => ({ neuroMemoryAdd: vi.fn(async () => null) }));
vi.mock("@/lib/contextPackSend", () => ({ packAgentPrompt: vi.fn(async (i: { agentText: string }) => i.agentText) }));
vi.mock("@/lib/promptEnhance", () => ({ enhancePrompt: vi.fn(async () => []), renderEnhancement: () => "" }));
vi.mock("@/lib/neuroTurn", () => ({ failingFiles: () => [], noteCodingSession: () => undefined }));
vi.mock("@/lib/systemSounds", () => ({ playSystemSound: () => undefined }));

import {
  getNeuroChat,
  installNeuroChatListeners,
  resetNeuroChat,
  selectFolderSession,
  sendNeuroChat,
  setNeuroChatDraft,
  setNeuroChatModel,
  addToQueue,
  addDraftToQueue,
  addNeuroChatFiles,
  toggleNeuroChatSkill,
  startQueue,
  pauseQueue,
  removeFromQueue,
  queuePrompt,
  resumeAutopilot,
  stopNeuroChat,
  RETRY_DELAYS_MS,
} from "./neuroChat";

const emit = (name: string, payload: Record<string, unknown>) => handlers[name]!({ payload: { sessionId: "s1", ...payload } });
const verified = () => window.dispatchEvent(new CustomEvent("bb:neuro-turn", { detail: { sessionId: "s1" } }));
const sentTexts = () => api.sessionSend.mock.calls.map((c) => String((c as unknown[])[0]));

beforeEach(async () => {
  localStorage.clear(); // the queue is cached per folder; start each test empty
  resetNeuroChat();
  for (const fn of Object.values(api)) fn.mockClear();
  await installNeuroChatListeners();
  selectFolderSession("C:/work/os");
});

describe("Blackbox Code autopilot, driven by real CLI event shapes", () => {
  it("continues on NEURO-NEXT, ignores a repeated done, and stops on NEURO-DONE", async () => {
    setNeuroChatDraft("build a desktop page");
    await sendNeuroChat("C:/work/os");
    expect(api.sessionSend).toHaveBeenCalledTimes(1);
    expect(getNeuroChat().auto.status).toBe("running");

    // Turn 1: an edit, then NEURO-NEXT, then the prompt returns.
    emit("session://tool", { toolCallId: "t1", kind: "edit", status: "completed", path: "index.html", title: "Write index.html" });
    emit("session://stream", { kind: "assistant", text: "Desktop shell done.\nNEURO-NEXT: add the start menu", done: false });
    emit("session://stream", { kind: "assistant", text: "", done: true, messageId: "m1" });
    expect(getNeuroChat().busy).toBe(false);
    verified();
    await vi.waitFor(() => expect(api.sessionSend).toHaveBeenCalledTimes(2));
    expect(sentTexts()[1]).toContain("Continue the task. Next step: add the start menu");
    expect(getNeuroChat().auto.steps).toEqual(["add the start menu"]);

    // The host's duplicate done for turn 1 must not end turn 2.
    emit("session://stream", { kind: "assistant", text: "", done: true, messageId: "m1" });
    expect(getNeuroChat().busy).toBe(true);

    // Turn 2: work, NEURO-DONE, done.
    emit("session://tool", { toolCallId: "t2", kind: "edit", status: "completed", path: "menu.js", title: "Write menu.js" });
    emit("session://stream", { kind: "assistant", text: "Start menu wired.\nNEURO-DONE", done: false });
    emit("session://stream", { kind: "assistant", text: "", done: true, messageId: "m2" });
    verified();
    await vi.waitFor(() => expect(getNeuroChat().auto.status).toBe("done"));
    expect(api.sessionSend).toHaveBeenCalledTimes(2);
    expect(getNeuroChat().items.some((i) => i.text === "✓ Done.")).toBe(true);
  });

  it("switches the model on the running CLI (live session, right project), queued while a turn runs", async () => {
    setNeuroChatDraft("build a desktop page");
    await sendNeuroChat("C:/work/os");
    api.composerPrefsSet.mockClear(); // the new session's own prefs
    const picked = (modelId: string) => expect.objectContaining({ sessionId: "s1", projectId: null, modelId, providerId: "official" });
    // Mid-turn: queued, not applied yet.
    await setNeuroChatModel("grok-4.7");
    expect(api.composerPrefsSet).not.toHaveBeenCalled();
    expect(getNeuroChat().items.some((i) => i.text.startsWith("Change queued"))).toBe(true);
    // Turn ends with a next step: applied (session made live first) before the next send.
    emit("session://stream", { kind: "assistant", text: "NEURO-NEXT: style it", done: false });
    emit("session://stream", { kind: "assistant", text: "", done: true, messageId: "m1" });
    verified();
    await vi.waitFor(() => expect(api.sessionSend).toHaveBeenCalledTimes(2));
    expect(api.composerPrefsSet).toHaveBeenCalledWith(picked("grok-4.7"));
    const connectOrder = api.sessionConnect.mock.invocationCallOrder.at(-1)!;
    expect(connectOrder).toBeLessThan(api.composerPrefsSet.mock.invocationCallOrder[0]!);
    expect(api.composerPrefsSet.mock.invocationCallOrder[0]!).toBeLessThan(api.sessionSend.mock.invocationCallOrder[1]!);

    // Idle: applied immediately.
    emit("session://stream", { kind: "assistant", text: "NEURO-DONE", done: false });
    emit("session://stream", { kind: "assistant", text: "", done: true, messageId: "m2" });
    verified();
    await vi.waitFor(() => expect(getNeuroChat().auto.status).toBe("done"));
    api.composerPrefsSet.mockClear();
    await setNeuroChatModel("grok-4.7-build-fast");
    expect(api.composerPrefsSet).toHaveBeenCalledWith(picked("grok-4.7-build-fast"));
  });
});

describe("Blackbox Code prompt queue", () => {
  it("runs every queued prompt in its own session, in order, until the end", async () => {
    expect(addToQueue("build the desktop shell\n---\nadd the start menu")).toBe(2);
    expect(getNeuroChat().queue.map((q) => q.status)).toEqual(["pending", "pending"]);
    await startQueue();
    expect(api.sessionCreate).toHaveBeenCalledTimes(1);
    expect(sentTexts()[0]).toContain("build the desktop shell");
    expect(sentTexts()[0]).toContain("=== PROMPT QUEUE (item 1 of 2) ===");
    expect(getNeuroChat().queue[0]!.status).toBe("running");

    emit("session://tool", { toolCallId: "q1", kind: "edit", status: "completed", path: "index.html", title: "Write index.html" });
    emit("session://stream", { kind: "assistant", text: "Shell built.\nDONE", done: false });
    emit("session://stream", { kind: "assistant", text: "", done: true, messageId: "qm1" });
    verified();
    // Item 2 is a fresh run in the SAME session, told what the queue already finished.
    await vi.waitFor(() => expect(api.sessionSend).toHaveBeenCalledTimes(2), { timeout: 3000 });
    expect(api.sessionCreate).toHaveBeenCalledTimes(1);
    expect(sentTexts()[1]).toContain("=== PROMPT QUEUE (item 2 of 2) ===");
    expect(sentTexts()[1]).toContain('Finished earlier in this queue: "build the desktop shell"');
    expect(getNeuroChat().queue.map((q) => q.status)).toEqual(["done", "running"]);

    emit("session://tool", { toolCallId: "q2", kind: "edit", status: "completed", path: "menu.js", title: "Write menu.js" });
    emit("session://stream", { kind: "assistant", text: "Menu added.\nDONE", done: false });
    emit("session://stream", { kind: "assistant", text: "", done: true, messageId: "qm2" });
    verified();
    await vi.waitFor(() => expect(getNeuroChat().queueRunning).toBe(false), { timeout: 3000 });
    expect(getNeuroChat().queue.map((q) => q.status)).toEqual(["done", "done"]);
    expect(api.sessionSend).toHaveBeenCalledTimes(2);
    expect(getNeuroChat().items.some((i) => i.text === "✓ Queue finished: 2 done.")).toBe(true);
    // Cached for this folder.
    const cached = JSON.parse(localStorage.getItem("blackbox-build.queue:c:/work/os") ?? "[]") as Array<{ status: string }>;
    expect(cached.map((q) => q.status)).toEqual(["done", "done"]);
  });

  it("sends the skills and files attached to a queued prompt with that prompt", async () => {
    setNeuroChatDraft("restyle the start menu");
    toggleNeuroChatSkill("frontend-design");
    addNeuroChatFiles(["C:/work/os/menu.css"]);
    addDraftToQueue();
    // The composer starts clean; the attachments moved to the queued prompt.
    expect(getNeuroChat().draft).toBe("");
    expect(getNeuroChat().skills).toEqual([]);
    expect(getNeuroChat().files).toEqual([]);
    expect(getNeuroChat().queue[0]).toMatchObject({ text: "restyle the start menu", skills: ["frontend-design"], files: [{ path: "C:/work/os/menu.css", name: "menu.css" }] });
    // A prompt queued without attachments carries none.
    addToQueue("add a clock");
    expect(getNeuroChat().queue[1]!.skills).toBeUndefined();
    await startQueue();
    const first = api.sessionSend.mock.calls[0] as unknown[];
    expect(String(first[0])).toContain("/frontend-design");
    expect(String(first[1])).toContain("/frontend-design");
    expect(first[3]).toEqual([{ path: "C:/work/os/menu.css", name: "menu.css" }]);
    // Cached with the queue, so a restart keeps them.
    const cached = JSON.parse(localStorage.getItem("blackbox-build.queue:c:/work/os") ?? "[]") as Array<{ skills?: string[] }>;
    expect(cached[0]!.skills).toEqual(["frontend-design"]);
  });

  it("Stop releases the item the queue was on, also after a pause, so it can be removed", async () => {
    expect(addToQueue("build the shell\n---\nadd the menu")).toBe(2);
    await startQueue();
    expect(getNeuroChat().queue.map((q) => q.status)).toEqual(["running", "pending"]);
    pauseQueue();
    expect(getNeuroChat().queueRunning).toBe(false);
    await stopNeuroChat();
    expect(getNeuroChat().queue.map((q) => q.status)).toEqual(["pending", "pending"]);
    expect(getNeuroChat().queue[0]!.note).toBe("stopped");
    removeFromQueue(getNeuroChat().queue[0]!.id);
    expect(getNeuroChat().queue.map((q) => q.text)).toEqual(["add the menu"]);
  });

  it("a paused queue's item that finishes is recorded, and the queue stays paused", async () => {
    addToQueue("first\n---\nsecond");
    await startQueue();
    pauseQueue();
    emit("session://stream", { kind: "assistant", text: "First done.\nDONE", done: false });
    emit("session://stream", { kind: "assistant", text: "", done: true, messageId: "p1" });
    verified();
    await vi.waitFor(() => expect(getNeuroChat().queue.map((q) => q.status)).toEqual(["done", "pending"]), { timeout: 3000 });
    expect(getNeuroChat().queueRunning).toBe(false);
    expect(api.sessionSend).toHaveBeenCalledTimes(1);
  });

  it("a prompt still being prepared when Stop comes is not sent", async () => {
    const { packAgentPrompt } = await import("@/lib/contextPackSend");
    let release: (v: string) => void = () => undefined;
    const packs = vi.mocked(packAgentPrompt).mock.calls.length;
    vi.mocked(packAgentPrompt).mockImplementationOnce(() => new Promise<string>((r) => (release = r)));
    addToQueue("slow item");
    const run = startQueue();
    await vi.waitFor(() => expect(vi.mocked(packAgentPrompt).mock.calls.length).toBeGreaterThan(packs));
    await stopNeuroChat();
    release("packed prompt");
    await run;
    expect(api.sessionSend).not.toHaveBeenCalled();
    expect(getNeuroChat().busy).toBe(false);
    expect(getNeuroChat().queue.map((q) => q.status)).toEqual(["pending"]);
  });

  it("builds the symbolic queue block", () => {
    const q = [
      { id: "a", text: "first task", status: "done" as const },
      { id: "b", text: "second task", status: "running" as const },
      { id: "c", text: "third task", status: "pending" as const },
    ];
    const p = queuePrompt(q, 1);
    expect(p.startsWith("second task\n\n=== PROMPT QUEUE (item 2 of 3) ===")).toBe(true);
    expect(p).toContain('Finished earlier in this queue: "first task"');
    expect(p).toContain("1 more queued after this one.");
  });
});

describe("Coding Agent: autopilot is always on, and custom providers", () => {
  it("runs the queue with no toggle, and every send asks for the status line", async () => {
    const { packAgentPrompt } = await import("@/lib/contextPackSend");
    addToQueue("one task");
    await startQueue();
    expect(api.sessionSend).toHaveBeenCalledTimes(1);
    expect(getNeuroChat().queueRunning).toBe(true);
    expect(getNeuroChat().auto.status).toBe("running");
    const sent = vi.mocked(packAgentPrompt).mock.calls.at(-1)?.[0] as Record<string, unknown>;
    expect(sent.autopilot).toBe(true);
    expect(sent).not.toHaveProperty("contextPct");
  });

  it("applies a custom provider's model with its provider id (the host respawns on that route)", async () => {
    setNeuroChatDraft("build a page");
    await sendNeuroChat("C:/work/os");
    emit("session://stream", { kind: "assistant", text: "DONE", done: false });
    emit("session://stream", { kind: "assistant", text: "", done: true, messageId: "pm1" });
    verified();
    await vi.waitFor(() => expect(getNeuroChat().busy).toBe(false));
    api.composerPrefsSet.mockClear();
    await setNeuroChatModel("deepseek-coder", "prov-1");
    expect(api.composerPrefsSet).toHaveBeenCalledWith(expect.objectContaining({ sessionId: "s1", modelId: "deepseek-coder", providerId: "prov-1" }));
    expect(getNeuroChat().providerId).toBe("prov-1");
    // Back to an official model: the provider route is switched back too.
    api.composerPrefsSet.mockClear();
    await setNeuroChatModel("grok-4.7", "official");
    expect(api.composerPrefsSet).toHaveBeenCalledWith(expect.objectContaining({ sessionId: "s1", modelId: "grok-4.7", providerId: "official" }));
  });

  it("offers only the provider chosen in Settings and follows it", async () => {
    const { publishProviderList } = await import("@/lib/chosenProviders");
    await installNeuroChatListeners();
    const extra = { baseUrl: "https://api.venice.ai/api/v1", hasApiKey: true, apiBackend: "chat_completions", providerMode: "generic", isDefault: false };
    const venice = { ...extra, id: "venice", name: "Venice", model: "venice-large", models: [{ id: "venice-large", name: "Venice Large" }, { id: "qwen3-coder", name: "Qwen3 Coder" }] };
    const other = { ...extra, id: "or", name: "OpenRouter", model: "glm", models: [] };
    // Grok Build chosen: no custom provider is offered, whatever Settings has set up.
    publishProviderList({ providers: [venice, other], activeSource: "official", activeProviderId: null });
    expect(getNeuroChat().providers).toEqual([]);
    expect(getNeuroChat().providerId || "official").toBe("official");
    // Venice chosen: only Venice, with the models chosen for it; the panel moves there.
    publishProviderList({ providers: [venice, other], activeSource: "custom", activeProviderId: "venice" });
    expect(getNeuroChat().providers).toEqual([{ id: "venice", name: "Venice", models: venice.models }]);
    await vi.waitFor(() => expect(getNeuroChat().providerId).toBe("venice"));
    expect(getNeuroChat().model).toBe("venice-large");
    // The model in use is no longer chosen for Venice: the panel takes one that still is.
    publishProviderList({ providers: [{ ...venice, models: [{ id: "qwen3-coder", name: "Qwen3 Coder" }] }, other], activeSource: "custom", activeProviderId: "venice" });
    await vi.waitFor(() => expect(getNeuroChat().model).toBe("qwen3-coder"));
    // Grok Build chosen again in Settings: back to Grok Build.
    publishProviderList({ providers: [venice, other], activeSource: "official", activeProviderId: null });
    await vi.waitFor(() => expect(getNeuroChat().providerId).toBe("official"));
    expect(getNeuroChat().providers).toEqual([]);
    expect(getNeuroChat().models.some((m) => m.id === getNeuroChat().model)).toBe(true);
  });
});

describe("Coding Agent: autopilot resumes and continues into the queue", () => {
  const finishTurn = async (text: string, id: string) => {
    emit("session://tool", { toolCallId: `t-${id}`, kind: "edit", status: "completed", path: "a.js", title: "Write a.js" });
    emit("session://stream", { kind: "assistant", text, done: false });
    emit("session://stream", { kind: "assistant", text: "", done: true, messageId: id });
    verified();
  };

  it("continues into queued prompts after a plain run is DONE", async () => {
    setNeuroChatDraft("build the shell");
    await sendNeuroChat("C:/work/os");
    addToQueue("add the start menu");
    await finishTurn("Shell built.\nDONE", "r1");
    await vi.waitFor(() => expect(api.sessionSend).toHaveBeenCalledTimes(2), { timeout: 3000 });
    expect(sentTexts()[1]).toContain("add the start menu");
    expect(sentTexts()[1]).toContain("=== PROMPT QUEUE (item 1 of 1) ===");
    expect(getNeuroChat().queueRunning).toBe(true);
    await finishTurn("Menu added.\nDONE", "r2");
    await vi.waitFor(() => expect(getNeuroChat().queueRunning).toBe(false), { timeout: 3000 });
    expect(getNeuroChat().queue.map((q) => q.status)).toEqual(["done"]);
  });

  it("resume after Stop picks the queue back up and works through it", async () => {
    addToQueue("first task\n---\nsecond task");
    await startQueue();
    expect(sentTexts()[0]).toContain("first task");
    await stopNeuroChat();
    expect(getNeuroChat().queueRunning).toBe(false);
    expect(getNeuroChat().queue.map((q) => q.status)).toEqual(["pending", "pending"]);
    await resumeAutopilot();
    expect(getNeuroChat().queueRunning).toBe(true);
    expect(api.sessionSend).toHaveBeenCalledTimes(2);
    expect(sentTexts()[1]).toContain("first task");
    await finishTurn("First done.\nDONE", "s1m");
    await vi.waitFor(() => expect(api.sessionSend).toHaveBeenCalledTimes(3), { timeout: 3000 });
    expect(sentTexts()[2]).toContain("second task");
    await finishTurn("Second done.\nDONE", "s2m");
    await vi.waitFor(() => expect(getNeuroChat().queueRunning).toBe(false), { timeout: 3000 });
    expect(getNeuroChat().queue.map((q) => q.status)).toEqual(["done", "done"]);
  });
});

describe("Coding Agent: transient CLI trouble does not end autopilot", () => {
  it("retries a rate limit, but stops on a sign-in failure", async () => {
    const saved = [...RETRY_DELAYS_MS];
    RETRY_DELAYS_MS.splice(0, RETRY_DELAYS_MS.length, 20, 20, 20);
    try {
      setNeuroChatDraft("build the shell");
      await sendNeuroChat("C:/work/os");
      emit("session://turn_error", { code: "rate_limited", message: "Rate limit exceeded, try again shortly" });
      expect(getNeuroChat().auto.status).toBe("running");
      await vi.waitFor(() => expect(api.sessionSend).toHaveBeenCalledTimes(2), { timeout: 2000 });
      expect(sentTexts()[1]).toContain("Continue the task");
      emit("session://turn_error", { code: "auth", message: "401 Unauthorized" });
      expect(getNeuroChat().auto.status).toBe("stopped");
    } finally {
      RETRY_DELAYS_MS.splice(0, RETRY_DELAYS_MS.length, ...saved);
    }
  });
});

describe("Coding Agent: thinking that never writes anything", () => {
  it("in an empty folder: lean first step, then one early redirect to a first small file", async () => {
    const fs = await import("@/lib/api/neuroFs");
    vi.mocked(fs.fsList).mockResolvedValue([] as never);
    try {
      setNeuroChatDraft("create a pinball game in this empty folder");
      await sendNeuroChat("C:/work/os");
      expect(sentTexts()[0]).toContain("create a pinball game");
      expect(sentTexts()[0]).not.toContain("=== CODING AGENT TOOLS ===");
      emit("session://stream", { kind: "thought", text: "x".repeat(13_000), done: false });
      await vi.waitFor(() => expect(api.sessionStop).toHaveBeenCalledTimes(1));
      expect(getNeuroChat().items.some((i) => i.text.startsWith("Long planning in an empty folder"))).toBe(true);
      emit("session://turn_marker", { reason: "cancelled" });
      verified();
      await vi.waitFor(() => expect(api.sessionSend).toHaveBeenCalledTimes(2), { timeout: 3000 });
      expect(sentTexts()[1]).toContain("Write the first file now");
      expect(getNeuroChat().auto.status).toBe("running");
      // Only once per request: more long thinking is left alone.
      emit("session://stream", { kind: "thought", text: "y".repeat(30_000), done: false });
      expect(api.sessionStop).toHaveBeenCalledTimes(1);
    } finally {
      vi.mocked(fs.fsList).mockResolvedValue([{ name: "index.html" }] as never);
    }
  });

  it("with existing code: long thinking gets the nudge but is never cut off, and the tool rules follow the request", async () => {
    setNeuroChatDraft("refactor the scoring");
    await sendNeuroChat("C:/work/os");
    expect(sentTexts()[0]!.indexOf("refactor the scoring")).toBeLessThan(sentTexts()[0]!.indexOf("=== CODING AGENT TOOLS ==="));
    emit("session://stream", { kind: "thought", text: "x".repeat(60_000), done: false });
    expect(api.sessionInterject).toHaveBeenCalledTimes(1);
    expect(api.sessionStop).not.toHaveBeenCalled();
  });
});
