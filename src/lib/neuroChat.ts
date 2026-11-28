/**
 * Blackbox Code: the Neurosymbolic Workspace's own chat. An independent Grok
 * Build CLI session (the neural side), separate from the regular chats and
 * from the app's agents feature, with its own model, reasoning level, access
 * level, skills and attached files. The pipeline never changes the model or
 * its reasoning level on its own: it is universal to the CLI.
 *
 * Autopilot (always on): every reply ends with DONE or NEXT: <step>. After
 * each turn (once the app's turn-end verify has run) the panel decides: done
 * → stop and move on to any queued prompt; not done → continue with the next
 * step, fixing verify failures first. There is no turn limit. It pauses only
 * on Stop, or when it is stuck (two turns without progress, or verify failing
 * on the same files after two fixes).
 */

import { useSyncExternalStore } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import * as api from "@/lib/api";
import { isTauri, invoke } from "@/lib/api/host";
import { fsList } from "@/lib/api/neuroFs";
import { neuroMemoryAdd } from "@/lib/api/neuroMemory";
import type { Attachment } from "@/lib/attachments";
import { buildAgentPrompt } from "@/lib/attachments";
import { packAgentPrompt } from "@/lib/contextPackSend";
import { checkSemantic, semanticNotice } from "@/lib/semanticGrounding";
import { providersList } from "@/lib/api/providers";
import { chosenProvider, onProviderListChange, type ProviderRoute } from "@/lib/chosenProviders";
import { enhancePrompt, renderEnhancement } from "@/lib/promptEnhance";
import { debateRequest } from "@/lib/promptDebate";
import { embedPriority, embeddingsActive, ensureEmbedModel } from "@/lib/embeddings";
import { serializeForAgent } from "@/lib/draftDoc";
import {
  GROK_BUILD_MODELS,
  effortUiOptionsForCatalog,
  effortsForModel,
  type EffortOption,
  type EffortUiOption,
  type ModelOption,
} from "@/lib/grokCatalog";
import { LONG_THINK_CHARS, LONG_THINK_NUDGE, impliesDone, parseStatus } from "@/lib/neuroProtocol";
import { failingFiles, noteCodingSession } from "@/lib/neuroTurn";
import { getNeuroWorkspace, tabPath } from "@/lib/neuroWorkspaceStore";
import { playSystemSound } from "@/lib/systemSounds";
import type { PermissionPayload, StreamPayload } from "@/lib/session/types";

export type ChatRole = "user" | "assistant" | "thought" | "tool" | "notice";
export type ChatItem = { id: string; role: ChatRole; text: string; status?: string; streaming?: boolean; /** Context the app added to this message. */ extra?: string[]; /** The request Enhance actually sent. */ enhanced?: { text: string; rounds: number; similarity: number } };
export type PermissionChoice = { optionId: string; label: string; decision: "allow_once" | "allow_session" | "deny" };
export type AutoStatus = "idle" | "running" | "done" | "stopped";
export type AutoRun = {
  task: string | null;
  turns: number;
  idle: number;
  status: AutoStatus;
  next: string | null;
  /** Failing files after the last fix attempt, and how many attempts left them unchanged. */
  failKey?: string;
  failRepeats?: number;
  /** Every NEURO-NEXT step autopilot took, in order (the run's checklist). */
  steps?: string[];
};

type ChatState = {
  sessionId: string | null;
  folder: string | null;
  items: ChatItem[];
  busy: boolean;
  permission: PermissionPayload | null;
  error: string;
  draft: string;
  /** Grok Build model and reasoning level ("" = the model's default). */
  model: string;
  effort: string;
  models: ModelOption[];
  files: Array<{ path: string; name: string }>;
  skills: string[];
  /** Access level (permission policy); "" leaves the app default. */
  policy: string;
  /** Files the agent edited in this session (saved with what a run learned). */
  edited: string[];
  auto: AutoRun;
  /** Add relevant workspace context to user messages (prompt enhancement). */
  enhance: boolean;
  /** Prompt queue for this folder: each item runs in its own session, in order. */
  queue: QueueItem[];
  queueRunning: boolean;
  /** "official" or a custom provider id (Settings > Account > providers). */
  providerId: string;
  providers: CodeProvider[];
  nonce: number;
};

export type CodeProvider = { id: string; name: string; models: Array<{ id: string; name: string }> };

export type QueueStatus = "pending" | "running" | "done" | "failed";
export type QueueFile = { path: string; name: string };
/** A queued prompt; the skills and files attached to it when it was queued go with it when it runs. */
export type QueueItem = { id: string; text: string; status: QueueStatus; note?: string; skills?: string[]; files?: QueueFile[] };

/** Per-turn checkpoint while autopilot runs: ask to wrap up, then stop and continue. */
export const TOOL_WRAP_AT = 60;
export const TOOL_STOP_AT = 100;

const MODEL_KEY = "blackbox-build.code-model";
const EFFORT_KEY = "blackbox-build.code-effort";
const POLICY_KEY = "blackbox-build.code-policy";
const ENHANCE_KEY = "blackbox-build.code-enhance";
const QUEUE_PREFIX = "blackbox-build.queue:";
const PROVIDER_KEY = "blackbox-build.code-provider";
/** Last model picked per provider (`…:official`, `…:<provider id>`). */
const PROVIDER_MODEL_PREFIX = "blackbox-build.code-model:";

function stored(key: string): string {
  try {
    return (typeof localStorage === "undefined" ? null : localStorage.getItem(key)) ?? "";
  } catch {
    return "";
  }
}

function remember(key: string, value: string): void {
  try {
    localStorage.setItem(key, value);
  } catch {
    /* not remembered this time */
  }
}

const IDLE_RUN: AutoRun = { task: null, turns: 0, idle: 0, status: "idle", next: null };

const INITIAL: ChatState = {
  sessionId: null,
  folder: null,
  items: [],
  busy: false,
  permission: null,
  error: "",
  draft: "",
  model: "",
  effort: "",
  models: GROK_BUILD_MODELS,
  files: [],
  skills: [],
  policy: "",
  edited: [],
  auto: IDLE_RUN,
  enhance: true,
  queue: [],
  queueRunning: false,
  providerId: "official",
  providers: [],
  nonce: 0,
};

let state: ChatState = {
  ...INITIAL,
  model: stored(MODEL_KEY),
  // "auto" reasoning was removed: the pipeline never picks the reasoning level.
  effort: stored(EFFORT_KEY) === "auto" ? "" : stored(EFFORT_KEY),
  policy: stored(POLICY_KEY),
  enhance: stored(ENHANCE_KEY) !== "0",
  providerId: stored(PROVIDER_KEY) || "official",
};
const listeners = new Set<() => void>();
/** Folder → CLI session, for this app run: reopening the workspace continues the same session. */
const sessionsByFolder = new Map<string, string>();

/** Connect a Coding Agent session: marked first, so it gets the Coding MCP servers only. */
async function connectCoding(args: Parameters<typeof api.sessionConnect>[0]) {
  await invoke("coding_session_register", { sessionId: args?.sessionId ?? "", cwd: args?.projectPath ?? "" }).catch(() => undefined);
  return api.sessionConnect(args);
}

/** Sessions that already received the Coding Agent tool rules. */
const toolRulesSent = new Set<string>();
const ACT_NOW_PROMPT =
  "Write the first file now: one small runnable file (for a web game, index.html with the core loop working, about 200 lines at most). No art polish, settings or extras yet. Save it, then end with NEXT and the next step.";

const CODING_TOOLS_RULE = [
  "=== CODING AGENT TOOLS ===",
  "Use your built-in file and shell tools and the neuro_* tools (plus any Coding MCP servers listed for this session). Other MCP servers are not part of this workspace: do not call atom__* or other editor tools.",
  "To look at an HTML page, call neuro_snapshot: it renders the page like the app's HTML5 live preview and returns the image. The user watches the same page in the live preview window.",
  "Build, test and lint with neuro_task (the project's own tasks; errors come back as file:line and in the next VERIFY block), and run the build or type check before you say a change is done. Dev servers, watchers and long builds go to neuro_job mode=background: read them with action=output and stop them when done. Never type a password or key into a job.",
  "neuro_usages lists every usage of a symbol, neuro_rename renames one across the workspace safely, neuro_search finds code by meaning.",
  "Desktop app or installer wanted: neuro_package (check, plan, scaffold, build, status) wraps the web app in Tauri and builds an NSIS setup and an MSI on Windows.",
].join("\n");

