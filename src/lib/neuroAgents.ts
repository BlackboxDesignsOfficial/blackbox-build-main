/**
 * Propose / critique micro agents (atom-mcp `agent-a.js` → `agent-b.js`).
 *
 * Neither writes code and neither calls a model. They run in the send path,
 * on the files you attached, in a few milliseconds, and hand the model a
 * short ranked plan with real line ranges, so it does not spend a turn
 * finding where the change goes or repeating a mistake already on record.
 *
 *   Agent A, proposer   strategy catalogue × evidence. Signals are scored:
 *                       a word in the task is weak, a symbol that really exists
 *                       and ranks for the task (BM25 fusion) is strong, a
 *                       recalled `solution` from memory is strongest.
 *   Agent B, critic     answers against the files, not the wording: blast
 *                       radius (call sites), file health (verify), size,
 *                       duplication risk, and failures already on record.
 *                       Findings carry a severity cost; a blocker rules the
 *                       approach out instead of merely ranking it lower.
 */

import { neuroMemorySearch, type NeuroMemoryHit } from "@/lib/api/neuroMemory";
import { estimateTokens, outlineSymbols, type OutlineSymbol, type PackFile } from "@/lib/contextPack";
import { hybridScores } from "@/lib/neuroBm25";
import { baseName } from "@/lib/neuroVerify";
import { displayPath, failingFiles } from "@/lib/neuroTurn";
import { confidenceLine, matchReasons, scoreMargin, scorePlan, targetMatch, type PlanConfidence } from "@/lib/planConfidence";

export const PLAN_HEADER = "=== PLAN (symbolic propose → critique · advisory, check before acting) ===";
const PLAN_BUDGET = 360;
const MAX_PROPOSALS = 3;
const BIG_SYMBOL_LINES = 120;
const REFACTOR_LINES = 60;

/* ------------------------------------------------------------------ */
/* Evidence                                                            */
/* ------------------------------------------------------------------ */

export type Target = { path: string; name: string; kind: string; start: number; end: number; score: number };

type Facts = {
  task: string;
  words: Set<string>;
  files: Array<{ path: string; text: string; lines: string[]; symbols: OutlineSymbol[] }>;
  ranked: Target[];
  failing: Array<{ path: string; line: number | null; message: string }>;
  solutions: NeuroMemoryHit[];
};

