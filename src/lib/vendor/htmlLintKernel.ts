/**
 * atom-html5's kernel handle, answered by Blackbox Build: script parsing goes
 * to the app's lexer-aware verifier, project rules come from the shared
 * symbolic memory (filled by setProjectRules), constraints are not offered.
 */

import { checkSyntax as verifySyntax } from "@/lib/neuroVerify";

export type KernelRule = { id: string; content: string; tags: string[]; metadata?: Record<string, unknown> };

let rules: KernelRule[] = [];

/** Enforceable rules learned by the project; the pack's taught copies are skipped (the pack is loaded directly). */
export function setProjectRules(list: KernelRule[]): void {
  rules = list.filter((r) => !(r.metadata && r.metadata.pack === "html5-css3"));
}

export function projectRules(): KernelRule[] {
  return rules;
}

/** <script> blocks, parsed at the right line offsets by the app's verifier. */
export function checkSyntax(source: string, ...rest: string[]): { errors: Array<{ line: number; message: string; source: null }> } {
  const file = rest[1] && /\.(html?|xhtml)$/i.test(rest[1]) ? rest[1] : "page.html";
  const v = verifySyntax(file, source);
  return { errors: v.ok || !v.issue ? [] : [{ line: v.issue.line ?? 1, message: v.issue.message, source: null }] };
}

export function constraints(): null {
  return null;
}

export function noteAbsent(): void {
  /* the app reports nothing per keystroke */
}
