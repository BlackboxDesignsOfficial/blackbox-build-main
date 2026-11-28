/**
 * HTML / CSS checking for Blackbox Build, from atom-html5's linter (vendored):
 * structure, tag balance, attributes, embedded scripts, CSS, and the
 * html5-css3 pack's enforceable rules. Severity is the point: an error is a
 * broken page, a warning will bite, advice is what the book would say. Only
 * errors fail the turn-end verify, so the CLI is never sent noise.
 */

import type { VerifyIssue } from "@/lib/neuroVerify";
import { lint, render, type LintFinding, type LintReport } from "@/lib/vendor/htmlLint";

export type { LintFinding, LintReport };

export const isMarkupPath = (path: string): boolean => /\.(html?|xhtml|css)$/i.test(path);

/** Every finding (pack rules included) for the editor; [] for other file types. */
export function lintMarkup(path: string, text: string): LintFinding[] {
  if (!isMarkupPath(path)) return [];
  try {
    return lint(text, { file: path, memoryRules: true }).findings;
  } catch {
    return [];
  }
}

export function lintMarkupReport(path: string, text: string): string | null {
  if (!isMarkupPath(path)) return null;
  try {
    return render(lint(text, { file: path, memoryRules: true }));
  } catch {
    return null;
  }
}

/**
 * Turn-end verify: markup errors only, and only the deterministic checks
 * (pack and memory rules are already applied by the verifier's rule check,
 * so nothing is reported twice).
 */
export function markupVerifyIssues(path: string, text: string): VerifyIssue[] {
  if (!isMarkupPath(path)) return [];
  let findings: LintFinding[];
  try {
    findings = lint(text, { file: path, memoryRules: false, ctx: { noPack: true } }).findings;
  } catch {
    return [];
  }
  return findings
    .filter((f) => f.severity === "error" && !f.source)
    .map((f) => ({
      check: "rule" as const,
      line: f.line ?? null,
      message: `markup: ${f.message}${f.fix ? ` (fix: ${f.fix})` : ""}`,
      ruleId: `html-lint:${f.rule}`,
      rule: f.rule,
    }));
}
