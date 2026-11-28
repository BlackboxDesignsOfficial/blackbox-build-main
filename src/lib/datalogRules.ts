/**
 * The rule layer: Datalog rules (prolog/rules.pl) over AST facts, evaluated
 * by SWI-Prolog. Findings join turn-end verify for every chat, like the
 * markup lint. Files without a parser, or no SWI-Prolog, give no findings
 * here (regex rules still apply to them).
 */

import { extractFacts, type AstFacts } from "@/lib/astFacts";
import type { markupVerifyIssues } from "@/lib/markupLint";
import { pl, prologAvailable, prologRun } from "@/lib/prologPlanner";
import RULES_PL from "./prolog/rules.pl?raw";

type VerifyIssue = ReturnType<typeof markupVerifyIssues>[number];

/** The facts file, grouped by predicate (SWI expects each predicate's clauses together). */
export function factsToProlog(file: string, f: AstFacts): string {
  const F = pl(file);
  const lines: string[] = [];
  for (const [line, callee] of f.calls) lines.push(`ast_call(${F}, ${line}, ${pl(callee)}).`);
  for (const [kind, name, line] of f.defs) lines.push(`ast_def(${F}, ${pl(kind)}, ${pl(name)}, ${line}).`);
  for (const m of f.imports) lines.push(`ast_import(${F}, ${pl(m)}).`);
  for (const e of f.elements) lines.push(`ast_element(${F}, ${e.id}, ${pl(e.tag)}, ${e.line}).`);
  for (const e of f.elements) for (const [k, v] of Object.entries(e.attrs)) lines.push(`ast_attr(${F}, ${e.id}, ${pl(k)}, ${pl(v)}).`);
  for (const [line, prop, value] of f.css) lines.push(`ast_css(${F}, ${line}, ${pl(prop)}, ${pl(value)}).`);
  return lines.join("\n") + "\n";
}

/** Rule findings for a file (errors), or [] when the rule layer can't run on it. */
export async function datalogVerifyIssues(path: string, text: string): Promise<VerifyIssue[]> {
  const facts = extractFacts(path, text);
  if (!facts || (!facts.calls.length && !facts.elements.length && !facts.css.length)) return [];
  if (!(await prologAvailable())) return [];
  try {
    const out = await prologRun(RULES_PL, factsToProlog(path, facts), 6000);
    const json = JSON.parse(out.trim().split("\n").pop() ?? "{}") as { violations?: Array<{ line: number; rule: string; message: string }> };
    return (json.violations ?? []).map((v) => ({ check: "rule" as const, line: v.line ?? null, message: `rule: ${v.message}`, ruleId: `datalog:${v.rule}` }) as VerifyIssue);
  } catch {
    return [];
  }
}