function taskWords(task: string): Set<string> {
  return new Set(task.toLowerCase().match(/[a-z][a-z'-]*/g) ?? []);
}

function hits(facts: Facts, words: readonly string[]): number {
  const lower = facts.task.toLowerCase();
  let n = 0;
  for (const word of words) {
    if (word.includes(" ") ? lower.includes(word) : facts.words.has(word)) n += 1;
  }
  return Math.min(n, 3);
}

function rankTargets(task: string, files: Facts["files"]): Target[] {
  const docs: Array<{ name: string; path: string; body: string; symbol: OutlineSymbol }> = [];
  for (const file of files) {
    for (const symbol of file.symbols) {
      if (!symbol.leaf) continue;
      docs.push({
        name: symbol.name,
        path: file.path,
        body: file.lines.slice(symbol.start - 1, symbol.end).join("\n"),
        symbol,
      });
    }
  }
  if (!docs.length || !task.trim()) return [];
  const scores = hybridScores(task, docs);
  return docs
    .map((doc, i) => ({
      path: doc.path,
      name: doc.name,
      kind: doc.symbol.kind,
      start: doc.symbol.start,
      end: doc.symbol.end,
      score: scores[i] ?? 0,
    }))
    .filter((target) => target.score > 0)
    .sort((a, b) => b.score - a.score || a.start - b.start)
    .slice(0, 5);
}

/** Calls of `name(` in the attached files, outside the symbol's own body. */
export function callSites(target: Target, files: Facts["files"]): number {
  const re = new RegExp(`(?<![\\w$.])${target.name.replace(/[$]/g, "\\$")}\\s*\\(`, "g");
  let count = 0;
  for (const file of files) {
    file.lines.forEach((line, i) => {
      if (file.path === target.path && i + 1 >= target.start && i + 1 <= target.end) return;
      count += line.match(re)?.length ?? 0;
    });
  }
  return count;
}

const where = (t: Target) => `${t.path}:${t.start}-${t.end} ${t.name}`;

/* ------------------------------------------------------------------ */
/* Agent A: proposer                                                   */
/* ------------------------------------------------------------------ */

export type Proposal = {
  id: string;
  title: string;
  weight: number;
  targets: Target[];
  steps: string[];
};

type Strategy = {
  id: string;
  title: string;
  words: readonly string[];
  needs: (facts: Facts, wordHits: number) => boolean;
  weight: (facts: Facts, wordHits: number) => number;
  build: (facts: Facts) => Pick<Proposal, "targets" | "steps">;
};

const FIX_WORDS = ["fix", "bug", "broken", "wrong", "incorrect", "fails", "failing", "error", "crash", "never", "always", "should", "issue"];
const EXTEND_WORDS = ["add", "also", "include", "support", "extend", "more", "another", "option", "toggle", "setting"];
const NEW_WORDS = ["add", "new", "create", "implement", "introduce", "build", "write"];
const REFACTOR_WORDS = ["refactor", "extract", "split", "too long", "cleanup", "clean up", "simplify", "reorganise", "reorganize", "rename"];
const DUP_WORDS = ["duplicate", "duplicated", "twice", "copies", "same code", "repeated"];
const ASK_WORDS = ["why", "how", "investigate", "understand", "where", "what", "explain"];

const top = (facts: Facts) => facts.ranked[0];

const STRATEGIES: Strategy[] = [
  {
    id: "repair-parse",
    title: "Fix the parse break before anything else",
    words: [],
    needs: (facts) => facts.failing.length > 0,
    weight: () => 12,
    build: (facts) => ({
      targets: [],
      steps: facts.failing.slice(0, 3).map((f) => {
        const at = f.line ?? 1;
        return `Open ${f.path}:${Math.max(1, at - 10)}-${at + 10} only and fix: ${f.message.split(" — ")[0]}`;
      }),
    }),
  },
  {
    id: "reuse-solution",
    title: "Do what worked last time",
    words: [],
    needs: (facts) => (facts.solutions[0]?.coverage ?? 0) >= 0.25,
    weight: (facts) => 5 + Math.min((facts.solutions[0]?.coverage ?? 0) * 4, 4),
    build: (facts) => {
      const t = top(facts);
      return {
        targets: t ? [t] : [],
        steps: [
          `Recalled ${facts.solutions[0]!.entry.type}: ${facts.solutions[0]!.entry.content.slice(0, 160)}`,
          t ? `Apply the same shape at ${where(t)}` : "Locate the matching code first, then apply it",
        ],
      };
    },
  },
  {
    id: "fix-in-place",
    title: "Edit the existing implementation",
    words: FIX_WORDS,
    needs: (facts) => !!top(facts),
    weight: (_facts, w) => 2 + 1.5 * w + 2,
    build: (facts) => ({
      targets: facts.ranked.slice(0, 2),
      steps: [`Change ${where(top(facts)!)} in place; keep its signature`],
    }),
  },
  {
    id: "extend-existing",
    title: "Extend what is already there",
    words: EXTEND_WORDS,
    needs: (facts, w) => !!top(facts) && w > 0,
    weight: (_facts, w) => 1.5 + 1.5 * w + 2,
    build: (facts) => ({
      targets: [top(facts)!],
      steps: [`Extend ${where(top(facts)!)} rather than adding a parallel path`],
    }),
  },
  {
    id: "add-new-unit",
    title: "Write something new, beside its neighbours",
    words: NEW_WORDS,
    needs: (_facts, w) => w > 0,
    weight: (facts, w) => 1 + 1.5 * w + (top(facts) ? 1 : 0),
    build: (facts) => {
      const t = top(facts);
      return {
        targets: t ? [t] : [],
        steps: [
          t
            ? `Add the new unit in ${t.path} after line ${t.end}, beside ${t.name}, following its conventions`
            : "Add the new unit beside the closest existing code",
        ],
      };
    },
  },
  {
    id: "refactor-extract",
    title: "Pull the part that is doing too much out",
    words: REFACTOR_WORDS,
    needs: (facts, w) => w > 0 && facts.ranked.some((t) => t.end - t.start + 1 >= REFACTOR_LINES),
    weight: (_facts, w) => 1 + 2 * w + 2,
    build: (facts) => {
      const big = facts.ranked.find((t) => t.end - t.start + 1 >= REFACTOR_LINES)!;
      return { targets: [big], steps: [`Extract from ${where(big)} (${big.end - big.start + 1} lines); keep the call shape`] };
    },
  },
  {
    id: "remove-duplication",
    title: "Collapse the copies first",
    words: DUP_WORDS,
    needs: (_facts, w) => w > 0,
    weight: (_facts, w) => 1 + 2 * w,
    build: (facts) => ({
      targets: facts.ranked.slice(0, 2),
      steps: ["Merge the copies into one, then make the change once"],
    }),
  },
  {
    id: "investigate",
    title: "Find out before deciding",
    words: ASK_WORDS,
    needs: () => true,
    weight: (facts, w) => 0.5 + w + (top(facts) ? 0 : 1.5),
    build: (facts) => ({
      targets: facts.ranked.slice(0, 2),
      steps: [
        facts.ranked.length
          ? `Read ${facts.ranked.slice(0, 2).map(where).join(" and ")} first`
          : "Read the skeleton in the pack; fetch only the ranges it names",
      ],
    }),
  },
];

export function propose(facts: Facts): Proposal[] {
  const out: Proposal[] = [];
  for (const strategy of STRATEGIES) {
    const w = hits(facts, strategy.words);
    if (!strategy.needs(facts, w)) continue;
    out.push({ id: strategy.id, title: strategy.title, weight: strategy.weight(facts, w), ...strategy.build(facts) });
  }
  return out.sort((a, b) => b.weight - a.weight).slice(0, MAX_PROPOSALS);
}

/* ------------------------------------------------------------------ */
/* Agent B: critic                                                     */
/* ------------------------------------------------------------------ */

export type Severity = "blocker" | "major" | "minor" | "note";
const SEVERITY_COST: Record<Severity, number> = { blocker: 100, major: 12, minor: 3, note: 0 };

export type Finding = { severity: Severity; text: string };
export type Critique = Proposal & { score: number; blocked: boolean; findings: Finding[] };

export function critique(proposals: readonly Proposal[], facts: Facts, warnings: readonly NeuroMemoryHit[]): Critique[] {
  const names = new Map<string, Target>();
  for (const file of facts.files) {
    for (const symbol of file.symbols) {
      names.set(symbol.name.toLowerCase(), {
        path: file.path,
        name: symbol.name,
        kind: symbol.kind,
        start: symbol.start,
        end: symbol.end,
        score: 0,
      });
    }
  }
  const identifiers = facts.task.match(/[A-Za-z_$][\w$]{3,}/g) ?? [];

  const judged = proposals.map((proposal) => {
    const findings: Finding[] = [];
    if (!proposal.targets.length && proposal.id !== "repair-parse" && proposal.id !== "investigate") {
      findings.push({ severity: "minor", text: "no concrete target in the attached files" });
    }
    for (const target of proposal.targets) {
      const calls = callSites(target, facts.files);
      if (calls > 5) findings.push({ severity: "major", text: `${target.name} has ${calls} call sites in the attached files` });
      else if (calls > 0) findings.push({ severity: "minor", text: `${target.name} has ${calls} call site(s)` });
      const span = target.end - target.start + 1;
      if (span > BIG_SYMBOL_LINES && proposal.id !== "refactor-extract") {
        findings.push({ severity: "minor", text: `${target.name} is ${span} lines; edit by range, not whole` });
      }
      const broken = facts.failing.find((f) => f.path === target.path || baseName(f.path) === baseName(target.path));
      if (broken && proposal.id !== "repair-parse") {
        findings.push({ severity: "major", text: `${broken.path} does not parse${broken.line != null ? ` at line ${broken.line}` : ""}` });
      }
    }
    if (proposal.id === "add-new-unit") {
      const existing = identifiers.map((id) => names.get(id.toLowerCase())).find(Boolean);
      if (existing) {
        findings.push({
          severity: "blocker",
          text: `${existing.name} already exists at ${existing.path}:${existing.start}; a second copy is duplication`,
        });
      }
    }
    for (const hit of warnings) {
      const text = hit.entry.content.toLowerCase();
      const touches = proposal.targets.some(
        (t) => text.includes(t.name.toLowerCase()) || text.includes(baseName(t.path).toLowerCase()),
      );
      if (!touches) continue;
      findings.push({
        severity: hit.entry.type === "failure" ? "major" : "minor",
        text: `${hit.entry.type} on record: ${hit.entry.content.slice(0, 120)}`,
      });
    }
    const cost = findings.reduce((sum, f) => sum + SEVERITY_COST[f.severity], 0);
    return {
      ...proposal,
      findings,
      blocked: findings.some((f) => f.severity === "blocker"),
      score: Math.round(proposal.weight * 10 - cost),
    };
  });
  return judged.sort((a, b) => Number(a.blocked) - Number(b.blocked) || b.score - a.score);
}

/* ------------------------------------------------------------------ */
/* Debate → plan section                                               */
/* ------------------------------------------------------------------ */

export function renderPlan(judged: readonly Critique[], confidence?: PlanConfidence): string | null {
  const viable = judged.filter((c) => !c.blocked);
  const best = viable[0];
  if (!best) return null;
  const lines = [PLAN_HEADER, ...(confidence ? [confidenceLine(confidence)] : []), `Recommended: ${best.title}`];
  for (const step of best.steps) lines.push(`  → ${step}`);
  const concerns = best.findings.filter((f) => f.severity !== "note");
  if (concerns.length) lines.push(`  watch: ${concerns.map((f) => f.text).join("; ")}`);
  const others = judged.filter((c) => c !== best);
  if (others.length) {
    lines.push(
      "Also weighed: " +
        others
          .map((c) => {
            const worst =
              c.findings.find((f) => f.severity === "blocker") ??
              c.findings.find((f) => f.severity === "major");
            if (c.blocked) return `${c.title} (ruled out: ${worst?.text ?? "blocked"})`;
            return worst ? `${c.title} (${worst.text})` : c.title;
          })
          .join(" · "),
    );
  }
  let text = lines.join("\n");
  while (estimateTokens(text) > PLAN_BUDGET && lines.length > 3) {
    lines.splice(lines.length - 1, 1);
    text = lines.join("\n");
  }
  return text;
}

export type MicroAgentDeps = { search?: typeof neuroMemorySearch };

/**
 * Run A then B over the attached files. Null when there is nothing worth
 * saying: no files, a task with no code-shaped content, or no viable plan.
 */
export async function runMicroAgents(
  input: {
    task: string;
    files: readonly PackFile[];
    sessionId: string | null | undefined;
    project: string | null;
  },
  deps: MicroAgentDeps = {},
): Promise<string | null> {
  const search = deps.search ?? neuroMemorySearch;
  const task = input.task.trim();
  const failing = failingFiles(input.sessionId);
  if (!input.files.length && !failing.length) return null;
  if (!task && !failing.length) return null;

  const files = input.files.map((file) => {
    const path = displayPath(file.path, input.project);
    return { path, text: file.text, lines: file.text.split("\n"), symbols: outlineSymbols(path, file.text) };
  });
  const ranked = rankTargets(task, files);
  const query = [task, ...ranked.map((t) => `${t.name} ${baseName(t.path)}`)].join("\n");

  let solutions: NeuroMemoryHit[] = [];
  let warnings: NeuroMemoryHit[] = [];
  try {
    [solutions, warnings] = await Promise.all([
      search({ query, types: ["solution", "pattern"], project: input.project, minMatched: 2, limit: 3 }),
      search({ query, types: ["failure", "lesson", "rule"], project: input.project, minMatched: 2, limit: 6, markUsed: false }),
    ]);
  } catch {
    /* memory unavailable: the agents still reason over the files */
  }

  const facts: Facts = { task, words: taskWords(task), files, ranked, failing, solutions };
  const proposals = propose(facts);
  if (proposals.length < 2 && proposals[0]?.id !== "repair-parse") return null;
  const judged = critique(proposals, facts, warnings);
  const best = judged.find((c) => !c.blocked);
  return renderPlan(judged, best ? microConfidence(best, facts) : undefined);
}

/** The plan's confidence: how well its first target fits the task, how clearly it leads, and what memory says. */
function microConfidence(best: Critique, facts: Facts): PlanConfidence {
  const first = best.targets[0];
  const file = first ? facts.files.find((f) => f.path === first.path) : undefined;
  const body = first && file ? file.lines.slice(first.start - 1, first.end).join("\n") : "";
  const matched = first ? targetMatch(facts.task, first.name, { body }) : 0;
  const scores = facts.ranked.map((t) => t.score);
  const onRecord = (f: Finding) => f.text.startsWith("failure on record");
  const broken = best.id !== "repair-parse" && best.targets.some((t) => facts.failing.some((f) => f.path === t.path || baseName(f.path) === baseName(t.path)));
  const reasons = matchReasons(facts.task, first?.name, matched, scores);
  if (facts.solutions.length) reasons.push("a similar task was solved before");
  if (best.findings.some(onRecord)) reasons.push("a similar attempt failed at a target");
  if (broken) reasons.push("a target file does not parse");
  return scorePlan(
    {
      matched,
      margin: scoreMargin(scores),
      targets: best.targets.length,
      prior: facts.solutions.length > 0,
      failedBefore: best.findings.some(onRecord),
      broken,
      investigate: best.id === "investigate",
      concerns: best.findings.filter((f) => (f.severity === "major" || f.severity === "blocker") && !onRecord(f)).length,
    },
    reasons,
  );
}
