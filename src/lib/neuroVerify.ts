/**
 * Symbolic verification: the deterministic half of the neurosymbolic loop.
 * Ported from atom-mcp `lib/agents/symbolic-verify.js` and `lib/index/syntax.js`.
 *
 * Nothing here is probabilistic. JSON either parses or it does not; brackets
 * either balance or they do not; a rule's pattern either matches or it does
 * not. Code that cannot be truly parsed in the webview gets a lexer-aware
 * bracket scan: strings, comments, template literals, regex literals, Rust
 * lifetimes and raw strings, Python triple quotes and Lua long brackets are
 * skipped, because a scanner that cries wolf gets ignored.
 *
 * A failure is only blamed on the turn when one of its edits changed the
 * file's bracket shape (or wrote the file whole). A file that was already
 * broken, edited somewhere harmless, is reported as pre-existing instead.
 */

export type VerifyLanguage =
  | "js"
  | "rust"
  | "python"
  | "c"
  | "css"
  | "scss"
  | "lua"
  | "json"
  | "markup"
  | "prose"
  | "none";

const EXTENSIONS: Record<string, VerifyLanguage> = {
  js: "js",
  jsx: "js",
  mjs: "js",
  cjs: "js",
  ts: "js",
  tsx: "js",
  mts: "js",
  cts: "js",
  rs: "rust",
  py: "python",
  pyw: "python",
  pyi: "python",
  gd: "python",
  c: "c",
  h: "c",
  cc: "c",
  cpp: "c",
  cxx: "c",
  hpp: "c",
  hh: "c",
  hxx: "c",
  cs: "c",
  java: "c",
  kt: "c",
  kts: "c",
  go: "c",
  swift: "c",
  dart: "c",
  scala: "c",
  glsl: "c",
  hlsl: "c",
  css: "css",
  scss: "scss",
  less: "scss",
  lua: "lua",
  luau: "lua",
  json: "json",
  jsonc: "json",
  json5: "json",
  html: "markup",
  htm: "markup",
  xhtml: "markup",
  vue: "markup",
  svelte: "markup",
  md: "prose",
  mdx: "prose",
  txt: "prose",
  rst: "prose",
  adoc: "prose",
  log: "prose",
  csv: "prose",
  tsv: "prose",
};

export function baseName(path: string): string {
  return path.split(/[\\/]/).pop() || path;
}

export function languageFor(path: string): VerifyLanguage {
  const base = baseName(path).toLowerCase();
  const dot = base.lastIndexOf(".");
  if (dot <= 0) return "none";
  return EXTENSIONS[base.slice(dot + 1)] ?? "none";
}

/* ------------------------------------------------------------------ */
/* Lexer-aware bracket scan                                            */
/* ------------------------------------------------------------------ */

type Profile = {
  line: string[];
  block: Array<[string, string]>;
  nestBlock?: boolean;
  /** Quotes that end at the line: unterminated means an apostrophe, not a string. */
  quotes: string;
  /** Quotes that may span lines. */
  multiQuotes?: string;
  triple?: boolean;
  template?: boolean;
  regex?: boolean;
  rust?: boolean;
  luaLong?: boolean;
  /** SCSS / LESS: `//` is a comment only after whitespace, `;`, `{` or `}` (not in `url(http://…)`). */
  lineCommentNeedsGap?: boolean;
};

const PROFILES: Partial<Record<VerifyLanguage, Profile>> = {
  js: { line: ["//"], block: [["/*", "*/"]], quotes: `'"`, template: true, regex: true },
  rust: { line: ["//"], block: [["/*", "*/"]], nestBlock: true, quotes: "", multiQuotes: `"`, rust: true },
  python: { line: ["#"], block: [], quotes: `'"`, triple: true },
  c: { line: ["//"], block: [["/*", "*/"]], quotes: `'"`, multiQuotes: "`", triple: true },
  css: { line: [], block: [["/*", "*/"]], quotes: `'"` },
  scss: { line: ["//"], block: [["/*", "*/"]], quotes: `'"`, lineCommentNeedsGap: true },
  lua: { line: ["--"], block: [], quotes: `'"`, luaLong: true },
};

export type SyntaxIssue = { line: number | null; column: number | null; message: string };

type Bracket = "(" | "[" | "{";
type ScanResult = {
  issue: SyntaxIssue | null;
  delta: Record<Bracket, number>;
  /** Construct left open at end of text: "", "template", "string", "comment". */
  openAtEnd: string;
};

