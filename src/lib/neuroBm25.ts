/**
 * Okapi BM25 and the symbolic fusion from the atom-mcp neurosymbolic ranker.
 *
 *   score = BM25 * (1 + 0.6 * coverage) + exactNamePart * 2.5 + pathHit * 0.4
 *
 * k1 = 1.2, b = 0.75. An identifier contributes its whole form and its
 * camelCase / snake_case parts, so a query `getScreenLineCount` reaches
 * "screen line". CJK ideographs stay single tokens (this app is multilingual).
 * No embeddings.
 */

export const K1 = 1.2;
export const B = 0.75;

/** Atom-mcp's short list. Callers with their own list pass it to `tokenize`. */
export const STOPWORDS = new Set([
  "the",
  "and",
  "for",
  "that",
  "this",
  "with",
  "from",
  "not",
  "are",
  "was",
  "you",
  "your",
  "but",
  "has",
  "have",
  "had",
  "his",
  "her",
  "its",
  "they",
  "them",
  "then",
  "than",
  "were",
]);

const CJK = /[\u3400-\u9fff\uf900-\ufaff]/;

/** Split one identifier into lowercased parts. No whole-form token. */
export function splitIdentifier(raw: string): string[] {
  const parts: string[] = [];
  for (const chunk of raw.split(/[^A-Za-z0-9]+/)) {
    if (!chunk) continue;
    const pieces = chunk.match(/[A-Z]+(?![a-z])|[A-Z]?[a-z0-9]+|[0-9]+/g);
    if (!pieces) continue;
    for (const piece of pieces) parts.push(piece.toLowerCase());
  }
  return parts;
}

function pushToken(out: string[], raw: string, stopwords: Set<string>, leaves: boolean) {
  if (raw.length > 80) return;
  if (CJK.test(raw)) {
    out.push(raw);
    return;
  }
  if (/^\d+$/.test(raw)) {
    if (raw.length >= 2) out.push(raw);
    return;
  }
  const whole = raw.toLowerCase();
  const parts = splitIdentifier(raw);
  if (leaves) {
    if (parts.length > 1) {
      for (const part of parts) {
        if (part.length >= 2 && !stopwords.has(part)) out.push(part);
      }
    } else if (whole.length >= 2 && !stopwords.has(whole)) {
      out.push(whole);
    }
    return;
  }
  if (whole.length >= 2 && !stopwords.has(whole)) out.push(whole);
  if (parts.length > 1) {
    for (const part of parts) {
      if (part.length >= 2 && part !== whole && !stopwords.has(part)) out.push(part);
    }
  }
}

function scan(text: string, stopwords: Set<string>, leaves: boolean): string[] {
  const out: string[] = [];
  if (!text) return out;
  const re = /[A-Za-z_$][A-Za-z0-9_$]*|\d+|[\u3400-\u9fff\uf900-\ufaff]/g;
  let match: RegExpExecArray | null;
  while ((match = re.exec(text)) !== null) {
    pushToken(out, match[0], stopwords, leaves);
  }
  return out;
}

/** Whole form plus parts. */
export function tokenize(text: string, stopwords: Set<string> = STOPWORDS): string[] {
  return scan(text, stopwords, false);
}

/**
 * Parts only. The glued camelCase form is omitted so it does not have to
 * appear verbatim for a cover check.
 */
export function tokenizeLeaves(text: string, stopwords: Set<string> = STOPWORDS): string[] {
  return scan(text, stopwords, true);
}

export function termFrequencies(tokens: readonly string[]): Map<string, number> {
  const tf = new Map<string, number>();
  for (const token of tokens) tf.set(token, (tf.get(token) || 0) + 1);
  return tf;
}

/** Every leaf of `query` occurs in `name` or `path`. */
export function coversIdentifiers(name: string, path: string, query: string, stopwords?: Set<string>): boolean {
  const stops = stopwords ?? STOPWORDS;
  const leaves = tokenizeLeaves(query, stops);
  if (!leaves.length) return false;
  const doc = new Set(tokenize(`${name}\n${path}`, stops));
  return leaves.every((leaf) => doc.has(leaf));
}

type Doc = { id: string; length: number; meta: Record<string, unknown> };

/** Same Okapi index as atom-mcp `Bm25Index`. Incremental, no dependencies. */
export class Bm25Index {
  private docs = new Map<string, Doc>();
  private postings = new Map<string, Map<string, number>>();
  private totalLength = 0;

  get size(): number {
    return this.docs.size;
  }

