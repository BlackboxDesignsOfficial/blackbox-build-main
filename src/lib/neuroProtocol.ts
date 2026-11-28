/**
 * Division of labour between the symbolic side (this app) and the neural side
 * (the Grok Build CLI), sent with every coding prompt. The pipeline is
 * universal to the CLI: it never changes the model or its reasoning level; it
 * only tells the model what was already done deterministically, so its tokens
 * go to judgement and to writing code, never to redoing work.
 *
 * Saving tokens is about thinking and prose, never about code: the model is
 * told to write complete, working code of whatever size the task needs.
 *
 * The full protocol goes once per session (delivery ledger); every later turn
 * carries a one-line reminder with a thinking budget chosen symbolically from
 * the task's shape, the context used so far (a model that sees its budget
 * spends it differently, CONTEXT-HANDOFF.md), and with Blackbox Code's
 * autopilot, the status line that tells the app whether to continue.
 */

import type { DeliveryLedger } from "@/lib/contextPack";
import type { ConfidenceLevel } from "@/lib/planConfidence";

/**
 * quick     a question: answer it
 * targeted  the planner / context pack already found where the change goes
 * build     create something new (or the folder is empty): write files early, extend incrementally
 * explore   change existing code whose location is unknown: one quick search, then act
 * open      large or open-ended work: think as needed, act early
 */
export type TaskShape = "quick" | "targeted" | "build" | "explore" | "open";

const QUESTION = /^(what|why|how|where|which|who|when|is|are|does|do|can|could|should|explain|describe|summari[sz]e|tell me)\b/i;
const CHANGE = /\b(fix|add|implement|create|build|write|change|update|refactor|rename|remove|delete|move|replace|migrate|make|edit|convert|port|wire|hook up|generate|scaffold|set up|continue)\b/i;
const CREATE = /\b(make|create|build|scaffold|generate|set up|bootstrap|start|new (project|app|game|site|page|file|folder|module|component))\b/i;
const OPEN = /\b(refactor|architect\w*|redesign|migrate|rewrite|overhaul|across|every|all files|whole|entire|investigate|debug|performance|optimi[sz]e)\b/i;

/** Symbolic read of how to approach the task. */
export function classifyTask(task: string, targetsKnown: boolean, greenfield = false): TaskShape {
  const t = task.trim();
  const words = t.split(/\s+/).filter(Boolean).length;
  const changes = CHANGE.test(t);
  if (!changes && (QUESTION.test(t) || t.endsWith("?")) && words <= 40) return "quick";
  if (greenfield) return "build";
  if (targetsKnown) return "targeted";
  if (OPEN.test(t)) return "open";
  if (CREATE.test(t)) return "build";
  return changes ? "explore" : words > 60 ? "open" : "explore";
}

const BUDGET: Record<TaskShape, string> = {
  quick: "Answer directly; a few sentences of thinking at most.",
  targeted: "Targets are known: think briefly and go straight to them.",
  build: "Build it incrementally: create the first files within your first few steps, then extend them. Don't design the whole thing in thought first.",
  explore: "Find the code with one quick search, then act; keep thinking short.",
  open: "Think as needed, but act early and never re-derive what the blocks above already give you.",
};

export const PROTOCOL_FULL = [
  "=== NEUROSYMBOLIC DIVISION OF LABOUR (token saver) ===",
  "This app's symbolic side already ran recall and planning for this message, and it verifies every file you edit when your turn ends.",
  "• Act with your built-in tools: read, create, edit and write files and folders directly. You never need to search for a tool to do that.",
  "• Write complete, working code: whole functions, files and features, as much as the task needs. Never shorten code, leave placeholders or TODOs, or skip parts to save tokens; the savings come from thinking and prose, not code.",
  "• Prefer precise, targeted edits to existing code over rewriting whole files. For a multi-file change that must land together, neuro_apply applies every edit or none, with duplicate and parse guards.",
  "• If ACTIVE RULES is present, it is the relevant project memory: follow it and don't look for more.",
  "• If PLAN is present, its Confidence line says how far to trust it: high, start at its file:line targets instead of searching; medium, read the first target, then decide; low, it is only a hint, so locate the code first.",
  "• If CONTEXT PACK is present, those files are already summarised: read only the ranges you still need.",
  "• Don't call neuro_plan or neuro_recall (already done for this message), and don't run builds or linters just to check syntax (verification runs after your turn).",
  "• Work incrementally: make the first concrete change early, then continue. Don't design everything in thought before acting.",
  "Keep thinking proportional to what is left and explanations brief; the code is never what gets cut.",
].join("\n");

export const AUTOPILOT_NOTE = [
  "Keep working through the whole task across turns; the app continues for you.",
  "End EVERY reply with exactly one status line, alone on the very last line:",
  "  DONE                       when the entire task is complete and working",
  "  NEXT: <next concrete step> when anything remains",
  "Before DONE, make sure nothing is left unfinished, stubbed or broken.",
].join("\n");

export type ProtocolInput = {
  task: string;
  targetsKnown: boolean;
  greenfield?: boolean;
  /** Context used by this session, 0–100, when known. */
  contextPct?: number | null;
  /** Blackbox Code autopilot: ask for the NEURO-DONE / NEURO-NEXT status line. */
  autopilot?: boolean;
  /** How far this turn's PLAN can be trusted (its Confidence line). */
  planConfidence?: ConfidenceLevel | null;
  force?: boolean;
};

const PLAN_NOTE: Record<ConfidenceLevel, string> = {
  high: "",
  medium: " Read the PLAN's first target before editing.",
  low: " The PLAN is only a hint: locate the code first.",
};