const OPEN: Record<string, string> = { "(": ")", "[": "]", "{": "}" };
const CLOSE: Record<string, Bracket> = { ")": "(", "]": "[", "}": "{" };
/** After one of these a `/` starts a regex literal. `<` and `>` are left out for JSX closing tags. */
const REGEX_PREV = new Set("(,=:[!&|?{};+-*%~^".split(""));
const REGEX_WORDS = new Set([
  "return",
  "typeof",
  "case",
  "do",
  "else",
  "in",
  "of",
  "new",
  "delete",
  "void",
  "throw",
  "instanceof",
  "yield",
  "await",
]);
const IDENT = /[A-Za-z0-9_$]/;
const RUST_CHAR = /^'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]{1,6}\}|.)|[^\\'\n])'/u;
const RUST_RAW = /^b?r(#*)"/;
const LUA_LONG = /^\[(=*)\[/;

function scan(text: string, p: Profile, lineOffset = 0, stopAtFirst = true): ScanResult {
  type Open = { ch: string; line: number; col: number; interp?: boolean };
  const stack: Open[] = [];
  const delta: Record<Bracket, number> = { "(": 0, "[": 0, "{": 0 };
  let issue: SyntaxIssue | null = null;
  let openAtEnd = "";
  const n = text.length;
  let i = 0;
  let line = 1;
  let lineStart = 0;
  let prev = "";
  let prevWord = "";

  const col = (at: number) => at - lineStart + 1;
  const jump = (j: number) => {
    const end = Math.min(j, n);
    for (let k = i; k < end; k++) {
      if (text.charCodeAt(k) === 10) {
        line += 1;
        lineStart = k + 1;
      }
    }
    i = end;
  };
  const report = (message: string, atLine: number, atCol: number | null) => {
    if (!issue) issue = { line: atLine + lineOffset, column: atCol, message };
  };

  /** Template body from `i`. Stops after the closing backtick, or after `${` (pushed). */
  const templateBody = (): "closed" | "interp" | "eof" => {
    let j = i;
    while (j < n) {
      const c = text[j];
      if (c === "\\") {
        j += 2;
        continue;
      }
      if (c === "`") {
        jump(j + 1);
        return "closed";
      }
      if (c === "$" && text[j + 1] === "{") {
        jump(j);
        stack.push({ ch: "{", line, col: col(j), interp: true });
        delta["{"] += 1;
        jump(j + 2);
        return "interp";
      }
      j += 1;
    }
    jump(n);
    return "eof";
  };

  while (i < n) {
    if (issue && stopAtFirst) break;
    const ch = text[i]!;

    if (ch === "\n") {
      line += 1;
      lineStart = i + 1;
      i += 1;
      continue;
    }
    if (ch === " " || ch === "\t" || ch === "\r") {
      i += 1;
      continue;
    }

    // Lua: --[[ comment ]] and [[ long string ]] (any number of `=`).
    if (p.luaLong) {
      const isComment = text.startsWith("--[", i);
      const at = isComment ? i + 2 : i;
      const long = text[at] === "[" ? LUA_LONG.exec(text.slice(at, at + 64)) : null;
      if (long) {
        const close = `]${long[1]}]`;
        const end = text.indexOf(close, at + long[0].length);
        if (end === -1) {
          report(isComment ? "Unterminated long comment opened here." : "Unterminated long string opened here.", line, col(i));
          openAtEnd ||= isComment ? "comment" : "string";
          jump(n);
          continue;
        }
        jump(end + close.length);
        if (!isComment) {
          prev = "]";
          prevWord = "";
        }
        continue;
      }
    }

    const lineComment = p.line.find((tok) => text.startsWith(tok, i));
    if (lineComment && (!p.lineCommentNeedsGap || i === 0 || /[\s;{}]/.test(text[i - 1]!))) {
      const end = text.indexOf("\n", i);
      i = end === -1 ? n : end;
      continue;
    }

    const block = p.block.find(([open]) => text.startsWith(open, i));
    if (block) {
      const [open, close] = block;
      let depth = 1;
      let j = i + open.length;
      while (j < n && depth > 0) {
        if (p.nestBlock && text.startsWith(open, j)) {
          depth += 1;
          j += open.length;
          continue;
        }
        if (text.startsWith(close, j)) {
          depth -= 1;
          j += close.length;
          continue;
        }
        j += 1;
      }
      if (depth > 0) {
        report("Unterminated block comment opened here.", line, col(i));
        openAtEnd ||= "comment";
      }
      jump(j);
      continue;
    }

    if (p.rust) {
      if ((ch === "r" || ch === "b") && !IDENT.test(text[i - 1] ?? "")) {
        const raw = RUST_RAW.exec(text.slice(i, i + 80));
        if (raw) {
          const close = `"${raw[1]}`;
          const end = text.indexOf(close, i + raw[0].length);
          if (end === -1) {
            report("Unterminated raw string opened here.", line, col(i));
            openAtEnd ||= "string";
            jump(n);
            continue;
          }
          jump(end + close.length);
          prev = '"';
          prevWord = "";
          continue;
        }
      }
      if (ch === "'") {
        const literal = RUST_CHAR.exec(text.slice(i, i + 16));
        if (literal) {
          jump(i + literal[0].length);
          prev = "'";
          prevWord = "";
          continue;
        }
        i += 1; // a lifetime or a loop label, not a string
        continue;
      }
    }

    if (p.triple && (text.startsWith('"""', i) || text.startsWith("'''", i))) {
      const q = text.slice(i, i + 3);
      let j = i + 3;
      while (j < n) {
        if (text[j] === "\\") {
          j += 2;
          continue;
        }
        if (text.startsWith(q, j)) break;
        j += 1;
      }
      if (j >= n) {
        report("Unterminated triple-quoted string opened here.", line, col(i));
        openAtEnd ||= "string";
        jump(n);
        continue;
      }
      jump(j + 3);
      prev = q[0]!;
      prevWord = "";
      continue;
    }

    if (p.template && ch === "`") {
      const startLine = line;
      const startCol = col(i);
      jump(i + 1);
      if (templateBody() === "eof") {
        report("Unterminated template literal opened here.", startLine, startCol);
        openAtEnd ||= "template";
      }
      prev = "`";
      prevWord = "";
      continue;
    }

    if (p.multiQuotes?.includes(ch)) {
      let j = i + 1;
      while (j < n) {
        if (text[j] === "\\" && ch !== "`") {
          j += 2;
          continue;
        }
        if (text[j] === ch) break;
        j += 1;
      }
      if (j >= n) {
        report("Unterminated string opened here.", line, col(i));
        openAtEnd ||= "string";
        jump(n);
        continue;
      }
      jump(j + 1);
      prev = ch;
      prevWord = "";
      continue;
    }

    if (p.quotes.includes(ch)) {
      let j = i + 1;
      let closed = false;
      while (j < n) {
        const c = text[j];
        if (c === "\\") {
          j += 2;
          continue;
        }
        if (c === "\n") break;
        if (c === ch) {
          closed = true;
          break;
        }
        j += 1;
      }
      if (closed) {
        jump(j + 1);
        prev = ch;
        prevWord = "";
        continue;
      }
      // Unterminated on its own line: an apostrophe in JSX text or a comment-ish
      // string, not a string. Treat the quote as punctuation and keep scanning.
      i += 1;
      continue;
    }

    if (p.regex && ch === "/") {
      const allowed =
        prev === "" ||
        (prevWord === "" && REGEX_PREV.has(prev)) ||
        REGEX_WORDS.has(prevWord);
      if (allowed) {
        let j = i + 1;
        let inClass = false;
        let ok = false;
        while (j < n) {
          const c = text[j];
          if (c === "\n") break;
          if (c === "\\") {
            j += 2;
            continue;
          }
          if (c === "[") inClass = true;
          else if (c === "]") inClass = false;
          else if (c === "/" && !inClass) {
            ok = true;
            break;
          }
          j += 1;
        }
        if (ok) {
          j += 1;
          while (j < n && /[a-z]/i.test(text[j]!)) j += 1;
          jump(j);
          prev = "a"; // a regex is a value: a following `/` divides
          prevWord = "";
          continue;
        }
      }
      prev = "/";
      prevWord = "";
      i += 1;
      continue;
    }

    if (IDENT.test(ch)) {
      let j = i + 1;
      while (j < n && IDENT.test(text[j]!)) j += 1;
      prevWord = text.slice(i, j);
      prev = text[j - 1]!;
      i = j;
      continue;
    }

    if (ch in OPEN) {
      stack.push({ ch, line, col: col(i) });
      delta[ch as Bracket] += 1;
      prev = ch;
      prevWord = "";
      i += 1;
      continue;
    }

    if (ch in CLOSE) {
      delta[CLOSE[ch]!] -= 1;
      const top = stack.pop();
      if (!top) {
        report(`Unmatched closing "${ch}" — there is no opening bracket for it.`, line, col(i));
      } else if (OPEN[top.ch] !== ch) {
        report(
          `Mismatched bracket: "${top.ch}" opened on line ${top.line + lineOffset} is closed by "${ch}".`,
          line,
          col(i),
        );
      } else if (top.interp) {
        i += 1;
        const startLine = line;
        if (templateBody() === "eof") {
          report("Unterminated template literal.", startLine, null);
          openAtEnd ||= "template";
        }
        prev = "`";
        prevWord = "";
        continue;
      }
      prev = ch;
      prevWord = "";
      i += 1;
      continue;
    }

    // `=>` can be followed by a regex literal; a lone `>` (JSX close) cannot.
    prev = ch === ">" && text[i - 1] === "=" ? "=" : ch;
    prevWord = "";
    i += 1;
  }

  if (!issue && stack.length) {
    const top = stack[stack.length - 1]!;
    report(
      top.interp
        ? "Unterminated ${…} in a template literal opened here."
        : `Unclosed "${top.ch}" opened here — ${stack.length} bracket(s) never closed.`,
      top.line,
      top.col,
    );
  }
  return { issue, delta, openAtEnd };
}

/* ------------------------------------------------------------------ */
/* JSON                                                                */
/* ------------------------------------------------------------------ */

/** Drop comments and trailing commas outside strings (tsconfig, VS Code settings). */
export function stripJsonc(text: string): string {
  let out = "";
  let i = 0;
  const n = text.length;
  while (i < n) {
    const ch = text[i]!;
    if (ch === '"') {
      let j = i + 1;
      while (j < n && text[j] !== '"') j += text[j] === "\\" ? 2 : 1;
      out += text.slice(i, j + 1);
      i = j + 1;
      continue;
    }
    if (ch === "/" && text[i + 1] === "/") {
      const end = text.indexOf("\n", i);
      i = end === -1 ? n : end;
      continue;
    }
    if (ch === "/" && text[i + 1] === "*") {
      const end = text.indexOf("*/", i + 2);
      i = end === -1 ? n : end + 2;
      continue;
    }
    out += ch;
    i += 1;
  }
  return out.replace(/,(\s*[}\]])/g, "$1");
}

function checkJson(text: string): SyntaxIssue | null {
  const body = text.replace(/^\uFEFF/, "");
  try {
    JSON.parse(body);
    return null;
  } catch (error) {
    try {
      JSON.parse(stripJsonc(body));
      return null;
    } catch {
      /* report the strict parse error, it carries the position */
    }
    const message = String((error as Error)?.message ?? error).slice(0, 300);
    const lineCol = /line (\d+) column (\d+)/.exec(message);
    if (lineCol) return { line: Number(lineCol[1]), column: Number(lineCol[2]), message };
    const position = /position (\d+)/.exec(message);
    const line = position ? body.slice(0, Number(position[1])).split("\n").length : null;
    return { line, column: null, message };
  }
}

/* ------------------------------------------------------------------ */
/* Markup: only <script> bodies carry code we can check                */
/* ------------------------------------------------------------------ */

const SCRIPT_RE = /<script\b([^>]*)>([\s\S]*?)<\/script\s*>/gi;
const JS_TYPES = /^(?:module|text\/javascript|application\/javascript|text\/babel|text\/jsx|ts|typescript)$/i;

function scriptBlocks(text: string): Array<{ body: string; lineOffset: number }> {
  const out: Array<{ body: string; lineOffset: number }> = [];
  SCRIPT_RE.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = SCRIPT_RE.exec(text)) !== null) {
    const attrs = match[1] ?? "";
    const type = /\btype\s*=\s*["']?([^"'\s>]+)/i.exec(attrs)?.[1];
    if (type && !JS_TYPES.test(type)) continue;
    const body = match[2] ?? "";
    if (!body.trim()) continue;
    const bodyStart = match.index + match[0].indexOf(">") + 1;
    out.push({ body, lineOffset: text.slice(0, bodyStart).split("\n").length - 1 });
  }
  return out;
}