function toolRules(sid: string): string {
  if (toolRulesSent.has(sid)) return "";
  toolRulesSent.add(sid);
  return `\n\n${CODING_TOOLS_RULE}`;
}

/** The editor's Problems (outline rail) for the open files, sent when the request asks about them. */
function problemsBlock(): string {
  const ws = getNeuroWorkspace();
  const lines: string[] = [];
  for (const tab of ws.tabs) {
    for (const p of ws.problems[tabPath(tab).toLowerCase()] ?? []) lines.push(`${tab.rel}:${p.line} ${p.severity}: ${p.message}`);
  }
  if (!lines.length) return "=== PROBLEMS (editor outline) ===\nThe editor shows no problems in the open files.";
  return `=== PROBLEMS (editor outline) ===\n${lines.slice(0, 40).join("\n")}${lines.length > 40 ? `\n(+${lines.length - 40} more)` : ""}\nFix them in place; the editor re-checks every file you change.`;
}

/** The chat view keeps its newest entries (long autopilot / queue runs add thousands); the CLI session keeps everything. */
const MAX_ITEMS = 400;
const KEEP_ITEMS = 250;
const MAX_ITEM_CHARS = 80_000;
const TRIM_NOTE = "Earlier messages were cleared from this view to save memory (the CLI session still has them).";

function boundItems(items: ChatItem[]): ChatItem[] {
  let out = items;
  if (out.length > MAX_ITEMS) {
    out = [notice(TRIM_NOTE), ...out.slice(-KEEP_ITEMS).filter((i) => i.text !== TRIM_NOTE)];
  }
  const last = out[out.length - 1];
  if (last && last.text.length > MAX_ITEM_CHARS) out = [...out.slice(0, -1), { ...last, text: `…${last.text.slice(-MAX_ITEM_CHARS)}` }];
  return out;
}

function set(next: Partial<ChatState>): void {
  state = { ...state, ...next, nonce: state.nonce + 1 };
  if (state.items.length > MAX_ITEMS || (state.items.at(-1)?.text.length ?? 0) > MAX_ITEM_CHARS) state = { ...state, items: boundItems(state.items) };
  for (const l of listeners) l();
}

const fold = (p: string) => p.replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
const base = (p: string) => p.replace(/\\/g, "/").replace(/\/+$/, "").split("/").pop() || p;
let seq = 0;
const uid = (prefix: string) => `${prefix}-${Date.now().toString(36)}-${(seq++).toString(36)}`;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

function notice(text: string): ChatItem {
  return { id: uid("notice"), role: "notice", text };
}

export function getNeuroChat(): ChatState {
  return state;
}

/** Sessions this panel owns (the app's gate UI leaves their approvals to the panel). */
export function isNeuroChatSession(sessionId: string): boolean {
  return state.sessionId === sessionId || [...sessionsByFolder.values()].includes(sessionId);
}

/** Tests only. */
export function resetNeuroChat(): void {
  state = { ...INITIAL };
  sessionsByFolder.clear();
  resetTurn();
  lastDoneMessageId = null;
  pendingPrefs = {};
  toolRulesSent.clear();
  thinkHalted = false;
  thinkRescues = 0;
  turnGreenfield = false;
  for (const l of listeners) l();
}

export function setNeuroChatDraft(draft: string): void {
  set({ draft });
}

/** Workspace hand-offs (Ask agent, plans, failed checks) land in this chat's input. */
export function insertIntoNeuroChat(text: string): void {
  if (!text.trim()) return;
  set({ draft: state.draft.trim() ? `${state.draft.replace(/\s+$/, "")}\n\n${text}` : text });
}

export function setEnhance(on: boolean): void {
  remember(ENHANCE_KEY, on ? "1" : "0");
  set({ enhance: on });
}

async function isEmptyFolder(folder: string): Promise<boolean> {
  try {
    const items = await fsList(folder);
    return items.filter((i) => !i.name.startsWith(".")).length === 0;
  } catch {
    return false;
  }
}

/* ------------------------------------------------------------------ */
/* Per-turn state (feeds autopilot)                                    */
/* ------------------------------------------------------------------ */

let thinkSinceTool = 0;
let nudged = false;
/** The turn was stopped for thinking too long without writing; the next prompt asks for files. */
let thinkHalted = false;
let thinkRescues = 0;
/** The current send is into an empty folder (its first step is a small file on disk). */
let turnGreenfield = false;
/** Empty folder only: past this much thinking with no tool call, redirect once to the first small file (the interjection never reaches a model that calls no tools, and stopping a turn elsewhere throws its reasoning away). */
const GREENFIELD_THINK_CHARS = 12_000;
let turnText = "";
let turnEdits = 0;
let turnTools = 0;
let lastReason = "";
let lastTurnEnd = 0;
let doneSeen = false;
let doneTimer: ReturnType<typeof setTimeout> | null = null;
/** The message id of the last turn that ended. */
let lastDoneMessageId: string | null = null;
/** When this turn's prompt actually went to the CLI (0: none in flight). Packing comes before it. */
let promptSentAt = 0;
/** The last stream or tool event of this session. */
let lastEventAt = 0;
/** A quiet turn is checked against the host this long after its last event. */
const TURN_QUIET_MS = 15_000;
let turnWatch: ReturnType<typeof setInterval> | null = null;
/** The workspace folder's app project (model / reasoning prefs are saved against it). */
let sessionProjectId: string | null = null;
/** Model / reasoning / access changes made during a turn, applied when it ends. */
let pendingPrefs: { model?: boolean; effort?: boolean; policy?: boolean } = {};
/** Following Settings' provider list (installed once). */
let providerFollow: (() => void) | null = null;

function resetTurn(): void {
  thinkSinceTool = 0;
  nudged = false;
  appStopped = false;
  toolWrapAsked = false;
  turnText = "";
  turnEdits = 0;
  turnTools = 0;
  lastReason = "";
  doneSeen = false;
  if (doneTimer) {
    clearTimeout(doneTimer);
    doneTimer = null;
  }
}

function noteThinking(chars: number): void {
  thinkSinceTool += chars;
  const sid = state.sessionId;
  if (!sid || !state.busy) return;
  if (!nudged && thinkSinceTool >= LONG_THINK_CHARS) {
    nudged = true;
    void api
      .sessionInterject(LONG_THINK_NUDGE, null, null, sid)
      .then(() => {
        set({ items: [...state.items, notice("Long thinking without changes: steered Blackbox Code to start writing files.")] });
      })
      .catch(() => {
        /* the turn may have just ended */
      });
  }
  // The CLI delivers an interjection only between tool calls, so a model that keeps
  // thinking without ever calling a tool never sees the nudge. Past this, stop the
  // turn and ask it to write the files (at most twice per request).
  if (turnGreenfield && thinkSinceTool >= GREENFIELD_THINK_CHARS && !thinkHalted && thinkRescues < 1) {
    thinkRescues++;
    set({ items: [...state.items, notice("Long planning in an empty folder: redirected Blackbox Code to put a first small file on disk.")] });
    void haltTurn("think");
  }
}

/** Outside a running task, re-prompt directly once the stopped turn has ended (a running task does it in decide()). */
function scheduleThinkRescue(): void {
  if (state.auto.status === "running") return;
  let tries = 0;
  const tick = () => {
    if (!thinkHalted) return;
    if (state.busy && tries++ < 15) {
      setTimeout(tick, 600);
      return;
    }
    thinkHalted = false;
    const folder = state.folder;
    if (folder && !state.busy) void sendPrompt(folder, ACT_NOW_PROMPT, { auto: true });
  };
  setTimeout(tick, 600);
}

/* ------------------------------------------------------------------ */
/* Model, reasoning, access, files, skills                             */
/* ------------------------------------------------------------------ */

export function currentModel(s: ChatState = state): ModelOption | null {
  return s.models.find((m) => m.id === s.model) ?? s.models.find((m) => m.isDefault) ?? s.models[0] ?? null;
}

