/**
 * The loop-closing half of the neurosymbolic pipeline (atom-mcp agent C):
 *
 *     memory ──▶ prompt ──▶ agent edits ──▶ verify ──▶ memory
 *
 * While a turn runs, every completed edit-tool event is noted per session.
 * When the turn ends the edited files are read back from disk and checked
 * (`neuroVerify`). Problems the edits introduced become:
 *   - a VERIFY note at the top of the next prompt for that session,
 *   - a `failure` memory (or a confirmation of the rule that was broken),
 *   - a toast, when the session is on screen.
 *
 * `NEURO-RULE:` / `NEURO-FAILURE:` / … lines in the user's message or the
 * model's reply are recorded as memory too. That is how a project teaches
 * the store without a separate UI.
 *
 * Build / test / lint runs the Coding Agent made during the turn
 * (`neuro_task`, `neuro_job`, recorded by its MCP server) join the VERIFY
 * note when they failed, and stay in it until a later run of the same task
 * is clean. Their errors are already in memory (the server records them).
 */

import { markupVerifyIssues } from "@/lib/markupLint";
import { datalogVerifyIssues } from "@/lib/datalogRules";
import { fsReadAbsolute } from "@/lib/api";
import { neuroTaskProblems, slotFailed, type TaskProblemSlot } from "@/lib/api/neuroTasks";
import {
  isNeuroMemoryType,
  neuroChatRemember,
  neuroMemoryAdd,
  neuroMemoryList,
  neuroMemorySearch,
  type NeuroMemoryType,
} from "@/lib/api/neuroMemory";
import { splitIdentifier } from "@/lib/neuroBm25";
import {
  baseName,
  enforceableRule,
  failureSentence,
  renderVerifyNote,
  toRegExp,
  verifyFileText,
  type EnforceableRule,
  type FileVerdict,
  type VerifyEdit,
} from "@/lib/neuroVerify";
import { isEditToolKind, resolveSessionChangePath } from "@/lib/sessionChanges";

export const DRAFT_SESSION = "__draft__";
const MAX_FILES_PER_TURN = 12;
const MAX_VERIFY_CHARS = 1_500_000;
const MAX_MARKERS_PER_TURN = 6;
const MAX_MARKER_CHARS = 400;

type EditRecord = VerifyEdit & { toolCallId: string; deleted: boolean };

export type TurnMessage = { id: string; role: string; content?: string | null };

type SessionState = {
  project: string | null;
  /** Path → this turn's completed edits. */
  edits: Map<string, EditRecord[]>;
  /** Path → last verdict that still had issues. Re-checked every turn until fixed. */
  failing: Map<string, FileVerdict>;
  note: string | null;
  seen: Set<string>;
  messages: readonly TurnMessage[] | null;
  /** When the current turn was sent (task runs after it belong to it). */
  turnStartedAt: number | null;
  /** Task / job slots whose last run failed, reported until a clean run. */
  taskSlots: Set<string>;
  /** The user message whose exchange cross-chat memory already kept. */
  remembered: string | null;
};

const sessions = new Map<string, SessionState>();
/** Turn state is kept for the most recent sessions only (each new chat / hand-off adds one). */
const MAX_SESSIONS = 24;
/** Messages kept per session for turn-end parsing (not the whole transcript). */
const MAX_TURN_MESSAGES = 40;

function key(sessionId: string | null | undefined): string {
  return sessionId?.trim() || DRAFT_SESSION;
}

function stateFor(sessionId: string | null | undefined): SessionState {
  const k = key(sessionId);
  let state = sessions.get(k);
  if (state) {
    // Most recently used last, so the oldest is dropped first.
    sessions.delete(k);
    sessions.set(k, state);
  }
  if (!state) {
    state = {
      project: null,
      edits: new Map(),
      failing: new Map(),
      note: null,
      seen: new Set(),
      messages: null,
      turnStartedAt: null,
      taskSlots: new Set(),
      remembered: null,
    };
    sessions.set(k, state);
    while (sessions.size > MAX_SESSIONS) {
      const oldest = sessions.keys().next().value;
      if (oldest === undefined || oldest === k) break;
      sessions.delete(oldest);
    }
  }
  return state;
}

