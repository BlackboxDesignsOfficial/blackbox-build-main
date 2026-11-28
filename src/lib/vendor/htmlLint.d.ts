export type LintSeverity = "error" | "warning" | "advice";
export type LintFinding = {
  severity: LintSeverity;
  rule: string;
  line: number;
  message: string;
  found?: string | null;
  fix?: string | null;
  source?: string | null;
};
export type LintReport = {
  file: string | null;
  kind: "html" | "css";
  isDocument: boolean;
  verdict: "pass" | "fail";
  pass: boolean;
  counts: { error: number; warning: number; advice: number };
  findings: LintFinding[];
  elements: number;
  lines: number;
};
export function lint(
  source: string,
  options?: { file?: string | null; constraints?: string; ctx?: { noPack?: boolean }; memoryRules?: boolean },
): LintReport;
export function render(report: LintReport): string;
export const VOID_ELEMENTS: string[];
export const OPTIONAL_END: string[];