/** Full protocol once per session; afterwards a one-line reminder with this turn's budget. */
export function protocolSection(ledger: DeliveryLedger, input: ProtocolInput): string {
  const shape = classifyTask(input.task, input.targetsKnown, input.greenfield);
  const empty = input.greenfield ? " The folder is empty. FIRST STEP, this turn: write one small runnable file to disk now (for a web game: index.html with the core loop working, about 200 lines at most; no art polish, settings or extras yet), then end with NEXT. Decide details while writing; do not compose the whole program in your reasoning." : "";
  const pct =
    typeof input.contextPct === "number" && Number.isFinite(input.contextPct)
      ? ` Context ${Math.round(Math.max(0, Math.min(100, input.contextPct)))}% used.`
      : "";
  const status = input.autopilot ? " End with DONE or NEXT: <next step>." : "";
  const planNote = input.planConfidence ? PLAN_NOTE[input.planConfidence] : "";
  if (input.force || ledger.status("neuro:protocol", 0, 0, PROTOCOL_FULL) !== "held") {
    ledger.record("neuro:protocol", 0, 0, PROTOCOL_FULL);
    return [PROTOCOL_FULL, input.autopilot ? AUTOPILOT_NOTE : "", `This turn: ${BUDGET[shape]}${planNote}${empty}${pct}`]
      .filter(Boolean)
      .join("\n");
  }
  return `[symbolic side: recall/plan done, verify after your turn. ${BUDGET[shape]}${planNote}${empty}${pct} Brief prose, complete code.${status}]`;
}

/**
 * A regular chat's side of the pipeline: a conversation, not a project (project
 * and code work belongs to the Coding Agent), with memory across the user's
 * chats. Full once per session, then a one-line reminder.
 */
export const CHAT_PROTOCOL_FULL = [
  "=== CHAT (this app's Chats section) ===",
  "This is a conversation in the app's Chats section, not a coding project: talk with the user and answer directly; code in a reply is fine when they ask for it. The working folder is only scratch space for this chat: don't explore, list or change files there, run commands, or bring up workspaces or projects unless the user asks for something that needs it. Files and images the user attaches are for you to read and look at yourself.",
  "• MEMORY above, when present, is what earlier chats established, recalled for this message by words and by meaning. Build on it instead of asking again; when it differs from what the user says now, the user wins. It is already recalled: don't call neuro_recall for it.",
  "• When the user states something worth keeping across chats (a preference, a fact about them, a decision), record it with neuro_record in one self-contained sentence when that tool is available (type insight; rule for a standing instruction).",
].join("\n");

export const CHAT_PROTOCOL_REMINDER = "[chat: a conversation, not a project; answer directly and build on MEMORY above when present, the user's words win.]";

/** The chats' memory protocol: full once per session, then the reminder. */
export function chatProtocolSection(ledger: DeliveryLedger, force = false): string {
  if (force || ledger.status("neuro:chat-protocol", 0, 0, CHAT_PROTOCOL_FULL) !== "held") {
    ledger.record("neuro:chat-protocol", 0, 0, CHAT_PROTOCOL_FULL);
    return CHAT_PROTOCOL_FULL;
  }
  return CHAT_PROTOCOL_REMINDER;
}

export type TurnStatus = { done: boolean; next: string | null };

/** The autopilot status line at the end of a reply (last one wins). */
export function parseStatus(text: string): TurnStatus {
  const lines = text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean).slice(-8);
  for (let i = lines.length - 1; i >= 0; i--) {
    // Strip markdown, leading emoji / bullets and a "Status:" label.
    const l = lines[i]!
      .replace(/^[`*_>#\s-]+|[`*_\s]+$/g, "")
      .replace(/^[^\p{L}\p{N}]+/u, "")
      .replace(/^(?:status|autopilot|result)\s*[:\-–—]\s*/i, "")
      .replace(/^[`*_\s]+/, "");
    // DONE only counts near the end (a "Done" heading higher up must not stop a run).
    if (i >= lines.length - 3 && /^(?:neuro-)?(?:done|complete|completed|task complete|all done)[\s.!]*$/i.test(l)) return { done: true, next: null };
    // NEXT: / Next step: (the older NEURO-DONE / NEURO-NEXT forms are still understood).
    const m = /^(?:neuro-)?next(?:\s+step)?\s*[:\-–—]\s*(.+)$/i.exec(l);
    if (m) return { done: false, next: m[1]!.replace(/^[`*_\s]+|[`*_\s]+$/g, "") };
  }
  return { done: false, next: null };
}

/** No status line, but the end of the reply says the whole task is finished. */
export function impliesDone(text: string): boolean {
  const tail = text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean).slice(-4).join(" ");
  return (
    /\b(?:the\s+)?(?:task|work|implementation|everything|request|feature|all\s+(?:the\s+)?(?:requested\s+)?(?:changes|work|steps))\s+(?:is|are|has been|have been)\s+(?:now\s+)?(?:fully\s+)?(?:complete|completed|done|finished|implemented)\b/i.test(tail) ||
    /\bnothing (?:else|more|left) to do\b/i.test(tail)
  );
}

/** Mid-turn steer when a turn keeps thinking without touching anything. */
export const LONG_THINK_NUDGE =
  "Blackbox Code: you have been reasoning for a long time without changing anything. Stop designing in thought: " +
  "create or edit the first files now with your file tools, then continue incrementally.";

/** Thought characters since the last tool call that trigger the steer (≈4k tokens). */
export const LONG_THINK_CHARS = 16000;