/* ------------------------------------------------------------------ */
/* Public checks                                                       */
/* ------------------------------------------------------------------ */

export type SyntaxVerdict = { ok: boolean; checked: string; issue: SyntaxIssue | null };

export function checkSyntax(path: string, text: string): SyntaxVerdict {
  const lang = languageFor(path);
  if (lang === "json") {
    const issue = checkJson(text);
    return { ok: !issue, checked: "json", issue };
  }
  if (lang === "markup") {
    const blocks = scriptBlocks(text);
    for (const block of blocks) {
      const result = scan(block.body, PROFILES.js!, block.lineOffset);
      if (result.issue) return { ok: false, checked: `script blocks (${blocks.length})`, issue: result.issue };
    }
    return { ok: true, checked: blocks.length ? `script blocks (${blocks.length})` : "nothing parseable", issue: null };
  }
  const profile = PROFILES[lang];
  if (!profile) return { ok: true, checked: lang === "prose" ? "prose (not parsed)" : "not checked", issue: null };
  const result = scan(text, profile);
  return { ok: !result.issue, checked: "bracket balance", issue: result.issue };
}

/**
 * The bracket shape of a fragment: net opens per kind plus any construct
 * left open. Two fragments with the same shape cannot change whether a
 * file balances, so an edit whose old and new text share a shape is not
 * the reason a file broke.
 */
