/**
 * Facts from real syntax trees (the editor's Lezer grammars) for the Datalog
 * rule layer: calls, definitions, imports, HTML elements and attributes, CSS
 * declarations. JS/TS, HTML (with inline <script>), CSS and Python; other
 * files have no parser here (null), and regex rules still cover them.
 */

import { javascriptLanguage, jsxLanguage, tsxLanguage, typescriptLanguage } from "@codemirror/lang-javascript";
import { htmlLanguage } from "@codemirror/lang-html";
import { cssLanguage } from "@codemirror/lang-css";
import { pythonLanguage } from "@codemirror/lang-python";

export type AstFacts = {
  calls: Array<[number, string]>;
  defs: Array<[string, string, number]>;
  imports: string[];
  elements: Array<{ id: number; tag: string; line: number; attrs: Record<string, string> }>;
  css: Array<[number, string, string]>;
};

type Lang = typeof javascriptLanguage;
type Tree = ReturnType<Lang["parser"]["parse"]>;
type Node = Tree["topNode"];

function languageFor(path: string): Lang | null {
  const ext = (path.split(".").pop() ?? "").toLowerCase();
  if (["js", "mjs", "cjs"].includes(ext)) return javascriptLanguage;
  if (ext === "jsx") return jsxLanguage;
  if (["ts", "mts", "cts"].includes(ext)) return typescriptLanguage;
  if (ext === "tsx") return tsxLanguage;
  if (["html", "htm"].includes(ext)) return htmlLanguage as unknown as Lang;
  if (ext === "css") return cssLanguage as unknown as Lang;
  if (ext === "py") return pythonLanguage as unknown as Lang;
  return null;
}

export function hasAstFacts(path: string): boolean {
  return languageFor(path) !== null;
}

/** Facts for one file, or null when there is no parser for it. */
export function extractFacts(path: string, text: string): AstFacts | null {
  const lang = languageFor(path);
  if (!lang) return null;
  const starts = [0];
  for (let i = 0; i < text.length; i++) if (text.charCodeAt(i) === 10) starts.push(i + 1);
  const lineAt = (pos: number) => {
    let lo = 0;
    let hi = starts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (starts[mid]! <= pos) lo = mid;
      else hi = mid - 1;
    }
    return lo + 1;
  };
  const facts: AstFacts = { calls: [], defs: [], imports: [], elements: [], css: [] };
  const seenCalls = new Set<string>();
  const src = (n: { from: number; to: number }, base = 0, body = text) => body.slice(n.from - base, n.to - base);
  const addCall = (line: number, callee: string) => {
    const c = callee.replace(/\s+/g, "").slice(0, 120);
    const k = `${line}|${c}`;
    if (c && !seenCalls.has(k)) {
      seenCalls.add(k);
      facts.calls.push([line, c]);
    }
  };

  const walkCode = (tree: Tree, body: string, offset: number) => {
    tree.iterate({
      enter: (ref) => {
        const n = ref.node as Node;
        const at = (pos: number) => lineAt(pos + offset);
        switch (ref.name) {
          case "CallExpression": {
            const callee = n.firstChild;
            if (callee) addCall(at(n.from), body.slice(callee.from, callee.to));
            break;
          }
          case "FunctionDeclaration":
          case "FunctionDefinition": {
            const name = n.getChild("VariableDefinition") ?? n.getChild("VariableName");
            if (name) facts.defs.push(["function", body.slice(name.from, name.to), at(n.from)]);
            break;
          }
          case "ClassDeclaration":
          case "ClassDefinition": {
            const name = n.getChild("VariableDefinition") ?? n.getChild("VariableName");
            if (name) facts.defs.push(["class", body.slice(name.from, name.to), at(n.from)]);
            break;
          }
          case "VariableDeclaration":
            for (const v of n.getChildren("VariableDefinition")) facts.defs.push(["variable", body.slice(v.from, v.to), at(v.from)]);
            break;
          case "ImportDeclaration": {
            const s = n.getChild("String");
            if (s) facts.imports.push(body.slice(s.from + 1, s.to - 1));
            break;
          }
          case "ImportStatement": {
            const m = /^(?:from\s+([\w.]+)|import\s+([\w.]+))/.exec(body.slice(n.from, n.to));
            if (m) facts.imports.push((m[1] ?? m[2])!);
            break;
          }
        }
      },
    });
  };

  if (lang === (htmlLanguage as unknown as Lang)) {
    const tree = lang.parser.parse(text);
    let id = 0;
    tree.iterate({
      enter: (ref) => {
        const n = ref.node as Node;
        if (ref.name === "OpenTag" || ref.name === "SelfClosingTag") {
          const tag = n.getChild("TagName");
          if (!tag) return;
          const attrs: Record<string, string> = {};
          for (const a of n.getChildren("Attribute")) {
            const name = a.getChild("AttributeName");
            const value = a.getChild("AttributeValue") ?? a.getChild("UnquotedAttributeValue");
            if (name) attrs[src(name).toLowerCase()] = value ? src(value).replace(/^["']|["']$/g, "") : "";
          }
          facts.elements.push({ id: ++id, tag: src(tag).toLowerCase(), line: lineAt(n.from), attrs });
        } else if (ref.name === "CallExpression") {
          // Inline <script> parsed as a mounted JS tree (absolute positions).
          const callee = n.firstChild;
          if (callee) addCall(lineAt(n.from), text.slice(callee.from, callee.to));
        } else if (ref.name === "ScriptText") {
          // Inline <script>: parse its code too (lines offset into the page).
          const code = text.slice(n.from, n.to);
          walkCode(javascriptLanguage.parser.parse(code), code, n.from);
        }
      },
    });
    return facts;
  }

  if (lang === (cssLanguage as unknown as Lang)) {
    lang.parser.parse(text).iterate({
      enter: (ref) => {
        if (ref.name !== "Declaration") return;
        const n = ref.node as Node;
        const prop = n.getChild("PropertyName");
        if (!prop) return;
        const value = text.slice(prop.to, n.to).replace(/^\s*:\s*/, "").replace(/;\s*$/, "").trim();
        facts.css.push([lineAt(n.from), src(prop).toLowerCase(), value]);
      },
    });
    return facts;
  }

  walkCode(lang.parser.parse(text), text, 0);
  return facts;
}