  add(id: string, frequencies: Map<string, number>, meta?: Record<string, unknown>): void {
    if (this.docs.has(id)) this.remove(id);
    let length = 0;
    for (const [term, count] of frequencies) {
      length += count;
      let posting = this.postings.get(term);
      if (!posting) {
        posting = new Map();
        this.postings.set(term, posting);
      }
      posting.set(id, count);
    }
    this.docs.set(id, { id, length, meta: meta ?? {} });
    this.totalLength += length;
  }

  remove(id: string): boolean {
    const doc = this.docs.get(id);
    if (!doc) return false;
    for (const [term, posting] of this.postings) {
      if (posting.delete(id) && posting.size === 0) this.postings.delete(term);
    }
    this.totalLength -= doc.length;
    this.docs.delete(id);
    return true;
  }

  idf(term: string): number {
    const posting = this.postings.get(term);
    const df = posting ? posting.size : 0;
    const n = this.docs.size;
    return Math.log(1 + (n - df + 0.5) / (df + 0.5));
  }

  search(queryTerms: readonly string[]): Array<{ id: string; score: number }> {
    const scores = new Map<string, number>();
    const avgdl = this.docs.size ? this.totalLength / this.docs.size : 1;
    const counted = new Map<string, number>();
    for (const term of queryTerms) counted.set(term, (counted.get(term) || 0) + 1);

    for (const [term, queryCount] of counted) {
      const posting = this.postings.get(term);
      if (!posting) continue;
      const idf = this.idf(term);
      if (idf <= 0) continue;
      for (const [id, tf] of posting) {
        const doc = this.docs.get(id);
        if (!doc) continue;
        const norm = (tf * (K1 + 1)) / (tf + K1 * (1 - B + (B * doc.length) / (avgdl || 1)));
        scores.set(id, (scores.get(id) || 0) + idf * norm * Math.min(queryCount, 3));
      }
    }

    return [...scores.entries()]
      .map(([id, score]) => ({ id, score }))
      .sort((a, b) => b.score - a.score);
  }

  coverage(id: string, queryTerms: readonly string[]): number {
    const unique = new Set(queryTerms);
    if (!unique.size) return 0;
    let hits = 0;
    for (const term of unique) {
      const posting = this.postings.get(term);
      if (posting?.has(id)) hits += 1;
    }
    return hits / unique.size;
  }
}

export type HybridDoc = { name: string; path: string; body: string };

function nameParts(name: string): Set<string> {
  return new Set(splitIdentifier(name).filter((p) => p.length >= 2 && !STOPWORDS.has(p)));
}

/** Fused score per document, same order as `docs`. */
export function hybridScores(query: string, docs: readonly HybridDoc[], stopwords?: Set<string>): number[] {
  const stops = stopwords ?? STOPWORDS;
  const terms = tokenize(query, stops);
  if (!terms.length || !docs.length) return docs.map(() => 0);
  const index = new Bm25Index();
  const parts = docs.map((doc) => {
    index.add(
      String(index.size),
      termFrequencies(tokenize(`${doc.name}\n${doc.path}\n${doc.body}`, stops)),
    );
    return nameParts(doc.name);
  });
  const raw = new Map(index.search(terms).map((hit) => [hit.id, hit.score]));
  const unique = [...new Set(terms)];
  return docs.map((doc, i) => {
    const id = String(i);
    const bm25 = raw.get(id) ?? 0;
    const coverage = index.coverage(id, terms);
    const symbol = unique.filter((term) => parts[i]!.has(term)).length;
    const pathL = doc.path.toLowerCase();
    const pathHits = unique.filter((term) => pathL.includes(term)).length;
    return bm25 * (1 + 0.6 * coverage) + symbol * 2.5 + pathHits * 0.4;
  });
}

/**
 * Memory-entry weights from atom-mcp. Rules and failures outrank a stray
 * insight because missing one repeats a mistake. Kinds this app does not
 * record stay at 1.
 */
export const MEMORY_TYPE_WEIGHTS: Record<string, number> = {
  rule: 1.35,
  failure: 1.25,
  lesson: 1.15,
  solution: 1.1,
  pattern: 1.05,
  insight: 1,
};

/** BM25 × type weight × coverage, then a small tag boost. */
export function memoryRecallScore(
  bm25: number,
  coverage: number,
  type: string | undefined,
  matchedTags: number,
): number {
  const weight = (type && MEMORY_TYPE_WEIGHTS[type]) || 1;
  let value = bm25 * weight * (0.6 + 0.8 * coverage);
  if (matchedTags > 0) value *= 1 + 0.15 * matchedTags;
  return value;
}