export function bracketShape(fragment: string, path: string): string {
  const lang = languageFor(path);
  const profile = lang === "markup" ? PROFILES.js : PROFILES[lang];
  if (!profile) return "";
  const result = scan(fragment, profile, 0, false);
  return `${result.delta["("]},${result.delta["["]},${result.delta["{"]},${result.openAtEnd}`;
}

/* ------------------------------------------------------------------ */
/* Rules with an enforceable pattern                                   */
/* ------------------------------------------------------------------ */

export type EnforceableRule = {
  id: string;
  content: string;
  pattern: string;
  /** "absent": the pattern must not appear. "present": it must. */
  polarity: "absent" | "present";
  /** Glob the rule is scoped to. Without one it applies where memory recalls it. */
  files: string | null;
};

export function enforceableRule(entry: {
  id: string;
  type: string;
  content: string;
  metadata?: Record<string, unknown> | null;
}): EnforceableRule | null {
  if (entry.type !== "rule") return null;
  const meta = entry.metadata ?? {};
  const pattern = typeof meta.pattern === "string" ? meta.pattern.trim() : "";
  if (!pattern || !toRegExp(pattern)) return null;
  const polarity = String(meta.polarity ?? "absent").toLowerCase();
  const files = typeof meta.files === "string" && meta.files.trim() ? meta.files.trim() : null;
  return {
    id: entry.id,
    content: entry.content,
    pattern,
    polarity: polarity === "present" || polarity === "must" || polarity === "require" ? "present" : "absent",
    files,
  };
}