export function effortChoices(s: ChatState = state): EffortOption[] {
  return effortsForModel(currentModel(s));
}

/** Low · Medium · High · Extra high: the main chat's ladder, mapped to this model's spawn ids. */
export function effortSlots(s: ChatState = state): EffortUiOption[] {
  return effortUiOptionsForCatalog(effortsForModel(currentModel(s)));
}

/** The model's own default reasoning level (what the CLI uses when none is set). */
export function defaultEffort(s: ChatState = state): string {
  const list = effortsForModel(currentModel(s));
  return list.find((e) => e.isDefault)?.id ?? list[list.length - 1]?.id ?? "";
}

/**
 * The provider chosen in Settings (Account: Grok Build, or the custom provider
 * in use) is the only one this panel offers, with the models chosen for it
 * there. When Settings chooses another provider, or drops the model in use,
 * the panel moves to the chosen provider: the model last used with it, else
 * its own request model.
 */
function applyProviders(route: ProviderRoute | null): void {
  if (!route) return; // not listed yet: keep the panel as it is
  const chosen = chosenProvider(route);
  set({ providers: chosen ? [{ id: chosen.id, name: chosen.name, models: chosen.models }] : [] });
  const id = state.providerId || "official";
  if (!chosen) {
    if (id === "official") return;
    const last = stored(PROVIDER_MODEL_PREFIX + "official");
    const fallback = state.models.find((m) => m.id === last) ?? state.models.find((m) => m.isDefault) ?? state.models[0];
    if (fallback) void setNeuroChatModel(fallback.id, "official");
    else {
      remember(PROVIDER_KEY, "official");
      set({ providerId: "official", model: "" });
    }
    return;
  }
  if (id === chosen.id && chosen.models.some((m) => m.id === state.model)) return;
  const last = stored(PROVIDER_MODEL_PREFIX + chosen.id);
  const model = chosen.models.find((m) => m.id === last) ?? chosen.models.find((m) => m.id === chosen.model) ?? chosen.models[0]!;
  void setNeuroChatModel(model.id, chosen.id);
}

/** Settings lists the providers again after every add, edit, delete or activate: follow it. */
function followProviders(): void {
  if (!providerFollow) providerFollow = onProviderListChange(applyProviders);
}

async function loadProviders(): Promise<void> {
  followProviders();
  try {
    applyProviders((await providersList()) ?? null);
  } catch {
    /* official models only */
  }
}

/** The label of the model in use (official catalog or a custom provider's). */
export function currentModelLabel(s: ChatState = state): string {
  if (s.providerId && s.providerId !== "official") {
    const p = s.providers.find((x) => x.id === s.providerId);
    const m = p?.models.find((x) => x.id === s.model);
    return m ? `${m.name} (${p!.name})` : s.model;
  }
  return currentModel(s)?.label ?? s.model;
}

/** Live Grok Build catalog (falls back to the built-in list), plus custom providers. */
export async function loadNeuroChatModels(): Promise<void> {
  if (!isTauri()) return;
  void loadProviders();
  try {
    const res = await api.modelsListAvailable();
    if (!res?.models?.length) return;
    const models: ModelOption[] = res.models.map((m) => ({
      id: m.id,
      label: m.label || m.id,
      source: m.source,
      isDefault: m.isDefault || m.id === res.defaultModelId,
      // Backfill from the built-in catalog (official Grok models: 500k) when the live list omits it.
      contextWindow: m.contextWindow ?? GROK_BUILD_MODELS.find((b) => b.id === m.id)?.contextWindow ?? null,
      ...((m as { reasoningEfforts?: EffortOption[] }).reasoningEfforts
        ? { reasoningEfforts: (m as { reasoningEfforts?: EffortOption[] }).reasoningEfforts }
        : {}),
    }));
    set({ models });
  } catch {
    /* keep the built-in list */
  }
}

export async function setNeuroChatModel(modelId: string, providerId = "official"): Promise<void> {
  remember(MODEL_KEY, modelId);
  remember(PROVIDER_KEY, providerId);
  remember(PROVIDER_MODEL_PREFIX + (providerId || "official"), modelId);
  set({ providerId });
  const slots = effortUiOptionsForCatalog(effortsForModel(state.models.find((m) => m.id === modelId) ?? null));
  const effort = !state.effort || slots.some((o) => o.spawnId === state.effort) ? state.effort : "";
  set({ model: modelId, effort });
  await applySessionPrefs({ model: true, effort: effort !== "" });
}

/** "" = the model's default reasoning level. */
export async function setNeuroChatEffort(effort: string): Promise<void> {
  remember(EFFORT_KEY, effort);
  set({ effort });
  if (effort) await applySessionPrefs({ effort: true });
}

export async function setNeuroChatPolicy(policy: string): Promise<void> {
  remember(POLICY_KEY, policy);
  set({ policy });
  if (policy) await applySessionPrefs({ policy: true });
}

/**
 * Apply model / reasoning / access to this panel's CLI session. The host
 * applies a model change only to its live session, so the panel makes its
 * session live first (sessionConnect, as the app does for Kanban and
 * automations), then applies with the folder's project. During a turn the
 * change is queued and applied when the turn ends, before the next step.
 */
async function applySessionPrefs(what: { model?: boolean; effort?: boolean; policy?: boolean }, opts: { evenIfBusy?: boolean } = {}): Promise<void> {
  const sid = state.sessionId;
  const folder = state.folder;
  if (!sid || !folder) return; // a new session picks the choices up when it is created
  if (state.busy && !opts.evenIfBusy) {
    pendingPrefs = { ...pendingPrefs, ...what };
    set({ items: [...state.items, notice("Change queued: it applies when this turn ends, before the next step.")] });
    return;
  }
  try {
    await connectCoding({ projectPath: folder, sessionId: sid, mode: "agent" });
    const modelId = state.model || currentModel()?.id;
    const providerId = state.providerId || "official";
    // The host compares the route with the one this session runs on: a different
    // provider (to or from Grok Build) respawns it there, the same one just sets the model.
    if (what.model && modelId) {
      await api.composerPrefsSet({ sessionId: sid, projectId: sessionProjectId, modelId, effort: state.effort || null, providerId });
    }
    if (what.effort && state.effort) await api.composerPrefsSet({ sessionId: sid, projectId: sessionProjectId, effort: state.effort });
    if (what.policy && state.policy) await api.sessionSetPolicy(state.policy, { sessionId: sid });
    pendingPrefs = {};
    if (what.model || what.effort) {
      set({ items: [...state.items, notice(`Now using ${currentModelLabel()}${state.effort ? ` · reasoning ${state.effort}` : ""}.`)] });
    }
  } catch (e) {
    set({ error: errText(e) });
  }
}

/* ------------------------------------------------------------------ */
/* Prompt queue                                                        */
/* ------------------------------------------------------------------ */

function loadQueue(folder: string): QueueItem[] {
  try {
    const raw = stored(QUEUE_PREFIX + fold(folder));
    const list = raw ? (JSON.parse(raw) as QueueItem[]) : [];
    if (!Array.isArray(list)) return [];
    return list
      .filter((i) => i && typeof i.text === "string")
      .map((i) => {
        const skills = Array.isArray(i.skills) ? i.skills.filter((s): s is string => typeof s === "string" && !!s) : [];
        const files = Array.isArray(i.files) ? i.files.filter((f) => f && typeof f.path === "string" && !!f.path) : [];
        const clean: QueueItem = { id: i.id, text: i.text, status: i.status, note: i.note };
        if (skills.length) clean.skills = skills;
        if (files.length) clean.files = files.map((f) => ({ path: f.path, name: typeof f.name === "string" && f.name ? f.name : f.path }));
        // An item that was running when the app closed is run again.
        return clean.status === "running" ? { ...clean, status: "pending" as const } : clean;
      });
  } catch {
    return [];
  }
}

/** Set the queue and cache it for this folder (survives restarts). */
function setQueue(queue: QueueItem[], extra: Partial<ChatState> = {}): void {
  set({ queue, ...extra });
  if (state.folder) remember(QUEUE_PREFIX + fold(state.folder), JSON.stringify(queue));
}