/** Coding Agent sessions: their turns are code work, not exchanges for cross-chat memory. */
const codingSessions = new Set<string>();

export function resetNeuroTurnState(): void {
  sessions.clear();
  codingSessions.clear();
}

export function noteCodingSession(sessionId: string | null | undefined): void {
  const id = sessionId?.trim();
  if (!id) return;
  codingSessions.add(id);
  if (codingSessions.size > 200) codingSessions.delete(codingSessions.values().next().value!);
}

/** The turn's exchange: the user message that opened it and the answer after it. */
export function lastExchange(messages: readonly TurnMessage[]): { id: string; prompt: string; answer: string } | null {
  let start = messages.length - 1;
  while (start >= 0 && messages[start]!.role !== "user") start -= 1;
  const asked = messages[start];
  if (!asked?.id || !asked.content?.trim()) return null;
  const answer = messages
    .slice(start + 1)
    .filter((m) => m.role === "assistant" && m.content?.trim())
    .map((m) => m.content!.trim())
    .join("\n\n");
  return answer ? { id: asked.id, prompt: asked.content.trim(), answer } : null;
}

/** A draft's first send happens before its id exists. Fold that state into the real id. */
export function claimDraftNeuroState(sessionId: string): void {
  const id = sessionId.trim();
  if (!id || id === DRAFT_SESSION) return;
  const draft = sessions.get(DRAFT_SESSION);
  if (!draft) return;
  const real = sessions.get(id);
  if (!real) {
    sessions.set(id, draft);
  } else {
    real.project ??= draft.project;
    real.note ??= draft.note;
    real.turnStartedAt = Math.max(real.turnStartedAt ?? 0, draft.turnStartedAt ?? 0) || null;
    for (const slot of draft.taskSlots) real.taskSlots.add(slot);
    for (const [path, list] of draft.edits) real.edits.set(path, [...(real.edits.get(path) ?? []), ...list]);
    for (const [path, verdict] of draft.failing) if (!real.failing.has(path)) real.failing.set(path, verdict);
  }
  sessions.delete(DRAFT_SESSION);
}

export function rememberSessionProject(sessionId: string | null | undefined, projectPath: string | null | undefined): void {
  const path = projectPath?.trim();
  if (path) stateFor(sessionId).project = path;
}

export function projectForSession(sessionId: string | null | undefined): string | null {
  return sessions.get(key(sessionId))?.project ?? sessions.get(DRAFT_SESSION)?.project ?? null;
}

/** A prompt for this session is going out: task runs from now on belong to its turn. */
export function neuroNoteTurnStart(sessionId: string | null | undefined): void {
  stateFor(sessionId).turnStartedAt = Date.now();
}

/** The VERIFY note for this session's next prompt, or null when nothing is failing. */
export function peekVerifyNote(sessionId: string | null | undefined): string | null {
  return sessions.get(key(sessionId))?.note ?? null;
}

export type NeuroToolEvent = {
  toolCallId?: string | null;
  kind?: string | null;
  status?: string | null;
  path?: string | null;
  input?: string | null;
  before?: string | null;
  after?: string | null;
};

/** Note one host tool event. Only completed edits count. */
export function neuroNoteToolEvent(sessionId: string, event: NeuroToolEvent): void {
  const id = event.toolCallId?.trim();
  if (!id || !isEditToolKind(event.kind)) return;
  if ((event.status || "").toLowerCase() !== "completed") return;
  const path = resolveSessionChangePath({ path: event.path, input: event.input });
  if (!path) return;
  const state = stateFor(sessionId);
  const list = state.edits.get(path) ?? [];
  const record: EditRecord = {
    toolCallId: id,
    before: event.before ?? null,
    after: event.after ?? null,
    deleted: /delete|remove/i.test(event.kind || ""),
  };
  const at = list.findIndex((item) => item.toolCallId === id);
  if (at === -1) list.push(record);
  else list[at] = record;
  state.edits.set(path, list);
  // The workspace reloads an open tab as soon as the agent's edit lands.
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent("bb:neuro-edit", { detail: { sessionId, path } }));
  }
}

