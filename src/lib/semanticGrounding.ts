/**
 * The semantic stage of the Coding Agent's pipeline. The request, and each of
 * its parts, is embedded by the embedding model (Settings → Account → Coding
 * Embed) and grounded in the workspace's code: the Rust side
 * (`neuro_intel::ground`) compares it with every symbol's cached vector and
 * keeps the symbols that stand out above chance. The logic planner receives
 * them as facts (`clause/2`, `grounds/6`), so a request worded differently
 * from the code still reaches the functions that do what it asks, and a part
 * that nothing stands out for is reported as likely new code.
 *
 * Without an embedding model the stage is off; when the model's server does
 * not answer it is unavailable. Either way the plan says so, the planner
 * matches by words alone, and the chat says it once per session.
 */

import { invoke, isTauri } from "@/lib/api/host";
import { wsGround, type WsGrounded } from "@/lib/api/neuroWorkspace";
import { embeddingsActive, getEmbedConfig, noteEmbedReady, syncEmbedConfigNow } from "@/lib/embeddings";

/** `loading`: the model did not answer in time (first use, or loading into memory); the next request uses what it finished. */
export type SemanticState = "on" | "off" | "unavailable" | "loading";
export type SemanticStatus = { state: SemanticState; detail: string; at: number };
/** Clause 0 is the whole request; 1… are its parts. */
export type Clause = { id: number; text: string; grounded: WsGrounded[] };
export type Grounding = { clauses: Clause[]; embedded: number; total: number; model: string };

/**
 * How long a send waits for the stage. The model is loaded before the send is
 * packed (`ensureEmbedModel`) and background fills pause meanwhile, so this only
 * covers a batch already in flight; past it the embedding keeps going and is
 * cached for the next request.
 */
export const GROUND_TIMEOUT_MS = 8000;
const MAX_PARTS = 5;
const PART_MAX_CHARS = 300;
const OFF_DETAIL = "no embedding model is set up in Settings → Account → Embed model";

let status: SemanticStatus = { state: "off", detail: "", at: 0 };

function note(state: SemanticState, detail: string): SemanticStatus {
  status = { state, detail, at: Date.now() };
  return status;
}

/** The stage's state after the last request. */
export function semanticStatus(): SemanticStatus {
  return status;
}

const words = (s: string) => s.split(/\s+/).filter(Boolean).length;

/**
 * The request's separate requirements: lines, list items, sentences, and
 * clauses joined by "then", "also" or ", and". Fragments under three words are
 * dropped; a request that is one requirement has no parts.
 */
export function splitRequirements(task: string, max = MAX_PARTS): string[] {
  const out: string[] = [];
  const seen = new Set<string>();
  const pieces = task
    .replace(/\r/g, "")
    .replace(/```[\s\S]*?```/g, "\n")
    .split(/\n+|(?<=[.!?])\s+|;\s*|,?\s+(?:and then|then|also|plus)\s+|,\s+and\s+/i);
  for (const raw of pieces) {
    const part = (raw ?? "")
      .replace(/^\s*(?:[-*•]|\d+[.)])\s+/, "")
      .trim()
      .replace(/^(?:and then|then|also|and|plus)\s+/i, "")
      .replace(/[.!?;,:]+$/, "")
      .slice(0, PART_MAX_CHARS);
    const key = part.toLowerCase();
    if (words(part) < 3 || seen.has(key)) continue;
    seen.add(key);
    out.push(part);
    if (out.length >= max) break;
  }
  return out.length > 1 ? out : [];
}

const TIMEOUT = Symbol("timeout");

function within<T>(p: Promise<T>, ms: number): Promise<T | typeof TIMEOUT> {
  return Promise.race([p, new Promise<typeof TIMEOUT>((r) => setTimeout(() => r(TIMEOUT), ms))]);
}

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e)).replace(/\s+/g, " ").slice(0, 160);

/** Ground the request and its parts in the workspace's code by meaning; null when the stage cannot run. */
export async function groundRequest(root: string, task: string, timeoutMs = GROUND_TIMEOUT_MS): Promise<Grounding | null> {
  if (!isTauri()) return null;
  if (!embeddingsActive()) {
    note("off", OFF_DETAIL);
    return null;
  }
  const texts = [task.trim().slice(0, 2000), ...splitRequirements(task)];
  const model = getEmbedConfig().model;
  try {
    const g = await within(wsGround(root, texts, 6), timeoutMs);
    if (g === TIMEOUT) {
      note("loading", `the embedding model did not answer within ${Math.round(timeoutMs / 1000)} s (it may still be loading); what it finishes is used next time`);
      return null;
    }
    if (!g?.on) {
      // The setting has not reached the app's tools yet.
      void syncEmbedConfigNow().catch(() => undefined);
      note("unavailable", "the embedding setting is still being applied");
      return null;
    }
    noteEmbedReady();
    note("on", `${model}, ${g.embedded} of ${g.total} symbols embedded`);
    return {
      clauses: texts.map((text, id) => ({ id, text, grounded: (g.parts[id] ?? []).filter((h) => !!h.name) })),
      embedded: g.embedded,
      total: g.total,
      model,
    };
  } catch (e) {
    note("unavailable", errText(e));
    return null;
  }
}

/** The stage's state now: the last request's, or a quick check of the embedding server. */
export async function checkSemantic(): Promise<SemanticStatus> {
  if (!embeddingsActive()) return note("off", OFF_DETAIL);
  if (status.state !== "off" && Date.now() - status.at < 60_000) return status;
  const up = isTauri() ? await invoke<boolean>("coding_embed_reachable").catch(() => true) : true;
  return up ? note("on", getEmbedConfig().model) : note("unavailable", `the embedding server at ${getEmbedConfig().baseUrl} does not answer`);
}

/** The plan's `Meaning:` line: what the stage did for this request. */
export function meaningLine(g: Grounding | null, s: SemanticStatus = status): string {
  if (g) {
    const parts = g.clauses.length - 1;
    const rest = g.embedded < g.total ? "; the rest fill in the background" : "";
    return `Meaning: ${g.model} grounded the request${parts ? ` and its ${parts} parts` : ""} in the code (${g.embedded} of ${g.total} symbols embedded${rest}).`;
  }
  if (s.state === "off") return "Meaning: off (no embedding model); matched by words only.";
  if (s.state === "loading") return "Meaning: the embedding model is still loading; matched by words only this time.";
  return `Meaning: unavailable (${s.detail || "the embedding model did not answer"}); matched by words only.`;
}

/** The chat's once-per-session notice when the stage is not working, or null when it is (or is only loading). */
export function semanticNotice(s: SemanticStatus): string | null {
  if (s.state === "off") {
    return "Meaning is off: requests reach the code by words only. Set up an embedding model in Settings → Account → Embed model to ground them by meaning.";
  }
  if (s.state === "unavailable") return `Meaning is unavailable (${s.detail}): this request reached the code by words only.`;
  return null;
}
