/**
 * atom-html5's knowledge loader, answered from the bundled html5-css3 pack:
 * the rules that carry a pattern, scoped the way the package scoped them
 * (an HTML file carries its CSS, so both scopes apply; a .css file gets CSS only).
 */

import pack from "./html5-css3.json";

type PackEntry = { id?: string; type?: string; content: string; metadata?: Record<string, unknown> };

export type EnforceableRule = {
  id: string;
  content: string;
  regex: RegExp;
  polarity: string;
  severity: string;
  appliesTo: string;
  fix: string | null;
  source: string;
};

export function getKnowledge(ctx: { noPack?: boolean } = {}): { enforceable(scope: string | null): EnforceableRule[] } {
  return {
    enforceable(scope) {
      if (ctx.noPack) return [];
      const out: EnforceableRule[] = [];
      for (const e of (pack as unknown as { entries: PackEntry[] }).entries) {
        const m = e.metadata ?? {};
        if (e.type !== "rule" || typeof m.pattern !== "string") continue;
        const s = String(m.scope ?? "html").toLowerCase();
        if (scope === "css" && s !== "css") continue;
        let regex: RegExp;
        try {
          regex = new RegExp(m.pattern, "gi");
        } catch {
          continue;
        }
        out.push({
          id: `html5-css3:${e.id ?? out.length}`,
          content: e.content,
          regex,
          polarity: String(m.polarity ?? "absent").toLowerCase(),
          severity: String(m.severity ?? "warning").toLowerCase(),
          appliesTo: String(m.appliesTo ?? "any"),
          fix: typeof m.fix === "string" ? m.fix : null,
          source: "html5-css3 pack",
        });
      }
      return out;
    },
  };
}