/** Snapshot of the transcript at turn end, for marker mining. */
export function neuroNoteTurnMessages(sessionId: string, messages: readonly TurnMessage[]): void {
  stateFor(sessionId).messages = messages.slice(-MAX_TURN_MESSAGES);
}

/* ------------------------------------------------------------------ */
/* Markers                                                             */
/* ------------------------------------------------------------------ */

export type NeuroMarker = {
  type: NeuroMemoryType;
  content: string;
  tags: string[];
  metadata: Record<string, unknown>;
};

const MARKER_LINE =
  /^\s*(?:[-*•>]\s*)?`?(?:\*\*)?NEURO[-_ ](RULE|FAILURE|LESSON|SOLUTION|PATTERN|INSIGHT)(?:\*\*)?\s*:\s*(.+?)`?\s*$/i;
const OPTION_START = /\[(forbid|require|files|tags)\s*:/i;

function extractOptions(raw: string): { text: string; options: Record<string, string> } {
  const options: Record<string, string> = {};
  let text = raw;
  for (let guard = 0; guard < 6; guard++) {
    const m = OPTION_START.exec(text);
    if (!m) break;
    let j = m.index + m[0].length;
    let depth = 1;
    while (j < text.length && depth > 0) {
      const c = text[j];
      if (c === "\\") {
        j += 2;
        continue;
      }
      if (c === "[") depth += 1;
      else if (c === "]") depth -= 1;
      j += 1;
    }
    if (depth > 0) break;
    options[m[1]!.toLowerCase()] = text.slice(m.index + m[0].length, j - 1).trim();
    text = `${text.slice(0, m.index)} ${text.slice(j)}`.replace(/\s{2,}/g, " ").trim();
  }
  return { text, options };
}

/**
 * `NEURO-RULE: Never call fetch_update [forbid: /fetch_update/] [files: *.rs]`
 * Lines inside fenced code blocks are ignored, so an example is not a memory.
 */
export function parseNeuroMarkers(text: string): NeuroMarker[] {
  const out: NeuroMarker[] = [];
  let fenced = false;
  for (const line of text.split("\n")) {
    if (/^\s*(```|~~~)/.test(line)) {
      fenced = !fenced;
      continue;
    }
    if (fenced) continue;
    const m = MARKER_LINE.exec(line);
    if (!m) continue;
    const type = m[1]!.toLowerCase();
    if (!isNeuroMemoryType(type)) continue;
    const { text: content, options } = extractOptions(m[2]!.trim());
    const sentence = content.replace(/\*\*$/, "").trim().slice(0, MAX_MARKER_CHARS);
    if (sentence.length < 8 || /^<.*>$/.test(sentence) || sentence.includes("<one sentence>")) continue;
    const metadata: Record<string, unknown> = {};
    if (type === "rule") {
      const forbid = options.forbid && toRegExp(options.forbid) ? options.forbid : "";
      const require = options.require && toRegExp(options.require) ? options.require : "";
      if (forbid) {
        metadata.pattern = forbid;
        metadata.polarity = "absent";
      } else if (require) {
        metadata.pattern = require;
        metadata.polarity = "present";
      }
      if (options.files) metadata.files = options.files;
    }
    const tags = (options.tags ?? "")
      .split(/[,\s]+/)
      .map((tag) => tag.trim().toLowerCase())
      .filter(Boolean);
    out.push({ type, content: sentence, tags, metadata });
  }
  return out;
}

/** User message that opened the turn, plus every assistant message after it. Unseen ids only. */
function turnMarkerSources(state: SessionState): string[] {
  const messages = state.messages ?? [];
  let start = messages.length - 1;
  while (start >= 0 && messages[start]!.role !== "user") start -= 1;
  const texts: string[] = [];
  for (let i = Math.max(0, start); i < messages.length; i++) {
    const message = messages[i]!;
    if (message.role !== "user" && message.role !== "assistant") continue;
    if (!message.id || state.seen.has(message.id)) continue;
    state.seen.add(message.id);
    if (message.content) texts.push(message.content);
  }
  if (state.seen.size > 2000) state.seen = new Set([...state.seen].slice(-500));
  return texts;
}

/* ------------------------------------------------------------------ */
/* Paths                                                               */
/* ------------------------------------------------------------------ */

function isAbsolute(path: string): boolean {
  return /^[A-Za-z]:[\\/]/.test(path) || path.startsWith("/") || path.startsWith("\\\\");
}

function absolutePath(path: string, project: string | null): string | null {
  if (isAbsolute(path)) return path;
  if (path.startsWith("~")) return null;
  if (!project) return null;
  return `${project.replace(/[\\/]+$/, "")}/${path.replace(/^\.[\\/]/, "")}`;
}

/** Project-relative when the file is inside the project, so memory reads the same on any machine. */
export function displayPath(path: string, project: string | null): string {
  const normal = path.replace(/\\/g, "/");
  if (!project) return normal;
  const root = project.replace(/\\/g, "/").replace(/\/+$/, "");
  if (normal.toLowerCase().startsWith(`${root.toLowerCase()}/`)) return normal.slice(root.length + 1);
  return normal;
}

function tagsForPath(path: string): string[] {
  const base = baseName(path).replace(/\.[^.]+$/, "");
  const tags = [base.toLowerCase(), ...splitIdentifier(base)].filter((tag) => tag.length >= 2);
  return [...new Set(tags)].slice(0, 6);
}

async function defaultRead(path: string): Promise<string | null> {
  const result = await fsReadAbsolute(path);
  if (result.error || result.text == null || result.truncated) return null;
  return result.text;
}

/* ------------------------------------------------------------------ */
/* Turn end                                                            */
/* ------------------------------------------------------------------ */

export type NeuroTurnReport = {
  verdicts: FileVerdict[];
  note: string | null;
  recorded: number;
  markers: number;
  /** One line for a toast. Null when this turn introduced nothing. */
  summary: string | null;
};

export type NeuroTurnDeps = {
  read?: (absolutePath: string) => Promise<string | null>;
  add?: typeof neuroMemoryAdd;
  list?: typeof neuroMemoryList;
  search?: typeof neuroMemorySearch;
  /** Let the transcript reducer run before markers are mined. Off in tests. */
  yieldFirst?: boolean;
  /** Problems recorded from the agent's task / job runs (`neuro_task_problems`). */
  taskProblems?: (root: string) => Promise<TaskProblemSlot[]>;
  /** Cross-chat memory for a regular chat's exchange (`neuro_chat_remember`). */
  remember?: typeof neuroChatRemember;
};

export const TASK_NOTE_HEADER = "=== BUILD / TEST (task and job runs that failed) ===";
const TASK_NOTE_RUNS = 4;
const TASK_NOTE_LINES = 16;

function clip(text: string, max: number): string {
  const flat = text.replace(/\s+/g, " ").trim();
  return flat.length > max ? `${flat.slice(0, max - 1)}…` : flat;
}

/** Failed build / test / lint runs as a block for the next prompt. */
export function renderTaskNote(runs: readonly TaskProblemSlot[]): string | null {
  if (!runs.length) return null;
  const lines = [TASK_NOTE_HEADER];
  let shown = 0;
  for (const run of runs.slice(0, TASK_NOTE_RUNS)) {
    const errors = run.problems.filter((p) => p.severity === "error");
    lines.push(
      errors.length
        ? `\`${run.slot}\` exited ${run.exitCode} with ${errors.length} error${errors.length === 1 ? "" : "s"}:`
        : `\`${run.slot}\` exited ${run.exitCode}; no file:line errors matched (read it with neuro_job action=output id=${run.job}).`,
    );
    for (const p of errors) {
      if (shown >= TASK_NOTE_LINES) break;
      const at = `${p.rel}:${p.line}${p.column ? `:${p.column}` : ""}`;
      lines.push(`  ${at}${p.code ? ` ${p.code}` : ""} ${clip(p.message, 220)}`);
      shown += 1;
    }
  }
  if (runs.length > TASK_NOTE_RUNS) lines.push(`… +${runs.length - TASK_NOTE_RUNS} more failed run(s) (neuro_task action=problems)`);
  lines.push("Fix these, then run the same task again (neuro_task action=run).");
  return lines.join("\n");
}

async function rulesForFile(
  path: string,
  scoped: readonly EnforceableRule[],
  unscoped: readonly EnforceableRule[],
  search: typeof neuroMemorySearch,
): Promise<EnforceableRule[]> {
  const out = [...scoped];
  if (!unscoped.length) return out;
  try {
    const hits = await search({
      query: `${path} ${tagsForPath(path).join(" ")}`,
      types: ["rule"],
      minMatched: 2,
      markUsed: false,
      limit: 12,
    });
    const recalled = new Set(hits.map((hit) => hit.entry.id));
    out.push(...unscoped.filter((rule) => recalled.has(rule.id)));
  } catch {
    /* memory unavailable: scoped rules still apply */
  }
  return out;
}

export async function neuroFinishTurn(
  sessionId: string,
  deps: NeuroTurnDeps = {},
): Promise<NeuroTurnReport> {
  if (deps.yieldFirst !== false) await new Promise((resolve) => setTimeout(resolve, 0));
  const read = deps.read ?? defaultRead;
  const add = deps.add ?? neuroMemoryAdd;
  const list = deps.list ?? neuroMemoryList;
  const search = deps.search ?? neuroMemorySearch;

  const state = stateFor(sessionId);
  const project = projectForSession(sessionId);
  const edited = state.edits;
  state.edits = new Map();
  const exchange = lastExchange(state.messages ?? []);
  const markerTexts = turnMarkerSources(state);

  // Cross-chat memory: a regular chat's exchange is kept for the other chats in
  // its folder (the Coding Agent's turns teach memory through verify and markers).
  if (exchange && exchange.id !== state.remembered && !codingSessions.has(key(sessionId))) {
    state.remembered = exchange.id;
    void (deps.remember ?? neuroChatRemember)({ project, prompt: exchange.prompt, answer: exchange.answer, sessionId }).catch(() => false);
  }

  const targets = new Map<string, EditRecord[]>();
  for (const [path, records] of edited) {
    const live = records.filter((record) => !record.deleted);
    if (live.length) targets.set(path, live);
    else state.failing.delete(path);
  }
  for (const path of state.failing.keys()) if (!targets.has(path)) targets.set(path, []);

  let rules: EnforceableRule[] = [];
  if (targets.size) {
    try {
      rules = (await list({ types: ["rule"] }))
        .map(enforceableRule)
        .filter((rule): rule is EnforceableRule => !!rule);
    } catch {
      rules = [];
    }
  }
  const scoped = rules.filter((rule) => rule.files);
  const unscoped = rules.filter((rule) => !rule.files);

  const verdicts: FileVerdict[] = [];
  const introduced: FileVerdict[] = [];
  for (const [path, records] of [...targets].slice(0, MAX_FILES_PER_TURN)) {
    const abs = absolutePath(path, project);
    if (!abs) continue;
    let text: string | null = null;
    try {
      text = await read(abs);
    } catch {
      text = null;
    }
    if (text == null || text.length > MAX_VERIFY_CHARS) {
      state.failing.delete(path);
      continue;
    }
    const shown = displayPath(abs, project);
    const verdict = verifyFileText({
      path: shown,
      text,
      edits: records,
      rules: await rulesForFile(shown, scoped, unscoped, search),
    });
    // HTML / CSS: atom-html5's markup checks (errors only) join the verdict.
    for (const issue of markupVerifyIssues(shown, text)) {
      (records.length ? verdict.issues : verdict.preexisting).push(issue);
    }
    // Datalog rules over the file's syntax tree (SWI-Prolog) join the verdict too.
    for (const issue of await datalogVerifyIssues(shown, text)) {
      (records.length ? verdict.issues : verdict.preexisting).push(issue);
    }
    const carried = state.failing.get(path);
    if (!records.length && carried) {
      // Not edited this turn, blamed before: whatever still fails is still the agent's.
      verdict.issues = [...verdict.issues, ...verdict.preexisting];
      verdict.preexisting = [];
    }
    verdicts.push(verdict);
    if (verdict.issues.length) {
      state.failing.set(path, verdict);
      if (records.length) introduced.push(verdict);
    } else {
      state.failing.delete(path);
    }
  }

  const fileNote = renderVerifyNote([...state.failing.values()]);

  // The agent's build / test / lint runs: failed ones this turn, plus earlier
  // failures no clean run has cleared yet.
  let failedRuns: TaskProblemSlot[] = [];
  let newFailures: TaskProblemSlot[] = [];
  if (project) {
    try {
      const slots = await (deps.taskProblems ?? neuroTaskProblems)(project);
      const since = (state.turnStartedAt ?? Number.POSITIVE_INFINITY) - 2000;
      const live = new Set(slots.filter(slotFailed).map((slot) => slot.slot));
      for (const slot of [...state.taskSlots]) if (!live.has(slot)) state.taskSlots.delete(slot);
      failedRuns = slots.filter((slot) => slotFailed(slot) && (slot.finishedAt >= since || state.taskSlots.has(slot.slot)));
      newFailures = failedRuns.filter((slot) => slot.finishedAt >= since);
      for (const slot of failedRuns) state.taskSlots.add(slot.slot);
    } catch {
      failedRuns = [];
    }
  }
  state.note = [fileNote, renderTaskNote(failedRuns)].filter((part): part is string => !!part).join("\n\n") || null;

  let recorded = 0;
  for (const verdict of introduced) {
    for (const issue of verdict.issues) {
      try {
        if (issue.check === "rule" && issue.rule) {
          // Breaking a rule again is a confirmation of the rule.
          await add({ type: "rule", content: issue.rule, project });
        } else {
          await add({
            type: "failure",
            content: failureSentence(verdict.path, issue),
            tags: [...tagsForPath(verdict.path), "verify"],
            metadata: { path: verdict.path, line: issue.line, message: issue.message, check: issue.check },
            project,
          });
        }
        recorded += 1;
      } catch {
        /* memory is best-effort; the note above still reaches the model */
      }
    }
  }

  let markers = 0;
  for (const text of markerTexts) {
    for (const marker of parseNeuroMarkers(text)) {
      if (markers >= MAX_MARKERS_PER_TURN) break;
      try {
        await add({
          type: marker.type,
          content: marker.content,
          tags: marker.tags,
          metadata: marker.metadata,
          project,
        });
        markers += 1;
      } catch {
        /* skip a marker the store rejected */
      }
    }
  }

  let summary: string | null = null;
  const first = introduced[0];
  if (first) {
    const issue = first.issues[0]!;
    const count = introduced.reduce((sum, verdict) => sum + verdict.issues.length, 0);
    const where = `${baseName(first.path)}${issue.line != null ? `:${issue.line}` : ""}`;
    const what = issue.check === "rule" ? "breaks a recorded rule" : issue.message.split(" — ")[0]!;
    summary =
      `Neuro verify: ${where} ${what}` +
      (count > 1 ? ` (+${count - 1} more)` : "") +
      ". Flagged for the next turn.";
  } else if (newFailures.length) {
    const run = newFailures[0]!;
    const errors = run.problems.filter((p) => p.severity === "error").length;
    summary = `Neuro verify: \`${run.slot}\` failed${errors ? ` (${errors} error${errors === 1 ? "" : "s"})` : ""}. Flagged for the next turn.`;
  }

  // The workspace marks verify issues in the gutter and refreshes its tree.
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent("bb:neuro-turn", { detail: { sessionId, project, verdicts, taskRuns: failedRuns } }));
  }
  return { verdicts, note: state.note, recorded, markers, summary };
}

/** Files this session's verify still reports broken: display path, first issue. */
export function failingFiles(
  sessionId: string | null | undefined,
): Array<{ path: string; line: number | null; message: string }> {
  const state = sessions.get(key(sessionId));
  if (!state) return [];
  const out: Array<{ path: string; line: number | null; message: string }> = [];
  for (const verdict of state.failing.values()) {
    const issue = verdict.issues[0];
    if (issue) out.push({ path: verdict.path, line: issue.line, message: issue.message });
  }
  return out;
}
