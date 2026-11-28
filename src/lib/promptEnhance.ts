/**
 * Prompt enhancement for Blackbox Code, done by the symbolic side (no model
 * call): before a message goes to the Grok Build CLI, add what the workspace
 * knows that the message relies on but does not say. Each addition is gated
 * on relevance, so a message that needs nothing gets nothing.
 *
 *   references  "this / it / the selection" → the actual file and lines
 *   problems    asking for a fix → the editor's current problems in that file
 *   run output  mentioning errors or running → the last failed run's output
 *   history     similar tasks solved before (what changed) or failed before
 *   done means  what finished looks like for this kind of task
 */

import { fusedRecall } from "@/lib/fusedRecall";
import { classifyTask } from "@/lib/neuroProtocol";

export type EnhanceInput = {
  text: string;
  folder: string;
  activeFile?: string | null;
  selection?: { start: number; end: number } | null;
  problems?: Array<{ line: number; message: string; severity?: string }>;
  lastRun?: { command: string; exitCode: number | null; stderr: string; stdout: string; timedOut: boolean } | null;
};

export type EnhanceDeps = {
  search?: (q: { query: string; project: string }) => Promise<Array<{ type: string; content: string; tags?: string[] }>>;
};

const DEICTIC = /\b(this|that|it|here|the selection|selected|this file|current file|the file|this page|this code)\b/i;
const FIXISH = /\b(fix|error|errors|bug|bugs|broken|issue|issues|problem|problems|warning|warnings|lint|fail|fails|failing|crash|wrong|not working|doesn'?t work)\b/i;
const DRAWISH =
  /\b(draw|drawing|drawn|sprite|sprites|canvas|svg|illustrat\w*|render|paint\w*|artwork|pixel art|avatar|character|clothing|clothes|outfit|dress|shirt|jacket|pants|skirt|hat|shoes?|fabric|jewel\w*|ring|necklace|earrings?|bracelet|gems?|diamond|pearls?|car|cars|vehicle|truck|wheels?)\b/i;
const DRAW_TAGS = /^(drawing|clothing|jewelry|gems|pearls|cars|vehicles|canvas|svg|dress|characters|hair|plants|glass|fire|buildings|animation|css)$/;
const RUNISH = /\b(run|runs|running|error|exception|traceback|crash|crashes|output|stderr|exit code|fails|failing|fix)\b/i;

const DONE_MEANS: Record<string, string> = {
  build: "Done means: it opens or runs without errors and every requested part works, with no placeholders left at the end. Get a small working version on disk early, then add the rest step by step.",
  explore: "Done means: the requested change is in place and nothing unrelated changed.",
  targeted: "Done means: the requested change is in place at the targets and nothing unrelated changed.",
  open: "Done means: every affected file is consistent, it still builds or runs, and the user can see what changed.",
};

async function defaultSearch(q: { query: string; project: string }): Promise<Array<{ type: string; content: string; tags?: string[] }>> {
  // BM25 + embeddings (when an embed model is set up) + graph expansion.
  return (await fusedRecall(q.query, q.project, 8)).map((e) => ({ type: e.type, content: e.content, tags: e.tags }));
}

const baseName = (p: string) => p.replace(/\\/g, "/").split("/").pop() || p;

/** The context lines to add (empty when the message needs nothing). */
export async function enhancePrompt(input: EnhanceInput, deps: EnhanceDeps = {}): Promise<string[]> {
  const text = input.text.trim();
  if (!text) return [];
  const out: string[] = [];
  const file = input.activeFile ?? null;

  if (file && DEICTIC.test(text)) {
    const where = input.selection ? `${file} lines ${input.selection.start}-${input.selection.end} (selected)` : `${file} (open in the editor)`;
    out.push(`"this / it" refers to ${where}.`);
  }

  const problems = (input.problems ?? []).filter((p) => p.severity !== "advice");
  if (file && problems.length && FIXISH.test(text)) {
    const list = problems.slice(0, 6).map((p) => `line ${p.line}: ${p.message}`).join("; ");
    out.push(`Current problems in ${baseName(file)}: ${list}${problems.length > 6 ? ` (+${problems.length - 6} more)` : ""}.`);
  }

  const run = input.lastRun;
  if (run && (run.exitCode !== 0 || run.timedOut) && RUNISH.test(text)) {
    const tail = (run.stderr || run.stdout).trim().split("\n").slice(-12).join("\n").slice(-900);
    out.push(`Last run: \`${run.command}\` ${run.timedOut ? "timed out" : `exited ${run.exitCode ?? "?"}`}${tail ? `:\n${tail}` : "."}`);
  }

  const shape = classifyTask(text, false);
  if (shape !== "quick" && text.split(/\s+/).length >= 3) {
    try {
      const hits = await (deps.search ?? defaultSearch)({ query: text, project: input.folder });
      const solved = hits.find((h) => h.type === "solution");
      const failed = hits.find((h) => h.type === "failure");
      if (solved) out.push(`A similar task was solved before: ${solved.content.slice(0, 260)}`);
      if (failed) out.push(`A similar attempt did not work before (avoid repeating it): ${failed.content.slice(0, 220)}`);
    } catch {
      /* memory unavailable: enhance without history */
    }
  }

  // Drawing an object: the html5-drawing pack's most relevant guidance, so quality does not depend on recall rank.
  if (DRAWISH.test(text)) {
    try {
      const hits = await (deps.search ?? defaultSearch)({ query: `${text} drawing quality`, project: input.folder });
      const tips = hits.filter((h) => (h.tags ?? []).some((t) => DRAW_TAGS.test(t))).slice(0, 4);
      for (const h of tips) out.push(`Drawing guidance: ${h.content.slice(0, 320)}`);
    } catch {
      /* drawing guidance is optional */
    }
  }

  if (shape !== "quick" && DONE_MEANS[shape]) out.push(DONE_MEANS[shape]);
  return out;
}

/** The block appended to the user's message. */
export function renderEnhancement(lines: string[]): string {
  return lines.length ? `=== REQUEST CONTEXT (added by Blackbox Code from the workspace) ===\n${lines.map((l) => `• ${l}`).join("\n")}` : "";
}
