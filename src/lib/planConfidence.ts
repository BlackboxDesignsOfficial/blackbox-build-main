/**
 * How far the model should trust a PLAN. Each planner scores its plan from the
 * evidence behind it, symbolically: how well the first target matches the
 * task (by its words, or by meaning when the embedding model grounds the
 * request in the code), whether words and meaning agree on it, how clearly it
 * beats the other candidates, how focused the plan is, and what memory says
 * about similar tasks (solved before, failed before). The scale is shared with
 * the Rust planner (`neuro_agents.rs`):
 *
 *   high    start at the plan's first target
 *   medium  read the first target before editing; adjust if it does not fit
 *   low     a hint only: locate the code first
 *
 * The plan carries it as a `Confidence:` line, and the protocol turns it into
 * the turn's approach (go straight to the targets, or find the code first).
 */

export type ConfidenceLevel = "high" | "medium" | "low";

export type PlanSignals = {
  /** How well the first target matches the task (0–1; 1 when the task names it): by words or by meaning, whichever is stronger. */
  matched: number;
  /** How far the best candidate leads the runner-up (0–1); null with a single candidate. */
  margin: number | null;
  /** Targets the plan asks to edit. */
  targets: number;
  /** A similar task was solved before (memory). */
  prior?: boolean;
  /** A similar attempt failed at one of the targets (memory). */
  failedBefore?: boolean;
  /** A target's name is defined in more than one file. */
  duplicates?: boolean;
  /** A candidate file does not parse. */
  broken?: boolean;
  /** The planner itself recommends reading before deciding. */
  investigate?: boolean;
  /** Serious concerns the critic raised about the recommended step. */
  concerns?: number;
  /** Words and meaning (the embedding model) both point at the first target. */
  agree?: boolean;
};

export type PlanConfidence = { score: number; level: ConfidenceLevel; reasons: string[] };

const clamp = (n: number, lo = 0, hi = 1) => Math.min(hi, Math.max(lo, n));

/** The score (0.05–0.95) and level for a plan's evidence. */
export function scorePlan(s: PlanSignals, reasons: string[] = []): PlanConfidence {
  const focus = s.targets === 0 ? 0.3 : s.targets <= 2 ? 1 : s.targets <= 4 ? 0.75 : s.targets <= 6 ? 0.55 : 0.4;
  let v = 0.1 + 0.45 * clamp(s.matched) + 0.25 * clamp(s.margin ?? 0.5) + 0.2 * focus;
  if (s.prior) v += 0.08;
  if (s.agree) v += 0.06;
  if (s.failedBefore) v -= 0.12;
  if (s.duplicates) v -= 0.08;
  if (s.broken) v -= 0.1;
  v -= 0.06 * Math.min(s.concerns ?? 0, 2);
  if (s.investigate) v = Math.min(v, 0.4);
  const score = Math.round(clamp(v, 0.05, 0.95) * 100) / 100;
  const level: ConfidenceLevel = score >= 0.7 ? "high" : score >= 0.45 ? "medium" : "low";
  return { score, level, reasons: reasons.slice(0, 3) };
}

const ADVICE: Record<ConfidenceLevel, string> = {
  high: "start at the first target",
  medium: "read the first target before editing; adjust if it does not fit",
  low: "a hint only: locate the code first",
};

/** The plan's `Confidence:` line (the same text the Rust planner writes). */
export function confidenceLine(c: PlanConfidence): string {
  const why = c.reasons.length ? ` (${c.reasons.join("; ")})` : "";
  return `Confidence: ${c.level} ${c.score.toFixed(2)} · ${ADVICE[c.level]}${why}`;
}

/** The level a plan states, or null for a plan without a confidence line. */
export function planConfidenceOf(plan: string | null | undefined): ConfidenceLevel | null {
  const m = plan ? /^Confidence: (high|medium|low)\b/m.exec(plan) : null;
  return (m?.[1] as ConfidenceLevel | undefined) ?? null;
}

const STOP = new Set(
  "the and for with that this from into make add use fix change update file files code please should would could some more also then when what".split(" "),
);

/** The task's content words (what a target has to match). */
export function planTerms(task: string): string[] {
  const words = task.toLowerCase().match(/[a-z][a-z0-9_]{2,}/g) ?? [];
  return [...new Set(words.filter((w) => !STOP.has(w)))].slice(0, 12);
}

const escapeRe = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** True when the task names the symbol as a word. */
export function namedInTask(task: string, name: string): boolean {
  return !!name && new RegExp(`(^|[^\\w$])${escapeRe(name)}([^\\w$]|$)`, "i").test(task);
}

/**
 * How well a target matches the task (0–1): 1 when the task names it, else the
 * share of the task's terms (at most six count) found in `matched` (terms an
 * index already matched) or in the target's name and body.
 */
export function targetMatch(task: string, name: string, opts: { matched?: readonly string[]; body?: string } = {}): number {
  if (namedInTask(task, name)) return 1;
  const terms = planTerms(task);
  if (!terms.length) return 0;
  const found = opts.matched
    ? opts.matched.length
    : (() => {
        const text = `${name.replace(/([a-z0-9])([A-Z])/g, "$1 $2").replace(/[_$]+/g, " ")} ${opts.body ?? ""}`.toLowerCase();
        return terms.filter((t) => text.includes(t)).length;
      })();
  return clamp(found / Math.min(terms.length, 6));
}

/** How far the best score leads the runner-up (null with fewer than two). */
export function scoreMargin(scores: readonly number[]): number | null {
  const sorted = [...scores].sort((a, b) => b - a);
  if (sorted.length < 2 || !(sorted[0]! > 0)) return null;
  return clamp((sorted[0]! - sorted[1]!) / sorted[0]!);
}

/** Reasons for the match and the margin, in the planners' words. */
export function matchReasons(task: string, name: string | undefined, matched: number, scores: readonly number[]): string[] {
  const out: string[] = [];
  if (name && namedInTask(task, name)) out.push(`${name} is named in the task`);
  else if (name && matched > 0) out.push(`${name} matches ${Math.round(matched * 100)}% of the task's terms`);
  const margin = scoreMargin(scores);
  if (margin != null && margin >= 0.35) out.push("clear best candidate");
  else if (margin != null && margin < 0.1) {
    const top = Math.max(...scores);
    out.push(`${scores.filter((s) => s >= top * 0.9).length} candidates score alike`);
  }
  return out;
}
