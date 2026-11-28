/**
 * Budgeted context for a turn, from the atom-mcp retrieval pipeline.
 *
 * A whole file is the expensive read. This sends the skeleton (every symbol's
 * signature) plus the symbol bodies the task actually matches, and it refuses
 * a range whose text this session already delivered. Line numbers are 1-based.
 *
 * Token estimate matches atom-mcp: code is about 3.5 characters per token.
 */

import { hybridScores } from "@/lib/neuroBm25";

export const CONTEXT_PACK_MARK = "=== CONTEXT PACK (budgeted";
export const DEFAULT_PACK_BUDGET = 12000;
/** A file this small is cheaper to send once than to make the agent read it. */
export const WHOLE_FILE_TOKENS = 500;
/** A single symbol body above this stays a line range, not an inline paste. */
export const BODY_TOKEN_CAP = 900;
const SKELETON_TOKEN_CAP = 1200;
const MAX_OVERSIZE_NOTES = 8;

export function estimateTokens(text: string): number {
  if (!text) return 0;
  return Math.ceil(text.length / 3.5);
}

export type PackFile = {
  path: string;
  name: string;
  text: string;
  truncated?: boolean;
};

type SymbolSpan = {
  name: string;
  kind: string;
  row: number;
  endRow: number;
  indent: number;
  signature: string;
};

type Chunk = {
  path: string;
  name: string;
  kind: string;
  start: number;
  end: number;
  body: string;
  wholeFile: boolean;
  score: number;
};

type Pattern = { kind: string; re: RegExp };

const JS_PATTERNS: Pattern[] = [
  { kind: "class", re: /^\s*(?:export\s+(?:default\s+)?)?class\s+([A-Za-z0-9_$]+)/ },
  { kind: "function", re: /^\s*(?:export\s+(?:default\s+)?)?(?:async\s+)?function\s*\*?\s*([A-Za-z0-9_$]+)/ },
  { kind: "function", re: /^\s*(?:export\s+)?(?:const|let|var)\s+([A-Za-z0-9_$]+)\s*=\s*(?:async\s*)?(?:function\b|\([^)]*\)\s*=>|[A-Za-z0-9_$]+\s*=>)/ },
  { kind: "function", re: /^\s*([A-Za-z0-9_$]+(?:\.[A-Za-z0-9_$]+)+)\s*=\s*(?:async\s+)?function\b/ },
  { kind: "method", re: /^\s*(?:"|')?([A-Za-z0-9_$]+)(?:"|')?\s*:\s*(?:async\s+)?function\b/ },
  { kind: "method", re: /^\s*(?:"|')?([A-Za-z0-9_$]+)(?:"|')?\s*:\s*(?:async\s*)?\([^)]*\)\s*=>/ },
  { kind: "method", re: /^\s{2,}(?:static\s+)?(?:async\s+)?(?:get\s+|set\s+)?([A-Za-z0-9_$]+)\s*\([^)]*\)\s*\{/ },
  { kind: "interface", re: /^\s*(?:export\s+)?(?:interface|type|enum)\s+([A-Za-z0-9_$]+)/ },
];

const PY_PATTERNS: Pattern[] = [
  { kind: "class", re: /^\s*class\s+([A-Za-z0-9_]+)/ },
  { kind: "function", re: /^\s*(?:async\s+)?def\s+([A-Za-z0-9_]+)/ },
];

const RUST_PATTERNS: Pattern[] = [
  { kind: "class", re: /^\s*(?:pub(?:\([^)]*\))?\s+)?(?:struct|enum|trait|impl|mod)\s+([A-Za-z0-9_]+)/ },
  { kind: "function", re: /^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z0-9_]+)/ },
];

const GO_PATTERNS: Pattern[] = [
  { kind: "function", re: /^\s*func\s+(?:\([^)]*\)\s*)?([A-Za-z0-9_]+)/ },
  { kind: "class", re: /^\s*type\s+([A-Za-z0-9_]+)\s+(?:struct|interface)/ },
];