/**
 * Add prompts; a line containing only --- separates several prompts. The skills
 * and files attached to the draft go with every prompt made from it, and are
 * sent with it when it runs. Returns how many were added.
 */
export function addToQueue(text: string, attached: { skills?: readonly string[]; files?: readonly QueueFile[] } = {}): number {
  const prompts = text
    .split(/^\s*-{3,}\s*$/m)
    .map((p) => p.trim())
    .filter(Boolean);
  if (!prompts.length) return 0;
  const skills = attached.skills?.filter(Boolean) ?? [];
  const files = (attached.files ?? []).filter((f) => !!f.path).map((f) => ({ path: f.path, name: f.name || f.path }));
  const item = (p: string): QueueItem => {
    const q: QueueItem = { id: uid("q"), text: p, status: "pending" };
    if (skills.length) q.skills = [...skills];
    if (files.length) q.files = files.map((f) => ({ ...f }));
    return q;
  };
  setQueue([...state.queue, ...prompts.map(item)]);
  return prompts.length;
}

/** Queue the draft with the skills and files attached to it; the composer starts clean. */
export function addDraftToQueue(): void {
  if (addToQueue(state.draft, { skills: state.skills, files: state.files })) set({ draft: "", skills: [], files: [] });
}

/** The item the agent is working on right now (not one a Stop or a pause left behind). */
function inProgress(i: QueueItem): boolean {
  return i.status === "running" && (state.queueRunning || state.busy);
}

export function removeFromQueue(id: string): void {
  setQueue(state.queue.filter((i) => i.id !== id || inProgress(i)));
}

export function moveInQueue(id: string, delta: -1 | 1): void {
  const q = [...state.queue];
  const at = q.findIndex((i) => i.id === id);
  const to = at + delta;
  if (at === -1 || to < 0 || to >= q.length) return;
  [q[at], q[to]] = [q[to]!, q[at]!];
  setQueue(q);
}

export function editQueueItem(id: string, text: string): void {
  if (!text.trim()) return;
  setQueue(state.queue.map((i) => (i.id === id && !inProgress(i) ? { ...i, text: text.trim() } : i)));
}

export function retryQueueItem(id: string): void {
  setQueue(state.queue.map((i) => (i.id === id && i.status === "failed" ? { ...i, status: "pending", note: undefined } : i)));
}

export function clearFinishedQueue(): void {
  setQueue(state.queue.filter((i) => i.status === "pending" || i.status === "running"));
}

/** Work through the pending prompts, each in its own session. */
export async function startQueue(): Promise<void> {
  if (!state.folder || state.busy || state.queueRunning) return;
  if (!state.queue.some((i) => i.status === "pending")) return;
  set({ queueRunning: true });
  await runNextQueueItem();
}

/** Finish the current item, then stop. */
export function pauseQueue(): void {
  set({ queueRunning: false, items: [...state.items, notice("Queue paused: the current item finishes, then it stops.")] });
}

/** The symbolic queue context for an item: its place, what earlier sessions finished, what remains. */
export function queuePrompt(queue: QueueItem[], index: number): string {
  const item = queue[index]!;
  const done = queue.filter((i) => i.status === "done");
  const remaining = queue.filter((i, j) => j > index && i.status === "pending").length;
  const lines = [`=== PROMPT QUEUE (item ${index + 1} of ${queue.length}) ===`];
  if (done.length) lines.push(`Finished earlier in this queue: ${done.slice(-6).map((d) => `"${d.text.replace(/\s+/g, " ").slice(0, 80)}"`).join("; ")}`);
  lines.push(`${remaining} more queued after this one. Do this item only, completely, then end with DONE.`);
  return `${item.text}\n\n${lines.join("\n")}`;
}

async function runNextQueueItem(): Promise<void> {
  const folder = state.folder;
  if (!folder || !state.queueRunning) return;
  const index = state.queue.findIndex((i) => i.status === "pending");
  if (index === -1) {
    const done = state.queue.filter((i) => i.status === "done").length;
    const failed = state.queue.filter((i) => i.status === "failed").length;
    set({ queueRunning: false, items: [...state.items, notice(`✓ Queue finished: ${done} done${failed ? `, ${failed} failed` : ""}.`)] });
    playSystemSound("boot");
    return;
  }
  const item = state.queue[index]!;
  // A fresh run per item, in the same session.
  resetTurn();
  setQueue(
    state.queue.map((i) => (i.id === item.id ? { ...i, status: "running", note: undefined } : i)),
    {
      edited: [],
      auto: { task: item.text, turns: 0, idle: 0, status: "running", next: null, steps: [] },
      items: [...state.items, notice(`Queue ${index + 1}/${state.queue.length}`)],
    },
  );
  await sendPrompt(folder, queuePrompt(state.queue, index), { auto: false, queue: true, skills: item.skills, files: item.files });
}

/**
 * A queue item's run ended while the queue is not running (paused, or
 * stopped): record the outcome without moving on. A Stop puts the item back
 * as pending, so it can run again, move or be removed. True when one was running.
 */
function settleQueueItem(status: QueueStatus, note: string): boolean {
  if (!state.queue.some((i) => i.status === "running")) return false;
  setQueue(state.queue.map((i) => (i.status === "running" ? { ...i, status, note: status === "pending" ? "stopped" : note } : i)));
  return true;
}

/** Record the running item's outcome and move on to the next one. */
function finishQueueItem(status: "done" | "failed", note: string): void {
  setQueue(state.queue.map((i) => (i.status === "running" ? { ...i, status, note } : i)), {
    auto: { ...state.auto, status: status === "done" ? "done" : "stopped" },
    items: [...state.items, notice(status === "done" ? note : `Queue item failed: ${note}`)],
  });
  setTimeout(() => void runNextQueueItem(), 800);
}

/** After a run ends on its own, carry on with any queued prompts. */
function continueIntoQueue(): void {
  if (state.queueRunning || !state.queue.some((i) => i.status === "pending")) return;
  set({ queueRunning: true, items: [...state.items, notice("Continuing with the prompt queue.")] });
  setTimeout(() => void runNextQueueItem(), 800);
}

/**
 * Resume: an interrupted queue item (Stop puts it back as pending) restarts
 * the queue; an interrupted plain run continues where it left off, and the
 * queue follows it when prompts are waiting.
 */
export async function resumeAutopilot(): Promise<void> {
  const folder = state.folder;
  if (!folder || state.busy) return;
  const pending = state.queue.some((i) => i.status === "pending");
  const runIsQueueItem = !!state.auto.task && state.queue.some((i) => i.status === "pending" && i.text === state.auto.task);
  const runUnfinished = !!state.auto.task && state.auto.status === "stopped";
  if (runUnfinished && !runIsQueueItem) {
    set({ queueRunning: pending, auto: { ...state.auto, status: "running", idle: 0 } });
    const next = state.auto.next;
    await sendPrompt(folder, next ? `Continue the task. Next step: ${next}` : "Continue the task from where you stopped.", { auto: true });
    return;
  }
  if (pending) {
    set({ queueRunning: true, items: [...state.items, notice("Resuming the prompt queue.")] });
    await runNextQueueItem();
  }
}

export function addNeuroChatFiles(paths: string[]): void {
  const files = [...state.files];
  for (const p of paths) {
    if (!p || files.some((f) => f.path.toLowerCase() === p.toLowerCase())) continue;
    files.push({ path: p, name: base(p) });
  }
  set({ files });
}

export function removeNeuroChatFile(path: string): void {
  set({ files: state.files.filter((f) => f.path !== path) });
}

export function toggleNeuroChatSkill(name: string): void {
  set({ skills: state.skills.includes(name) ? state.skills.filter((s) => s !== name) : [...state.skills, name] });
}

/* ------------------------------------------------------------------ */
/* Host events for this session only                                   */
/* ------------------------------------------------------------------ */

