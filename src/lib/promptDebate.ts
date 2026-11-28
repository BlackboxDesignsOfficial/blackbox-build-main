/**
 * Enhance (Coding Agent, embedding model on): before a request goes out, the
 * Grok Build CLI (headless, one turn, no tools) rewrites it with the
 * workspace context, and the embedding model reviews each draft:
 *   drift     does it still mean what was asked (similarity to the original)
 *   dropped   which of the user's sentences it lost
 *   missing   which relevant context it ignores
 * The review goes back for a revision (up to 3 rounds). The first accepted
 * draft is sent, else the best one, else nothing (the original goes as is).
 */

import { modelsAuxHeadless } from "@/lib/api/providers";
import { cosine, embed, embeddingsActive } from "@/lib/embeddings";

export type DebateRound = { similarity: number; dropped: string[]; missing: string[]; accepted: boolean };
export type DebateResult = { improved: string; rounds: DebateRound[] };

type Deps = {
  rewrite?: (prompt: string) => Promise<string>;
  embed?: (texts: string[]) => Promise<ArrayLike<number>[] | null>;
  active?: boolean;
};

const MIN_SIMILARITY = 0.8;
const COVERED = 0.7;
const RELEVANT = 0.55;
const REFLECTED = 0.45;

export function splitSentences(text: string): string[] {
  return text
    .split(/(?<=[.!?])\s+|\n+/)
    .map((s) => s.trim())
    .filter((s) => s.split(/\s+/).length >= 3);
}

/** The model's reply as a bare request (no fences, quotes or "Improved request:" label). */
export function cleanDraft(out: string): string {
  return out
    .trim()
    .replace(/^```[\w-]*\n?|```$/g, "")
    .trim()
    .replace(/^(?:improved|rewritten|revised|enhanced)\s+request\s*:\s*/i, "")
    .replace(/^["“]([\s\S]*)["”]$/, "$1")
    .trim();
}

export function rewritePrompt(original: string, context: string[], previous?: string, review: string[] = []): string {
  const lines = [
    "You are improving a request before it is sent to a coding agent.",
    "Rewrite it so it is specific and complete: name the files, behaviour and acceptance criteria where the context shows them.",
    "Keep every requirement the user stated, and do not add features they did not ask for.",
    "Do not use any tools. Reply with ONLY the rewritten request.",
    "",
    "REQUEST:",
    original,
  ];
  if (context.length) lines.push("", "CONTEXT FROM THE WORKSPACE (use what is relevant):", ...context.map((c) => `- ${c}`));
  if (previous) lines.push("", "YOUR PREVIOUS VERSION:", previous, "", "REVIEW FROM THE EMBEDDING CHECK (fix every point):", ...review.map((r) => `- ${r}`));
  return lines.join("\n");
}

export async function debateRequest(original: string, context: string[], opts: { modelId: string; maxRounds?: number }, deps: Deps = {}): Promise<DebateResult | null> {
  if (!(deps.active ?? embeddingsActive()) || !original.trim()) return null;
  const rewrite = deps.rewrite ?? ((prompt: string) => modelsAuxHeadless({ modelId: opts.modelId, prompt, maxTurns: 1 }));
  const embedFn = deps.embed ?? embed;
  const sentences = splitSentences(original);
  const ctx = context.slice(0, 8);
  const rounds: DebateRound[] = [];
  let best: { draft: string; score: number } | null = null;
  let previous: string | undefined;
  let review: string[] = [];

  for (let round = 0; round < (opts.maxRounds ?? 3); round++) {
    let draft: string;
    try {
      draft = cleanDraft(await rewrite(rewritePrompt(original, ctx, previous, review)));
    } catch {
      break;
    }
    if (!draft) break;
    const drafted = splitSentences(draft);
    const texts = [original, draft, ...sentences, ...drafted, ...ctx];
    const v = await embedFn(texts).catch(() => null);
    if (!v || v.length !== texts.length) break; // no review possible: keep what we have
    const sOff = 2;
    const dOff = sOff + sentences.length;
    const cOff = dOff + drafted.length;
    const similarity = cosine(v[0]!, v[1]!);
    const dropped = sentences.filter((_, i) => {
      let m = cosine(v[sOff + i]!, v[1]!);
      for (let j = 0; j < drafted.length; j++) m = Math.max(m, cosine(v[sOff + i]!, v[dOff + j]!));
      return m < COVERED;
    });
    const missing = ctx.filter((_, i) => cosine(v[cOff + i]!, v[0]!) >= RELEVANT && cosine(v[cOff + i]!, v[1]!) < REFLECTED);
    const accepted = similarity >= MIN_SIMILARITY && !dropped.length && !missing.length;
    rounds.push({ similarity, dropped, missing, accepted });
    const score = similarity - 0.05 * dropped.length - 0.02 * missing.length;
    if (!best || score > best.score) best = { draft, score };
    if (accepted) return { improved: draft, rounds };
    previous = draft;
    review = [
      ...(similarity < MIN_SIMILARITY ? [`It drifted from what was asked (${Math.round(similarity * 100)}% match, needs ${MIN_SIMILARITY * 100}%): stay closer to the original request.`] : []),
      ...dropped.map((s) => `It dropped this part of the request: "${s}"`),
      ...missing.map((m) => `It ignores relevant context: ${m}`),
    ];
  }
  // Never send something further from the request than the user's own words.
  return best && best.score >= MIN_SIMILARITY - 0.15 ? { improved: best.draft, rounds } : null;
}
