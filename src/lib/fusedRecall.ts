/**
 * Fused recall for the Coding Agent: BM25 + meaning + graph expansion, merged
 * by reciprocal rank. Each signal is its own ranked list:
 *   BM25     the word-matched entries, in the index's order (other projects
 *            and training sets weighted by how much they resemble this one)
 *   meaning  every entry that has a vector for the embedding model, ranked by
 *            similarity in Rust (`neuro_meaning`), with the same weighting
 *   graph    the best hit, then what it links to (shared tags in memory, call edges in code)
 * Without an embedding model it is BM25 + graph; ties keep BM25 order.
 * Memory vectors are cached per model and filled in incrementally, so recall
 * never embeds memory at send time: only the query is embedded.
 */

import { neuroMemoryMeaning, neuroMemoryPrime, neuroMemorySearch, type NeuroMemoryEntry } from "@/lib/api/neuroMemory";
import { fsReadText } from "@/lib/api/neuroFs";
import { cosine, embed, embeddingsActive, rrf, syncEmbedConfigNow } from "@/lib/embeddings";

/** The semantic step never holds a send up: past this it is skipped (the embedding keeps going and is cached). */
const within = <T,>(p: Promise<T>, ms: number): Promise<T | null> => Promise.race([p, new Promise<null>((r) => setTimeout(() => r(null), ms))]);

export type RecallEntry = { id: string; type: string; content: string; tags: string[]; project?: string | null };

type Deps = {
  /** Word-matched memory, best first. */
  search?: (query: string, project: string) => Promise<RecallEntry[]>;
  /** Memory ranked by meaning, best first ([] without an embedding model). */
  meaning?: (query: string, project: string) => Promise<RecallEntry[]>;
  /** Code fusion embeds snippets with the embedding model. */
  embed?: (texts: string[]) => Promise<ArrayLike<number>[] | null>;
  /** Keep only entries stored under this memory key (a regular chat recalls its own chats only). */
  only?: string;
};

const toRecall = (e: NeuroMemoryEntry): RecallEntry => ({ id: e.id, type: e.type, content: e.content, tags: e.tags ?? [], project: e.project ?? null });

/** `wide`: a scoped recall looks further down the ranking, since it keeps one folder's entries only. */
const defaultSearch = async (query: string, project: string, wide = false): Promise<RecallEntry[]> =>
  (await neuroMemorySearch({ query, project, limit: wide ? 200 : 40, minMatched: 1, markUsed: false })).map((h) => toRecall(h.entry));

const defaultMeaning = async (query: string, project: string, wide = false): Promise<RecallEntry[]> =>
  embeddingsActive() ? (await neuroMemoryMeaning({ query, project, limit: wide ? 120 : 24 })).hits.map((h) => toRecall(h.entry)) : [];

function semanticOrder(ids: string[], vecs: ArrayLike<number>[] | null): string[] {
  if (!vecs || vecs.length !== ids.length + 1 || !vecs[0]!.length) return [];
  return ids
    .map((id, i) => ({ id, s: cosine(vecs[0]!, vecs[i + 1]!) }))
    .sort((a, b) => b.s - a.s)
    .map((x) => x.id);
}

/** Merge the ranked lists; ties keep the BM25 order. */
function fuse<T>(items: T[], id: (t: T) => string, lists: string[][]): T[] {
  const score = rrf(lists.filter((l) => l.length));
  const base = new Map(items.map((t, i) => [id(t), i]));
  return [...items].sort((a, b) => (score.get(id(b)) ?? 0) - (score.get(id(a)) ?? 0) || base.get(id(a))! - base.get(id(b))!);
}

/** Memory recall: BM25, meaning over all of memory, and the best hit's tag neighbours. */
export async function fusedRecall(query: string, project: string, limit = 8, deps: Deps = {}): Promise<RecallEntry[]> {
  const wide = deps.only != null;
  const [lexical, semantic] = await Promise.all([
    deps.search ? deps.search(query, project) : defaultSearch(query, project, wide),
    within((deps.meaning ? deps.meaning(query, project) : defaultMeaning(query, project, wide)).catch(() => [] as RecallEntry[]), 6000).then((r) => r ?? []),
  ]);
  const keep = (e: RecallEntry) => deps.only == null || e.project === deps.only;
  const words = lexical.filter(keep);
  const meant = semantic.filter(keep);
  const pool = [...words];
  const have = new Set(pool.map((e) => e.id));
  for (const e of meant) {
    if (have.has(e.id)) continue;
    have.add(e.id);
    pool.push(e);
  }
  if (!pool.length) return [];
  const seed = pool[0]!;
  const graph = [seed.id, ...pool.slice(1).filter((e) => e.tags.some((t) => seed.tags.includes(t))).map((e) => e.id)];
  return fuse(pool, (e) => e.id, [words.map((e) => e.id), meant.map((e) => e.id), graph]).slice(0, limit);
}

/**
 * Fill in memory vectors for the embedding model in the background (the
 * Coding Agent opened, a model switched on, a training set taught). Only
 * entries without a vector for this model are embedded. Resolves to how many
 * entries are still waiting.
 */
export async function primeMemoryEmbeddings(project: string | null = null): Promise<number> {
  if (!embeddingsActive()) return 0;
  // The Rust side reads the setting from its mirror: make sure it is current first.
  await syncEmbedConfigNow().catch(() => undefined);
  const s = await neuroMemoryPrime(project).catch(() => null);
  return s ? Math.max(0, s.total - s.embedded) : 0;
}

export type CodeHit = { path: string; name: string; kind: string; start: number; end: number };

/** Code recall: the index's candidates, re-ranked with embeddings of their source and the best hit's call links. */
export async function fuseCodeHits(
  task: string,
  hits: CodeHit[],
  edges: Array<{ callerName: string; callee: string }>,
  limit = 10,
  deps: Deps & { read?: (path: string) => Promise<string | null> } = {},
): Promise<CodeHit[]> {
  if (hits.length <= 1) return hits.slice(0, limit);
  const id = (h: CodeHit) => `${h.path}#${h.start}`;
  const bm25 = hits.map(id);
  const best = hits[0]!.name;
  const linked = new Set(edges.flatMap((e) => (e.callee === best ? [e.callerName] : e.callerName === best ? [e.callee] : [])));
  const graph = [id(hits[0]!), ...hits.slice(1).filter((h) => linked.has(h.name)).map(id)];
  const read = deps.read ?? (async (p: string) => ((await fsReadText(p).catch(() => null)) as { text?: string } | null)?.text ?? null);
  const files = new Map<string, string[]>();
  for (const h of hits) if (!files.has(h.path)) files.set(h.path, ((await read(h.path)) ?? "").split("\n"));
  const snippets = hits.map((h) => `${h.kind} ${h.name}\n${(files.get(h.path) ?? []).slice(Math.max(0, h.start - 1), Math.min(h.end, h.start + 40)).join("\n")}`);
  const sem = semanticOrder(bm25, await within((deps.embed ?? embed)([task, ...snippets]).catch(() => null), 2000));
  return fuse(hits, id, [bm25, sem, graph]).slice(0, limit);
}