function onStream(p: StreamPayload): void {
  if (!state.sessionId || p.sessionId !== state.sessionId) return;
  lastEventAt = Date.now();
  if (p.text) noteActivity();
  if (p.kind === "thought" && p.text) noteThinking(p.text.length);
  const role: ChatRole = p.kind === "thought" ? "thought" : "assistant";
  if (role === "assistant" && p.text) {
    turnText += p.text;
    if (!doneSeen && /done|complete/i.test(p.text) && parseStatus(turnText).done && state.auto.status === "running") {
      doneSeen = true;
      // Grace for the turn to end on its own; otherwise stop the worker.
      doneTimer = setTimeout(() => {
        doneTimer = null;
        if (state.busy) void haltTurn("done");
      }, 6000);
    }
  }
  const items = [...state.items];
  if (p.text) {
    const last = items[items.length - 1];
    const freshThought = role === "thought" && (p.thoughtPhase === "open" || p.thoughtPhase === "new");
    if (last && last.role === role && last.streaming && !freshThought) {
      items[items.length - 1] = { ...last, text: last.text + p.text };
    } else {
      items.push({ id: uid(role), role, text: p.text, streaming: true });
    }
  }
  if (p.done) {
    for (let i = 0; i < items.length; i++) if (items[i]!.streaming) items[i] = { ...items[i]!, streaming: false };
  }
  set({ items });
  // The CLI's prompt returned: the turn is over (turn_marker only fires for cancels).
  // The host folds the turn's last text into its final done, so done ends the turn
  // whatever it carries (text, a thought, or nothing).
  if (p.done) endTurnFromHost((p as { messageId?: string | null }).messageId ?? null);
}

/**
 * The host says this turn is over. A repeat of the last done (same message), or
 * one that arrives before this turn's prompt went out or right after it with
 * nothing produced yet, is not this turn's end.
 */
function endTurnFromHost(mid: string | null): void {
  if (!state.busy || !promptSentAt) return;
  const repeat = mid !== null && mid === lastDoneMessageId;
  const tooSoon = Date.now() - promptSentAt < 1200 && !turnText && turnTools === 0;
  if (repeat || tooSoon) return;
  lastDoneMessageId = mid;
  onTurnMarker({ sessionId: state.sessionId ?? undefined, reason: "end_turn" });
}

/** The host's snapshot of this session: back to ready means the turn ended (even without a done). */
function onSessionSnapshot(s: { sessionId?: string | null; state?: string | null }): void {
  if (!state.sessionId || s.sessionId !== state.sessionId) return;
  if (s.state !== "ready" && s.state !== "idle") return;
  if (!state.busy || !promptSentAt) return;
  if (Date.now() - promptSentAt < 1500 && !turnText && turnTools === 0) return;
  onTurnMarker({ sessionId: state.sessionId, reason: "end_turn" });
}

/** Last resort: a turn that has gone quiet is checked with the host, and ended when the host says it is not running. */
function watchTurn(): void {
  if (turnWatch) return;
  turnWatch = setInterval(() => {
    const sid = state.sessionId;
    if (!sid || !state.busy || !promptSentAt) {
      stopTurnWatch();
      return;
    }
    if (Date.now() - lastEventAt < TURN_QUIET_MS) return;
    void invoke<boolean | null>("session_turn_busy", { sessionId: sid })
      .then((busy) => {
        if (busy === false && state.busy && state.sessionId === sid && Date.now() - lastEventAt >= TURN_QUIET_MS) {
          onTurnMarker({ sessionId: sid, reason: "end_turn" });
        }
      })
      .catch(() => undefined);
  }, 5_000);
}

function stopTurnWatch(): void {
  if (turnWatch) clearInterval(turnWatch);
  turnWatch = null;
}

type ToolEvent = { sessionId?: string; toolCallId?: string; title?: string | null; kind?: string | null; status?: string | null; path?: string | null };
const EDIT_KIND = /edit|write|replace|patch|create|apply/i;

function onTool(p: ToolEvent): void {
  if (!state.sessionId || p.sessionId !== state.sessionId || !p.toolCallId) return;
  lastEventAt = Date.now();
  noteActivity();
  // Work after NEURO-DONE: the task is done, stop the worker now.
  if (doneSeen && state.busy && (p.status === "pending" || p.status === "in_progress")) void haltTurn("done");
  thinkSinceTool = 0;
  if (p.status === "completed" || p.status === "failed") {
    turnTools++;
    checkpointTurn();
  }
  const label = (p.title || p.kind || "tool").replace(/\s+/g, " ").slice(0, 140);
  if (p.status === "completed" && (EDIT_KIND.test(p.kind ?? "") || EDIT_KIND.test(p.title ?? ""))) {
    turnEdits++;
    if (p.path && !state.edited.includes(p.path)) state = { ...state, edited: [...state.edited, p.path] };
  }
  const id = `tool:${p.toolCallId}`;
  const text = [label, p.path ? `· ${p.path}` : ""].filter(Boolean).join(" ");
  const items = [...state.items];
  const at = items.findIndex((i) => i.id === id);
  const item: ChatItem = { id, role: "tool", text, status: p.status ?? undefined };
  if (at === -1) items.push(item);
  else items[at] = { ...items[at]!, ...item, text: item.text || items[at]!.text };
  set({ items });
}

function onTurnMarker(p: { sessionId?: string; reason?: string | null; stopReason?: string | null }): void {
  if (!state.sessionId || p.sessionId !== state.sessionId) return;
  if (haltTimer) {
    clearTimeout(haltTimer);
    haltTimer = null;
  }
  if (doneTimer) {
    clearTimeout(doneTimer);
    doneTimer = null;
  }
  lastTurnEnd = Date.now();
  promptSentAt = 0;
  stopTurnWatch();
  thinkSinceTool = 0;
  const items = state.items.map((i) => (i.streaming ? { ...i, streaming: false } : i));
  const reason = String(p.reason ?? p.stopReason ?? "");
  lastReason = reason;
  if (reason && !/end_turn|completed|done|stop_sequence/i.test(reason)) {
    items.push(notice(`Turn ended: ${reason.replace(/_/g, " ")}`));
  }
  set({ items, busy: false, permission: null });
  // A user stop or an unrequested turn being stopped is not something to continue from.
  if (haltReason !== "user" && haltReason !== "unrequested") scheduleDecision(state.sessionId);
  haltReason = null;
}

/** Turn errors, hard stalls and empty runs end the turn and pause autopilot. */
function onTurnTrouble(text: string, p: { sessionId?: string }): void {
  if (!state.sessionId || p.sessionId !== state.sessionId) return;
  resetTurn();
  const items = state.items.map((i) => (i.streaming ? { ...i, streaming: false } : i));
  items.push(notice(text));
  const folder = state.folder;
  if (folder && state.auto.status === "running" && troubleRetries < RETRY_DELAYS_MS.length && !NOT_TRANSIENT.test(text)) {
    const wait = RETRY_DELAYS_MS[troubleRetries++]!;
    items.push(notice(`Retrying in ${Math.max(1, Math.round(wait / 1000))}s (attempt ${troubleRetries} of ${RETRY_DELAYS_MS.length}).`));
    set({ items, busy: false, permission: null });
    if (retryTimer) clearTimeout(retryTimer);
    retryTimer = setTimeout(() => {
      retryTimer = null;
      if (state.auto.status !== "running" || state.busy || state.folder !== folder) return;
      const next = state.auto.next;
      void sendPrompt(folder, next ? `Continue the task. Next step: ${next}` : "Continue the task from where you stopped.", { auto: true });
    }, wait);
    return;
  }
  set({ items, busy: false, permission: null, auto: state.auto.status === "running" ? { ...state.auto, status: "stopped" } : state.auto });
  if (state.queueRunning) finishQueueItem("failed", text);
  else settleQueueItem("failed", text);
}

function onPermission(p: PermissionPayload): void {
  if (!state.sessionId || p.sessionId !== state.sessionId) return;
  set({ permission: p });
  playSystemSound("settings-open");
}

function onAskUser(p: { sessionId?: string }): void {
  if (!state.sessionId || p.sessionId !== state.sessionId) return;
  set({ items: [...state.items, notice("The CLI asked a question this panel cannot show. Stop the turn and ask it to continue without questions.")] });
}

/* ------------------------------------------------------------------ */
/* Autopilot                                                           */
/* ------------------------------------------------------------------ */

/** The app stopped the turn itself (tool budget, done, long thinking): not the user's Stop. */
let appStopped = false;