/** `/body/flags` is used as written; anything else is a case-insensitive regex. */
export function toRegExp(value: string): RegExp | null {
  const explicit = /^\/(.*)\/([gimsuy]*)$/s.exec(value.trim());
  try {
    if (explicit) return new RegExp(explicit[1]!, explicit[2]!.replace(/g/g, ""));
    return new RegExp(value, "i");
  } catch {
    return null;
  }
}

export function globToRegExp(glob: string): RegExp {
  let body = "";
  let i = 0;
  const g = glob.trim().replace(/\\/g, "/");
  while (i < g.length) {
    const ch = g[i]!;
    if (g.startsWith("**/", i)) {
      body += "(?:.*/)?";
      i += 3;
      continue;
    }
    if (g.startsWith("**", i)) {
      body += ".*";
      i += 2;
      continue;
    }
    if (ch === "*") body += "[^/]*";
    else if (ch === "?") body += "[^/]";
    else if (ch === "{") {
      const end = g.indexOf("}", i);
      if (end > i) {
        const options = g
          .slice(i + 1, end)
          .split(",")
          .map((part) => part.trim().replace(/[.+^$()|[\]\\]/g, "\\$&"));
        body += `(?:${options.join("|")})`;
        i = end + 1;
        continue;
      }
      body += "\\{";
    } else body += ch.replace(/[.+^$()|[\]\\{}]/g, "\\$&");
    i += 1;
  }
  return g.includes("/") ? new RegExp(`(?:^|/)${body}$`, "i") : new RegExp(`^${body}$`, "i");
}

export function ruleAppliesToPath(rule: EnforceableRule, path: string): boolean {
  if (!rule.files) return true;
  const re = globToRegExp(rule.files);
  const normal = path.replace(/\\/g, "/");
  return rule.files.includes("/") ? re.test(normal) : re.test(baseName(normal));
}

/* ------------------------------------------------------------------ */
/* One file, after a turn                                              */
/* ------------------------------------------------------------------ */

export type VerifyEdit = { before?: string | null; after?: string | null };

export type VerifyIssue = {
  check: "parse" | "rule";
  line: number | null;
  message: string;
  ruleId?: string;
  rule?: string;
};