const MD_PATTERNS: Pattern[] = [{ kind: "heading", re: /^(#{1,6}\s+\S.*)$/ }];

const GENERIC_PATTERNS: Pattern[] = [
  { kind: "class", re: /^\s*(?:export\s+)?(?:public\s+|private\s+|abstract\s+|final\s+)*(?:class|struct|interface|trait|enum|module|namespace)\s+([A-Za-z0-9_$]+)/ },
  { kind: "function", re: /^\s*(?:export\s+)?(?:async\s+)?(?:function|fn|func|def|sub|proc)\s*\*?\s*([A-Za-z0-9_$]+)/ },
  { kind: "function", re: /^\s*(?:const|let|var)\s+([A-Za-z0-9_$]+)\s*=\s*(?:async\s*)?(?:function\b|\([^)]*\)\s*=>)/ },
];

function patternsFor(path: string): Pattern[] {
  const ext = path.split(/[/\\]/).pop()?.split(".").pop()?.toLowerCase() ?? "";
  if (["js", "jsx", "mjs", "cjs", "ts", "tsx"].includes(ext)) return JS_PATTERNS;
  if (ext === "py") return PY_PATTERNS;
  if (ext === "rs") return RUST_PATTERNS;
  if (ext === "go") return GO_PATTERNS;
  if (ext === "md") return MD_PATTERNS;
  return GENERIC_PATTERNS;
}

function collapse(line: string, max = 110): string {
  const text = line.replace(/\s+/g, " ").trim();
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

function outlineFile(path: string, text: string): SymbolSpan[] {
  const lines = text.split("\n");
  const found: SymbolSpan[] = [];
  for (let row = 0; row < lines.length; row++) {
    const line = lines[row] ?? "";
    const indent = (line.match(/^[ \t]*/)?.[0] ?? "").replace(/\t/g, "  ").length;
    for (const pattern of patternsFor(path)) {
      const match = pattern.re.exec(line);
      const name = match?.[1]?.trim();
      if (!name) continue;
      found.push({
        name,
        kind: pattern.kind,
        row,
        endRow: row,
        indent,
        signature: collapse(line),
      });
      break;
    }
  }
  for (let i = 0; i < found.length; i++) {
    const symbol = found[i]!;
    let end = lines.length - 1;
    for (let j = i + 1; j < found.length; j++) {
      const next = found[j]!;
      if (next.indent <= symbol.indent) {
        end = next.row - 1;
        break;
      }
    }
    while (end > symbol.row && !(lines[end] ?? "").trim()) end--;
    symbol.endRow = Math.max(symbol.row, end);
  }
  return found;
}

function hasChild(symbols: SymbolSpan[], symbol: SymbolSpan): boolean {
  return symbols.some(
    (other) =>
      other !== symbol &&
      other.row > symbol.row &&
      other.row <= symbol.endRow &&
      other.indent > symbol.indent,
  );
}

const CALL_RE = /([A-Za-z_$][\w$]*)\s*\(/g;
const CALL_SKIP = new Set([
  "if", "for", "while", "switch", "catch", "return", "function", "new",
  "await", "typeof", "else", "do", "try", "throw", "case",
]);

function callsIn(lines: string[], start: number, end: number, own: string): string[] {
  const counts = new Map<string, number>();
  for (let row = start; row <= end && row < lines.length; row++) {
    const line = lines[row] ?? "";
    if (/^\s*(\/\/|#|\*)/.test(line)) continue;
    CALL_RE.lastIndex = 0;
    let match: RegExpExecArray | null;
    while ((match = CALL_RE.exec(line))) {
      const name = match[1] ?? "";
      if (name.length < 2 || name === own || CALL_SKIP.has(name)) continue;
      counts.set(name, (counts.get(name) || 0) + 1);
    }
  }
  return [...counts.entries()]
    .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
    .slice(0, 4)
    .map(([name]) => name);
}

function renderSkeleton(file: PackFile, tokenCap: number): string {
  const lines = file.text.split("\n");
  const symbols = outlineFile(file.path, file.text);
  const header = [
    `=== ${file.path} ===`,
    `${lines.length} lines, ${symbols.length} symbols. Whole file ≈${estimateTokens(file.text)} tokens.`,
    file.truncated ? "Read was capped at 2 MiB before packing." : "",
  ]
    .filter(Boolean)
    .join("\n");
  const rows: string[] = [];
  let used = estimateTokens(header);
  for (const symbol of symbols) {
    const calls = callsIn(lines, symbol.row + 1, symbol.endRow, symbol.name);
    const fact = [
      `${symbol.endRow - symbol.row + 1} lines`,
      calls.length ? `calls ${calls.join(", ")}` : "",
    ]
      .filter(Boolean)
      .join(" · ");
    const row = `  ${String(symbol.row + 1).padStart(5)}-${String(symbol.endRow + 1).padEnd(5)} ${symbol.kind}  ${symbol.signature}${fact ? `\n         ${fact}` : ""}`;
    const cost = estimateTokens(row);
    if (used + cost > tokenCap) {
      rows.push("  … further symbols omitted for the skeleton budget");
      break;
    }
    used += cost;
    rows.push(row);
  }
  if (!symbols.length) {
    rows.push("  (no symbol outline — fetch a line range rather than the whole file)");
  }
  return `${header}\n${rows.join("\n")}`;
}

function numberLines(body: string, startRow: number): string {
  return body
    .split("\n")
    .map((line, i) => `${String(startRow + i + 1).padStart(5)}|${line}`)
    .join("\n");
}

function hashText(text: string): string {
  let hash = 2166136261;
  for (let i = 0; i < text.length; i++) {
    hash ^= text.charCodeAt(i);
    hash = Math.imul(hash, 16777619);
  }
  return (hash >>> 0).toString(16);
}

type RangeRecord = { path: string; start: number; end: number; hash: string };

/**
 * What this session has already put in the conversation.
 * Same span and same hash: still sitting above, do not send it again.
 * Same span and a new hash: the file changed, send the new text.
 */
export class DeliveryLedger {
  private ranges: RangeRecord[] = [];

  status(path: string, start: number, end: number, text: string): "fresh" | "held" | "changed" {
    const hash = hashText(text);
    const found = this.ranges.find(
      (entry) => entry.path === path && entry.start === start && entry.end === end,
    );
    if (!found) return "fresh";
    return found.hash === hash ? "held" : "changed";
  }

  record(path: string, start: number, end: number, text: string): void {
    const hash = hashText(text);
    const found = this.ranges.find(
      (entry) => entry.path === path && entry.start === start && entry.end === end,
    );
    if (found) {
      found.hash = hash;
      return;
    }
    this.ranges.push({ path, start, end, hash });
    if (this.ranges.length > 400) this.ranges.splice(0, this.ranges.length - 400);
  }

  get size(): number {
    return this.ranges.length;
  }
}

const ledgers = new Map<string, DeliveryLedger>();

export function ledgerFor(sessionId: string): DeliveryLedger {
  const key = sessionId.trim() || "__draft__";
  let ledger = ledgers.get(key);
  if (!ledger) {
    ledger = new DeliveryLedger();
    ledgers.set(key, ledger);
  }
  return ledger;
}

/** A draft's first turn is packed before the session id exists. Keep that record. */
export function claimDraftLedger(sessionId: string): void {
  const id = sessionId.trim();
  if (!id || id === "__draft__" || ledgers.has(id)) return;
  const draft = ledgers.get("__draft__");
  if (!draft) return;
  ledgers.set(id, draft);
  ledgers.delete("__draft__");
}

export function resetContextPackLedgers(): void {
  ledgers.clear();
}

/**
 * Drop sole-line `@path` refs for files whose bytes are in the pack.
 * A CLI that expands `@path` would otherwise paste the whole file beside it.
 * Directories, media, and unread paths stay as `@path`.
 */
export function stripPackedAttachmentRefs(agentText: string, paths: readonly string[]): string {
  if (!paths.length) return agentText;
  const packed = new Set(paths);
  const kept = agentText.split("\n").filter((line) => {
    const trimmed = line.trim();
    if (!trimmed.startsWith("@")) return true;
    return !packed.has(trimmed.slice(1).trim());
  });
  while (kept.length && kept[kept.length - 1]!.trim() === "") kept.pop();
  return kept.join("\n");
}

function chunksFor(file: PackFile, task: string): Chunk[] {
  const lines = file.text.split("\n");
  const wholeTokens = estimateTokens(file.text);
  if (wholeTokens <= WHOLE_FILE_TOKENS) {
    return [
      {
        path: file.path,
        name: file.name,
        kind: "file",
        start: 0,
        end: Math.max(0, lines.length - 1),
        body: file.text,
        wholeFile: true,
        score: 0,
      },
    ];
  }
  const symbols = outlineFile(file.path, file.text);
  const bodies = symbols.filter((symbol) => !hasChild(symbols, symbol));
  const docs = bodies.map((symbol) => ({
    name: symbol.name,
    path: file.path,
    body: lines.slice(symbol.row, symbol.endRow + 1).join("\n"),
  }));
  const scores = hybridScores(task, docs);
  return bodies.map((symbol, i) => ({
    path: file.path,
    name: symbol.name,
    kind: symbol.kind,
    start: symbol.row,
    end: symbol.endRow,
    body: lines.slice(symbol.row, symbol.endRow + 1).join("\n"),
    wholeFile: false,
    score: scores[i] ?? 0,
  }));
}

/**
 * Assemble one pack. Records what it actually inlines so the next turn of
 * `ledger` can skip it. Returns null when there is nothing to add.
 */
export function renderContextPack(input: {
  task: string;
  files: readonly PackFile[];
  ledger: DeliveryLedger;
  budget?: number;
  /**
   * Edit-resend drops the previous turn, so the model no longer has the pack.
   * Send it again. A normal follow-up leaves this false and skips held ranges.
   */
  force?: boolean;
}): string | null {
  const files = input.files.filter((file) => file.text.length > 0);
  if (!files.length) return null;
  const budget = input.budget ?? DEFAULT_PACK_BUDGET;
  const task = input.task.trim();

  const sections: string[] = [
    `${CONTEXT_PACK_MARK} — do not read these files whole) ===`,
    "The paths above are for edits. Their contents are packed here.",
    "Do not read_file a packed path from the start of the file.",
    "A missing body names its line range: fetch only that range.",
    "A line that says already-sent is unchanged earlier in this conversation.",
  ];
  let used = estimateTokens(sections.join("\n"));

  for (const file of files) {
    const whole = estimateTokens(file.text) <= WHOLE_FILE_TOKENS;
    if (whole) continue;
    const cap = Math.min(SKELETON_TOKEN_CAP, Math.max(200, Math.floor(budget * 0.35)));
    const skeleton = renderSkeleton(file, cap);
    const state = input.force ? "fresh" : input.ledger.status(file.path, -1, -1, skeleton);
    if (state === "held") {
      const note = `${file.path} — structure already sent, unchanged.`;
      const cost = estimateTokens(note);
      if (used + cost <= budget) {
        used += cost;
        sections.push(note);
      }
      continue;
    }
    const cost = estimateTokens(skeleton);
    if (used + cost > budget) continue;
    used += cost;
    sections.push(skeleton);
    input.ledger.record(file.path, -1, -1, skeleton);
  }

  const chunks = files.flatMap((file) => chunksFor(file, task));
  // A matched symbol outranks a small whole file. An unmatched large symbol
  // stays out: the skeleton already names it.
  const pool = chunks.filter((chunk) => chunk.wholeFile || chunk.score > 0);
  pool.sort((a, b) => b.score - a.score || a.path.localeCompare(b.path));

  let included = 0;
  let skippedBudget = 0;
  let alreadySent = 0;
  let oversized = 0;
  const bodies: string[] = [];
  const oversizeNotes: string[] = [];

  for (const chunk of pool) {
    const state = input.force
      ? "fresh"
      : input.ledger.status(chunk.path, chunk.start, chunk.end, chunk.body);
    const label = `${chunk.path}:${chunk.start + 1}-${chunk.end + 1} ${chunk.kind} ${chunk.name}`;
    if (state === "held") {
      alreadySent++;
      const note = `--- ${label} — already sent, unchanged. Scroll up. Do not re-fetch.`;
      const cost = estimateTokens(note);
      if (used + cost <= budget) {
        used += cost;
        bodies.push(note);
      }
      continue;
    }
    const tokens = estimateTokens(chunk.body);
    if (!chunk.wholeFile && tokens > BODY_TOKEN_CAP) {
      oversized++;
      if (oversizeNotes.length < MAX_OVERSIZE_NOTES) {
        oversizeNotes.push(
          `--- ${label} — body is ≈${tokens} tokens, not inlined. Fetch only ${chunk.start + 1}-${chunk.end + 1} if you need it.`,
        );
      }
      continue;
    }
    const block = `--- ${label}\n${numberLines(chunk.body, chunk.start)}`;
    const cost = estimateTokens(block);
    if (used + cost > budget) {
      skippedBudget++;
      continue;
    }
    used += cost;
    bodies.push(block);
    included++;
    input.ledger.record(chunk.path, chunk.start, chunk.end, chunk.body);
  }

  if (bodies.length) {
    sections.push("=== RELEVANT CODE (ranked symbols, not the whole file) ===");
    sections.push(bodies.join("\n\n"));
  }
  if (oversizeNotes.length) sections.push(oversizeNotes.join("\n"));

  const notes = [
    "=== NOTES ===",
    `Approx ${used} tokens of a ${budget} budget. ${included} chunk(s) included` +
      (skippedBudget ? `, ${skippedBudget} left out for budget` : "") +
      (alreadySent ? `, ${alreadySent} omitted because already sent` : "") +
      (oversized ? `, ${oversized} symbol body left as a line range` : "") +
      ".",
  ];
  sections.push(notes.join("\n"));
  return sections.join("\n\n");
}


/** One outlined symbol, 1-based lines, for the propose/critique micro agents. */
export type OutlineSymbol = { name: string; kind: string; start: number; end: number; leaf: boolean };

export function outlineSymbols(path: string, text: string): OutlineSymbol[] {
  const symbols = outlineFile(path, text);
  return symbols.map((symbol) => ({
    name: symbol.name,
    kind: symbol.kind,
    start: symbol.row + 1,
    end: symbol.endRow + 1,
    leaf: !hasChild(symbols, symbol),
  }));
}