/** Counts the user's Stops: a prompt still being prepared when Stop comes is never sent. */
let userStops = 0;

type HaltReason = "user" | "budget" | "unrequested" | "done" | "think";
let haltReason: HaltReason | null = null;
let haltTimer: ReturnType<typeof setTimeout> | null = null;
let toolWrapAsked = false;

/**
 * The one stop path, used by the Stop button and by autopilot alike: stop the
 * CLI turn, and never leave the panel "working…" if the CLI does not confirm.
 */
async function haltTurn(why: HaltReason): Promise<void> {
  const sid = state.sessionId;
  if (!sid) {
    set({ busy: false });
    return;
  }
  haltReason = why;
  if (why === "budget" || why === "done" || why === "think") appStopped = true;
  if (why === "think") {
    thinkHalted = true;
    scheduleThinkRescue();
  }
  try {
    await api.sessionStop(sid);
  } catch (e) {
    set({ error: errText(e) });
  }
  if (haltTimer) clearTimeout(haltTimer);
  haltTimer = setTimeout(() => {
    haltTimer = null;
    if (state.busy && state.sessionId === sid) onTurnMarker({ sessionId: sid, reason: "stopped" });
  }, 8000);
  if (why === "user") set({ busy: false });
}

/** A turn this panel did not send (the CLI woke itself, e.g. a background task finished). */
function noteActivity(): void {
  if (state.busy || Date.now() - lastTurnEnd < 1500) return;
  resetTurn();
  promptSentAt = Date.now();
  watchTurn();
  set({ busy: true });
  if (state.auto.task && state.auto.status !== "running") {
    set({ items: [...state.items, notice("The CLI started a turn on its own after the task was finished (a background task ended): stopping it.")] });
    void haltTurn("unrequested");
  }
}

/** Long turns checkpoint: wrap up at TOOL_WRAP_AT tool calls, stop and continue at TOOL_STOP_AT. */
function checkpointTurn(): void {
  const sid = state.sessionId;
  if (!sid || !state.busy || state.auto.status !== "running") return;
  if (turnTools >= TOOL_STOP_AT && !appStopped) {
    set({ items: [...state.items, notice(`${turnTools} tool calls this turn: checkpointing (stop, then continue).`)] });
    void haltTurn("budget");
    return;
  }
  if (turnTools >= TOOL_WRAP_AT && !toolWrapAsked) {
    toolWrapAsked = true;
    void api
      .sessionInterject(
        `Blackbox Code: ${turnTools} tool calls this turn. Finish the step you are on (complete code), then end with NEXT: <next step> or DONE. The app continues from there.`,
        null,
        null,
        sid,
      )
      .catch(() => {
        /* the turn may have just ended */
      });
  }
}

/** Agent C's half of the loop: write the outcome back so the next attempt starts from it. */
async function learnOutcome(kind: "solution" | "failure", detail: string): Promise<void> {
  const task = state.auto.task?.trim();
  if (!task || !state.folder) return;
  const files = [...new Set(state.edited)].slice(0, 8);
  const last = [...state.items].reverse().find((i) => i.role === "assistant")?.text.replace(/\s+/g, " ").slice(0, 240) ?? "";
  const content =
    kind === "solution"
      ? `Solved: ${task.slice(0, 220)}${files.length ? ` (changed ${files.join(", ")})` : ""}${last ? `. ${last}` : ""}`
      : `Did not finish: ${task.slice(0, 220)}. ${detail}`;
  const words = (task.toLowerCase().match(/[a-z][a-z0-9_-]{3,}/g) ?? []).slice(0, 8);
  const stems = files.map((f) => base(f).replace(/\.[^.]+$/, "").toLowerCase());
  const tags = [...new Set([...words, ...stems])].slice(0, 10);
  try {
    await neuroMemoryAdd({
      type: kind,
      content: content.slice(0, 600),
      tags,
      metadata: { source: "blackbox-code", files, turns: state.auto.turns },
      project: state.folder,
    });
    set({
      items: [
        ...state.items,
        notice(
          kind === "solution"
            ? "Learned: saved as a solution the planner will reuse next time."
            : "Learned: saved what did not work, so the critic warns about it next time.",
        ),
      ],
    });
  } catch {
    /* memory unavailable: nothing lost but the lesson */
  }
}

let decideTimer: ReturnType<typeof setTimeout> | null = null;
let deciding = false;
/** Transient CLI trouble during autopilot (rate limits, stalls, empty runs, network) is retried. */
export const RETRY_DELAYS_MS = [5000, 15000, 40000];
let troubleRetries = 0;
let retryTimer: ReturnType<typeof setTimeout> | null = null;
const NOT_TRANSIENT = /unauthori|forbidden|\b40[13]\b|quota|billing|credit|invalid model|model not found|not supported|permission denied|sign.?in|log.?in/i;

/** Decide once the app's turn-end verify has run (bb:neuro-turn), or after a short wait. */
function scheduleDecision(sid: string | null): void {
  if (!sid || state.auto.status !== "running") return;
  if (decideTimer) clearTimeout(decideTimer);
  decideTimer = setTimeout(() => void decide(sid), 4000);
}

function onVerified(e: Event): void {
  const sid = (e as CustomEvent<{ sessionId?: string }>).detail?.sessionId;
  if (!sid || sid !== state.sessionId || !decideTimer) return;
  clearTimeout(decideTimer);
  decideTimer = null;
  void decide(sid);
}

function pause(status: "done" | "stopped", text: string): void {
  playSystemSound(status === "done" ? "boot" : "settings-exit");
  set({ auto: { ...state.auto, status }, items: [...state.items, notice(text)] });
}

/** Exported for tests: what autopilot does after a turn. */
export function nextAutopilotStep(input: {
  text: string;
  edits: number;
  failing: Array<{ path: string }>;
  reason: string;
  run: AutoRun;
}): { action: "done" | "stop" | "continue"; note: string; prompt?: string; idle: number; failKey?: string; failRepeats?: number } {
  if (/cancel/i.test(input.reason)) return { action: "stop", note: "Stopped.", idle: input.run.idle };
  const parsed = parseStatus(input.text);
  // No status line and nothing edited, but the reply says it is finished: that is DONE, not an idle turn.
  const status = !parsed.done && !parsed.next && input.edits === 0 && impliesDone(input.text) ? { done: true, next: null } : parsed;
  if (status.done) {
    const left = input.failing.length ? ` Verify still reports problems in ${input.failing.map((f) => f.path).join(", ")}; have a look.` : "";
    return { action: "done", note: `✓ Done.${left}`, idle: 0 };
  }
  const failKey = input.failing.map((f) => f.path).sort().join("|");
  const failRepeats = failKey && failKey === input.run.failKey ? (input.run.failRepeats ?? 0) + 1 : 0;
  if (failRepeats >= 2) {
    return {
      action: "stop",
      note: `Paused: verify still reports problems in ${input.failing.map((f) => f.path).join(", ")} after two fix attempts. Have a look, then send a message to continue.`,
      idle: input.run.idle,
      failKey,
      failRepeats,
    };
  }
  const progressed = input.edits > 0 || !!status.next || input.failing.length > 0;
  const idle = progressed ? 0 : input.run.idle + 1;
  if (idle >= 2) return { action: "stop", note: "Paused: two turns without progress. Send a message to steer it.", idle };
  const fix = input.failing.length ? `First fix what verify reported in ${input.failing.map((f) => f.path).join(", ")}. ` : "";
  const prompt = status.next
    ? `Continue the task. ${fix}Next step: ${status.next}`
    : status.done
      ? `${fix}Then finish the task.`
      : `Continue the task from where you stopped. ${fix}`.trim();
  const doing = status.next ? `next: ${status.next}` : fix ? "fixing verify" : "continuing";
  return { action: "continue", note: doing, prompt, idle, failKey, failRepeats };
}