export type FileVerdict = {
  path: string;
  checked: string;
  /** Problems this turn's edits introduced. */
  issues: VerifyIssue[];
  /** Problems the file already had, or that no edit's shape explains. */
  preexisting: VerifyIssue[];
};

export function verifyFileText(input: {
  path: string;
  text: string;
  edits: readonly VerifyEdit[];
  rules?: readonly EnforceableRule[];
}): FileVerdict {
  const { path, text, edits } = input;
  const issues: VerifyIssue[] = [];
  const preexisting: VerifyIssue[] = [];
  const syntax = checkSyntax(path, text);

  if (!syntax.ok && syntax.issue) {
    const lang = languageFor(path);
    const wroteWhole = edits.some((edit) => edit.before == null || edit.after == null);
    const changedShape = edits.some(
      (edit) =>
        edit.before != null &&
        edit.after != null &&
        bracketShape(edit.before, path) !== bracketShape(edit.after, path),
    );
    const issue: VerifyIssue = { check: "parse", line: syntax.issue.line, message: syntax.issue.message };
    if (lang === "json" || wroteWhole || changedShape) issues.push(issue);
    else preexisting.push(issue);
  }

  for (const rule of input.rules ?? []) {
    if (!ruleAppliesToPath(rule, path)) continue;
    const re = toRegExp(rule.pattern);
    if (!re) continue;
    const hit = re.exec(text);
    const pass = rule.polarity === "present" ? !!hit : !hit;
    if (pass) continue;
    const line = hit ? text.slice(0, hit.index).split("\n").length : null;
    const issue: VerifyIssue = {
      check: "rule",
      line,
      message:
        rule.polarity === "present"
          ? `required pattern ${re} is missing`
          : `forbidden pattern ${re} found`,
      ruleId: rule.id,
      rule: rule.content,
    };
    const introduced =
      rule.polarity === "present" ||
      edits.some((edit) => edit.after == null || toRegExp(rule.pattern)!.test(edit.after));
    if (introduced) issues.push(issue);
    else preexisting.push(issue);
  }

  return { path, checked: syntax.checked, issues, preexisting };
}

/* ------------------------------------------------------------------ */
/* What the model reads next turn                                      */
/* ------------------------------------------------------------------ */

export const VERIFY_HEADER = "=== VERIFY (deterministic checks on files the last turn edited) ===";

function shorten(text: string, max: number): string {
  const flat = text.replace(/\s+/g, " ").trim();
  return flat.length > max ? `${flat.slice(0, max - 1)}…` : flat;
}

export function renderIssue(path: string, issue: VerifyIssue): string {
  const at = issue.line != null ? `:${issue.line}` : "";
  if (issue.check === "rule") {
    return `✗ ${path}${at} — breaks rule "${shorten(issue.rule ?? "", 140)}": ${issue.message}`;
  }
  return `✗ ${path}${at} — ${shorten(issue.message, 200)}`;
}

/** Null when nothing failed. Only problems the edits introduced are listed. */
export function renderVerifyNote(verdicts: readonly FileVerdict[]): string | null {
  const lines: string[] = [];
  for (const verdict of verdicts) {
    for (const issue of verdict.issues) lines.push(renderIssue(verdict.path, issue));
  }
  if (!lines.length) return null;
  return [
    VERIFY_HEADER,
    ...lines.slice(0, 12),
    ...(lines.length > 12 ? [`… +${lines.length - 12} more`] : []),
    "Fix these first (read only the lines around each reported line), then run neuro_verify on these files.",
  ].join("\n");
}

/** A dedupable sentence for memory: no line numbers, so a repeat confirms instead of piling up. */
export function failureSentence(path: string, issue: VerifyIssue): string {
  if (issue.check === "rule") return issue.rule ?? "";
  const m = issue.message;
  let what = "an unparseable state";
  if (languageFor(path) === "json") what = "invalid JSON";
  else if (/^Unclosed "(.)"/.test(m)) what = `an unclosed "${/^Unclosed "(.)"/.exec(m)![1]}"`;
  else if (/^Unmatched closing "(.)"/.test(m)) what = `an extra "${/^Unmatched closing "(.)"/.exec(m)![1]}"`;
  else if (/^Mismatched/.test(m)) what = "a mismatched bracket";
  else if (/^Unterminated/.test(m)) what = "an unterminated string, template or comment";
  return `An agent edit left ${path} with ${what}. Re-check bracket and string balance after editing this file.`;
}
