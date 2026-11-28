/**
 * Proactive rule surfacing (atom-mcp `rule-injection.js` / `inject_rules`):
 * the symbolic side speaking up before the model writes anything.
 *
 * Every send gets, within a small budget and only once per session each:
 *   1. the VERIFY note, when the last turn left a file broken
 *   2. rules and failures recalled for the task and the attached paths
 *      (rules scoped by a `files` glob are always included for a match)
 *   3. one short line teaching the model how to record a rule
 *
 * The delivery ledger is the same one the context pack uses, so a rule that
 * is still sitting above in the conversation is not paid for again.
 */

import {
  neuroMemoryList,
  neuroMemorySearch,
  type NeuroMemoryEntry,
} from "@/lib/api/neuroMemory";
import { estimateTokens, type DeliveryLedger } from "@/lib/contextPack";
import { baseName, enforceableRule, ruleAppliesToPath } from "@/lib/neuroVerify";
import { displayPath, peekVerifyNote } from "@/lib/neuroTurn";

export const NEURO_MARK = "=== NEUROSYMBOLIC";
const RULES_BUDGET = 450;
const MAX_RULES = 6;
const MAX_RULE_CHARS = 220;
const QUERY_CHARS = 2400;

export const NEURO_MARKER_HELP =
  "Blackbox Build neurosymbolic layer is on. Optional MCP helpers (server blackbox-neuro, names may carry a blackbox-neuro__ prefix; " +
  "call them directly, never search the web for them): " +
  "neuro_check = check a proposed edit to existing code (duplicates, parse, rules, types); " +
  "neuro_locate / neuro_graph = find code or a symbol's callers in a large codebase; " +
  "neuro_verify = deterministic syntax and rule check; " +
  "neuro_record = save a lesson for later sessions (forbid/require + files makes a rule machine-checked). " +
  "Recall and planning already ran for this message, so don't call neuro_plan or neuro_recall; edited files are verified automatically after your turn. " +
  "Blocks from the app: VERIFY = files your last turn left broken, fix first; ACTIVE RULES = recalled memory, follow it; " +
  "PLAN = file:line targets with a Confidence line (high: start there; medium: read the first target first; low: only a hint, locate first); CONTEXT PACK = summarised files, read only the ranges you still need. " +
  "Without the tools, end your reply with `NEURO-RULE: <sentence>` (optional `[forbid: /regex/]` `[files: *.rs]`) or `NEURO-FAILURE: <sentence>`.";

export type NeuroRecallDeps = {
  search?: typeof neuroMemorySearch;
  list?: typeof neuroMemoryList;
};

function ruleLine(entry: NeuroMemoryEntry): string {
  const flat = entry.content.replace(/\s+/g, " ").trim();
  const text = flat.length > MAX_RULE_CHARS ? `${flat.slice(0, MAX_RULE_CHARS - 1)}…` : flat;
  const scope = typeof entry.metadata?.files === "string" ? ` (${entry.metadata.files})` : "";
  const core = entry.metadata?.source === "core" ? " · core" : "";
  return `• [${entry.type}${core}]${scope} ${text}`;
}

async function collectEntries(
  task: string,
  paths: readonly string[],
  project: string | null,
  deps: NeuroRecallDeps,
): Promise<NeuroMemoryEntry[]> {
  const search = deps.search ?? neuroMemorySearch;
  const list = deps.list ?? neuroMemoryList;
  const shown = paths.map((path) => displayPath(path, project));
  const out: NeuroMemoryEntry[] = [];
  const seen = new Set<string>();
  const push = (entry: NeuroMemoryEntry) => {
    if (seen.has(entry.id) || out.length >= MAX_RULES) return;
    seen.add(entry.id);
    out.push(entry);
  };

  if (shown.length) {
    try {
      const rules = await list({ types: ["rule"] });
      for (const entry of rules) {
        const rule = enforceableRule(entry);
        const files = typeof entry.metadata?.files === "string" ? entry.metadata.files : "";
        if (!files) continue;
        const probe = rule ?? { id: entry.id, content: entry.content, pattern: "", polarity: "absent" as const, files };
        if (shown.some((path) => ruleAppliesToPath(probe, path))) push(entry);
      }
    } catch {
      /* listing failed: recall below still runs */
    }
  }

  const query = [task, ...shown, ...shown.map((path) => baseName(path))].join("\n").slice(0, QUERY_CHARS);
  if (query.trim()) {
    try {
      const hits = await search({
        query,
        types: ["rule", "failure"],
        project,
        minMatched: 2,
        limit: MAX_RULES,
      });
      for (const hit of hits) push(hit.entry);
    } catch {
      /* memory unavailable: send without it */
    }
  }
  return out;
}

/**
 * The block placed between the user's text and the context pack.
 * Null when there is nothing new to say this turn.
 */
export async function buildNeuroPreamble(
  input: {
    task: string;
    /** Attached file paths, absolute or project-relative. */
    paths: readonly string[];
    sessionId: string | null | undefined;
    project: string | null;
    ledger: DeliveryLedger;
    /** Edit-resend: the previous turn is gone, so held items are sent again. */
    force?: boolean;
    /** Whether the tool help belongs here (default: files attached or a project). */
    help?: boolean;
  },
  deps: NeuroRecallDeps = {},
): Promise<string | null> {
  const { ledger, force } = input;
  const fresh = (id: string, text: string) => force || ledger.status(id, 0, 0, text) !== "held";
  const parts: string[] = [];

  const note = peekVerifyNote(input.sessionId);
  if (note && fresh("neuro:verify", note)) {
    parts.push(note);
    ledger.record("neuro:verify", 0, 0, note);
  }

  const entries = await collectEntries(input.task, input.paths, input.project, deps);
  const lines: string[] = [];
  let used = 0;
  let held = 0;
  for (const entry of entries) {
    const line = ruleLine(entry);
    const id = `neuro:mem:${entry.id}`;
    if (!fresh(id, line)) {
      held += 1;
      continue;
    }
    const cost = estimateTokens(line);
    if (used + cost > RULES_BUDGET) break;
    used += cost;
    lines.push(line);
    ledger.record(id, 0, 0, line);
  }
  if (lines.length) {
    parts.push(
      [
        "=== ACTIVE RULES (recalled from this project's memory — follow them) ===",
        ...lines,
        ...(held ? [`${held} more already shown earlier in this conversation still apply.`] : []),
      ].join("\n"),
    );
  }

  const codingTurn = input.help ?? (input.paths.length > 0 || !!input.project?.trim());
  if (codingTurn && fresh("neuro:help", NEURO_MARKER_HELP)) {
    parts.push(NEURO_MARKER_HELP);
    ledger.record("neuro:help", 0, 0, NEURO_MARKER_HELP);
  }

  if (!parts.length) return null;
  return [`${NEURO_MARK} (memory + verify for this turn) ===`, ...parts].join("\n\n");
}