async function decide(sid: string): Promise<void> {
  decideTimer = null;
  if (deciding || sid !== state.sessionId || state.auto.status !== "running" || !state.folder) return;
  deciding = true;
  troubleRetries = 0; // a turn completed: the retry budget refills
  try {
    // Stopped for thinking too long without writing: ask for files, not the usual next step.
    if (thinkHalted && state.folder) {
      thinkHalted = false;
      await sendPrompt(state.folder, ACT_NOW_PROMPT, { auto: true });
      return;
    }
    const step = nextAutopilotStep({
      text: turnText,
      edits: turnEdits,
      failing: failingFiles(sid),
      // Stopped by the app itself (checkpoint, done, long thinking): continue, not a user cancel.
      reason: appStopped ? "app_stop" : lastReason,
      run: state.auto,
    });
    const next = parseStatus(turnText).next;
    turnText = "";
    turnEdits = 0;
    if (step.action === "done") {
      void learnOutcome("solution", "");
      if (state.queueRunning) return finishQueueItem("done", step.note);
      // A paused queue's item is recorded and the queue stays paused; a plain run carries on into the queue.
      const queued = settleQueueItem("done", step.note);
      pause("done", step.note);
      if (!queued) continueIntoQueue();
      return;
    }
    if (step.action === "stop") {
      const userStop = step.note === "Stopped.";
      if (!userStop) void learnOutcome("failure", step.note);
      if (state.queueRunning && !userStop) return finishQueueItem("failed", step.note);
      const queued = settleQueueItem(userStop ? "pending" : "failed", step.note);
      pause("stopped", step.note);
      if (!userStop && !queued) continueIntoQueue();
      return;
    }
    const steps = next ? [...(state.auto.steps ?? []), next].slice(-30) : state.auto.steps;
    set({ auto: { ...state.auto, turns: state.auto.turns + 1, idle: step.idle, next, failKey: step.failKey, failRepeats: step.failRepeats, steps } });
    set({ items: [...state.items, notice(step.note)] });
    await sendPrompt(state.folder, step.prompt ?? "Continue the task.", { auto: true });
  } finally {
    deciding = false;
  }
}

/* ------------------------------------------------------------------ */
/* Listeners                                                           */
/* ------------------------------------------------------------------ */

let unlisteners: UnlistenFn[] = [];
let installing: Promise<void> | null = null;

/** Idempotent: subscribe once while the workspace is open. */
export function installNeuroChatListeners(): Promise<void> {
  if (!isTauri()) return Promise.resolve();
  followProviders();
  if (unlisteners.length || installing) return installing ?? Promise.resolve();
  window.addEventListener("bb:neuro-turn", onVerified);
  installing = Promise.all([
    listen<StreamPayload>("session://stream", (e) => onStream(e.payload)),
    listen<ToolEvent>("session://tool", (e) => onTool(e.payload)),
    listen<{ sessionId?: string; reason?: string | null; stopReason?: string | null }>("session://turn_marker", (e) => onTurnMarker(e.payload)),
    // Live and background snapshots: back to ready ends a turn whose final done never came.
    listen<{ sessionId?: string | null; state?: string | null }>("session://state", (e) => onSessionSnapshot(e.payload)),
    listen<{ sessionId?: string | null; state?: string | null }>("session://runtime", (e) => onSessionSnapshot(e.payload)),
    listen<PermissionPayload>("session://permission", (e) => onPermission(e.payload)),
    listen<{ sessionId?: string }>("session://ask_user", (e) => onAskUser(e.payload)),
    listen<{ sessionId?: string; code?: string; message?: string }>("session://turn_error", (e) =>
      onTurnTrouble(`Turn failed: ${e.payload.message || e.payload.code || "unknown error"}`, e.payload),
    ),
    listen<{ sessionId?: string; stallSeconds?: number }>("session://stream_stall_hard_end", (e) =>
      onTurnTrouble("The CLI stream stalled and the turn was ended. Send again to continue.", e.payload),
    ),
    listen<{ sessionId?: string; stopReason?: string }>("session://turn_empty_run", (e) =>
      onTurnTrouble("The CLI ended the turn without output. Send again, or start a new session.", e.payload),
    ),
  ])
    .then((list) => {
      unlisteners = list;
    })
    .finally(() => {
      installing = null;
    });
  return installing;
}

export function disposeNeuroChatListeners(): void {
  for (const u of unlisteners) u();
  unlisteners = [];
  window.removeEventListener("bb:neuro-turn", onVerified);
}

/* ------------------------------------------------------------------ */
/* Session                                                             */
/* ------------------------------------------------------------------ */

/** Switch the panel to a folder's session (created lazily on first send). */
export function selectFolderSession(folder: string | null): void {
  if (!folder) return;
  if (state.folder && fold(state.folder) === fold(folder)) return;
  const sid = sessionsByFolder.get(fold(folder)) ?? null;
  set({ folder, sessionId: sid, items: sid === state.sessionId ? state.items : [], busy: false, permission: null, error: "", queue: loadQueue(folder), queueRunning: false });
}

async function ensureSession(folder: string): Promise<string> {
  const known = sessionsByFolder.get(fold(folder));
  if (known && state.sessionId === known) return known;
  const projects = (await api.projectsList()) as Array<{ id: string; path: string }>;
  const proj = projects.find((p) => p.path && fold(p.path) === fold(folder));
  sessionProjectId = proj?.id ?? null;
  const meta = (await api.sessionCreate(proj?.id, `Blackbox Code · ${base(folder)}`, { scheduled: true })) as { id: string };
  // Keep it out of the regular chat list: this session belongs to the workspace.
  try {
    await api.sessionSetArchived(meta.id, true);
  } catch {
    /* listed, but still independent */
  }
  // A custom provider's model is not in the Grok catalog: the chosen id itself.
  const custom = !!state.providerId && state.providerId !== "official";
  const modelId = custom ? state.model || null : (currentModel()?.id ?? null);
  try {
    await api.composerPrefsSet({
      sessionId: meta.id,
      projectId: proj?.id ?? null,
      modelId,
      effort: state.effort || null,
      permissionPolicy: state.policy || null,
      providerId: state.providerId || "official",
    });
  } catch {
    /* defaults apply */
  }
  await connectCoding({ projectPath: folder, sessionId: meta.id, mode: "agent" });
  sessionsByFolder.set(fold(folder), meta.id);
  set({ sessionId: meta.id, folder, items: [...state.items, notice(`Blackbox Code session started in ${folder}`)] });
  return meta.id;
}

/** A cold embedding model loads in this long at most before a request goes out without it. */
const EMBED_READY_TIMEOUT_MS = 90_000;
/** Waiting longer than this is worth a word in the chat. */
const EMBED_SLOW_MS = 1200;

/**
 * The full pipeline needs the embedding model, so a request does not go out
 * before it has loaded: a cold model (or a local Ollama that was not running)
 * is waited for, with a note in the chat when that takes a moment.
 */
async function waitForEmbedModel(): Promise<void> {
  if (!embeddingsActive()) return;
  const slow = setTimeout(() => {
    set({ items: [...state.items, notice("Loading the embedding model first, so this request is grounded and recalled by meaning…")] });
  }, EMBED_SLOW_MS);
  try {
    const r = await ensureEmbedModel(EMBED_READY_TIMEOUT_MS);
    if (r.ready && r.ms > EMBED_SLOW_MS) set({ items: [...state.items, notice(`Embedding model ready after ${Math.max(1, Math.round(r.ms / 1000))} s.`)] });
  } finally {
    clearTimeout(slow);
  }
}

/** Sessions already told that the semantic stage is off or unavailable. */
const semanticNoticed = new Set<string>();

/** Say once per session when requests reach the code by words only (no embedding model, or its server down). */
function noteSemantic(sid: string): void {
  if (semanticNoticed.has(sid)) return;
  void checkSemantic()
    .then((s) => {
      const text = semanticNotice(s);
      if (!text || semanticNoticed.has(sid)) return;
      semanticNoticed.add(sid);
      set({ items: [...state.items, notice(text)] });
    })
    .catch(() => undefined);
}

async function sendPrompt(
  folder: string,
  text: string,
  opts: { auto: boolean; queue?: boolean; skills?: readonly string[]; files?: readonly QueueFile[] },
): Promise<void> {
  playSystemSound("prompt-send");
  const stopsBefore = userStops;
  // A new prompt starts a new turn: a Stop from before must not swallow its decision.
  haltReason = null;
  if (!opts.auto) troubleRetries = 0;
  if (!opts.auto) thinkRescues = 0;
  if (haltTimer) {
    clearTimeout(haltTimer);
    haltTimer = null;
  }
  const keepDraft = opts.auto || !!opts.queue;
  // A queued prompt brings its own skills and files; the composer keeps what it holds.
  const skills = opts.skills ? [...opts.skills] : keepDraft ? [] : state.skills;
  const files = opts.files ? opts.files.map((f) => ({ ...f })) : keepDraft ? [] : state.files;
  const shown = [skills.map((s) => `/${s}`).join(" "), text, files.length ? `📎 ${files.map((f) => f.name).join(", ")}` : ""]
    .filter(Boolean)
    .join("\n");
  const userId = uid("user");
  resetTurn();
  set({
    draft: keepDraft ? state.draft : "",
    files: keepDraft ? state.files : [],
    skills: keepDraft ? state.skills : [],
    busy: true,
    error: "",
    items: opts.auto ? state.items : [...state.items, { id: userId, role: "user", text: shown }],
  });
  try {
    const greenfield = await isEmptyFolder(folder);
  turnGreenfield = greenfield;
    // The session and the embedding model get ready side by side; the request waits for both.
    const [sid] = await Promise.all([ensureSession(folder), waitForEmbedModel()]);
    // Its turns are code work, not chat exchanges for cross-chat memory.
    noteCodingSession(sid);
    // While this request is packed, background embedding fills wait their turn.
    embedPriority(30_000);
    if (Object.keys(pendingPrefs).length) await applySessionPrefs(pendingPrefs, { evenIfBusy: true });
    const segments = [
      ...skills.map((name) => ({ type: "skill" as const, name })),
      { type: "text" as const, text },
    ] as Parameters<typeof serializeForAgent>[0];
    const userText = serializeForAgent(segments, { pluginSkills: {} }).trim() || text;
    // Prompt enhancement: what the workspace knows that this message relies on.
    let extraBlock = "";
    let requestText = userText;
    // Asked about the outline / problems: what the editor shows goes with the request.
    if (!opts.auto && /\b(outline|problems?|diagnostics?|lint|errors?|warnings?|issues?)\b/i.test(text)) extraBlock += `\n\n${problemsBlock()}`;
    // Enhance runs only with an embedding model (Settings > Account > Embed model).
    if (!opts.auto && state.enhance && embeddingsActive() && text) {
      const ws = getNeuroWorkspace();
      const tab = ws.tabs[ws.active];
      const activeFile = tab ? tabPath(tab) : null;
      const selection = ws.selection && tab && ws.selection.rel === tab.rel ? { start: ws.selection.start, end: ws.selection.end } : null;
      try {
        const added = await enhancePrompt({
          text,
          folder,
          activeFile,
          selection,
          problems: activeFile ? ws.problems[activeFile.toLowerCase()] ?? [] : [],
          lastRun: ws.lastRun,
        });
        if (added.length) {
          extraBlock = `\n\n${renderEnhancement(added)}`;
          set({ items: state.items.map((i) => (i.id === userId ? { ...i, extra: added } : i)) });
        }
        // The Grok model drafts a better request; the embedding model reviews each draft.
        set({ items: [...state.items, notice("Enhancing the request: the Grok model drafts, the embedding model reviews…")] });
        // A custom provider is addressed by its config id (the CLI's `-m`), not the upstream model name.
        const debateModel = state.providerId && state.providerId !== "official" ? state.providerId : state.model;
        const debate = await debateRequest(userText, added, { modelId: debateModel });
        if (debate) {
          requestText = `${debate.improved}\n\n(Original wording: ${userText})`;
          const last = debate.rounds[debate.rounds.length - 1];
          set({ items: state.items.map((i) => (i.id === userId ? { ...i, enhanced: { text: debate.improved, rounds: debate.rounds.length, similarity: last?.similarity ?? 0 } } : i)) });
        }
      } catch {
        /* enhancement is optional */
      }
    }
    const attachments = files.map((f) => ({ path: f.path, name: f.name, isDir: false })) as unknown as Attachment[];
    const packed = await packAgentPrompt({
      agentText: buildAgentPrompt(requestText + extraBlock + (greenfield ? "" : toolRules(sid)), attachments),
      attachments,
      sessionId: sid,
      projectPath: folder,
      includeWorkspace: true,
      greenfield,
      autopilot: true,
      surface: "coding",
    }).finally(() => embedPriority(0));
    if (!opts.auto && !greenfield) noteSemantic(sid);
    // Stopped while this prompt was being prepared: it is not sent.
    if (userStops !== stopsBefore) {
      set({ busy: false });
      return;
    }
    // From here on the CLI owns the turn: its end is a done, a ready snapshot, or the host saying it stopped.
    promptSentAt = Date.now();
    lastEventAt = promptSentAt;
    watchTurn();
    await api.sessionSend(packed, shown, sid, files.length ? files.map((f) => ({ path: f.path, name: f.name })) : null);
  } catch (e) {
    promptSentAt = 0;
    stopTurnWatch();
    set({ busy: false, error: errText(e), auto: state.auto.status === "running" ? { ...state.auto, status: "stopped" } : state.auto });
  }
}

/** Send the draft through the neurosymbolic pack; it starts a run that goes on until the task is done. */
export async function sendNeuroChat(folder: string): Promise<void> {
  const text = state.draft.trim();
  if ((!text && !state.files.length) || state.busy || !folder) return;
  set({ auto: { task: text, turns: 0, idle: 0, status: "running", next: null, steps: [] } });
  await sendPrompt(folder, text, { auto: false });
}

export async function stopNeuroChat(): Promise<void> {
  userStops++;
  if (decideTimer) clearTimeout(decideTimer);
  decideTimer = null;
  if (state.auto.status === "running") set({ auto: { ...state.auto, status: "stopped" } });
  // Stop releases the queue, paused or not: the item it was on goes back to
  // pending (run it again, move it or remove it), and the queue pauses.
  if (state.queueRunning || state.queue.some((i) => i.status === "running")) {
    setQueue(state.queue.map((i) => (i.status === "running" ? { ...i, status: "pending", note: "stopped" } : i)), { queueRunning: false });
  }
  if (retryTimer) {
    clearTimeout(retryTimer);
    retryTimer = null;
  }
  await haltTurn("user");
}

/** Fresh CLI session for the current folder on the next send. */
export function newNeuroChat(): void {
  if (state.folder) sessionsByFolder.delete(fold(state.folder));
  resetTurn();
  set({ sessionId: null, items: [], busy: false, permission: null, error: "", edited: [], auto: IDLE_RUN });
}

export function permissionChoices(p: PermissionPayload): PermissionChoice[] {
  const raw = Array.isArray(p.options) ? (p.options as Array<Record<string, unknown>>) : [];
  const out: PermissionChoice[] = raw
    .map((o) => {
      const optionId = String(o.optionId ?? o.id ?? "");
      const kind = String(o.kind ?? "");
      const label = String(o.name ?? o.label ?? kind ?? optionId);
      const decision: PermissionChoice["decision"] =
        kind.startsWith("reject") || kind === "deny" ? "deny" : kind === "allow_always" ? "allow_session" : "allow_once";
      return { optionId, label, decision };
    })
    .filter((c) => c.optionId);
  return out.length
    ? out
    : [
        { optionId: "allow", label: "Allow", decision: "allow_once" },
        { optionId: "deny", label: "Deny", decision: "deny" },
      ];
}

export async function answerPermission(choice: PermissionChoice): Promise<void> {
  const p = state.permission;
  if (!p) return;
  try {
    await api.sessionResolvePermission({
      rpcId: p.rpcId,
      decision: choice.decision,
      optionId: choice.optionId,
      scopeKey: p.scopeKey,
      sessionId: p.sessionId,
      options: p.options,
      toolName: p.toolName,
    });
    set({ permission: null });
  } catch (e) {
    set({ error: errText(e) });
  }
}

function subscribe(l: () => void): () => void {
  listeners.add(l);
  return () => {
    listeners.delete(l);
  };
}

export function useNeuroChat(): ChatState {
  return useSyncExternalStore(
    subscribe,
    () => state,
    () => state,
  );
}
