/**
 * API domain: neurosymbolic memory (Rust `neuro_memory.rs`).
 *
 * Rules, failures, patterns, solutions, lessons and insights this project
 * taught the agent, recalled with atom-mcp's BM25 memory scoring. Outside
 * Tauri (unit tests, `dev:ui`) every call is a quiet no-op.
 */

import { invoke, isTauri } from "./host";

export const NEURO_MEMORY_TYPES = [
  "rule",
  "failure",
  "lesson",
  "solution",
  "pattern",
  "insight",
] as const;

export type NeuroMemoryType = (typeof NEURO_MEMORY_TYPES)[number];

export type NeuroMemoryEntry = {
  id: string;
  type: NeuroMemoryType;
  content: string;
  tags: string[];
  /**
   * A rule with `pattern` is enforceable by verify. `polarity` is
   * "absent" (default, must not match) or "present". `files` is a glob.
   */
  metadata: Record<string, unknown>;
  createdAt: number;
  lastUsedAt?: number | null;
  project?: string | null;
  confirmations: number;
  uses: number;
};

export type NeuroMemoryHit = {
  entry: NeuroMemoryEntry;
  score: number;
  coverage: number;
  /** Distinct query terms the entry contains. */
  matched: string[];
  why: string[];
};

export type NeuroMemoryStats = {
  total: number;
  byType: Record<string, number>;
  file: string;
  projects: string[];
};

export function isNeuroMemoryType(value: string): value is NeuroMemoryType {
  return (NEURO_MEMORY_TYPES as readonly string[]).includes(value);
}

export async function neuroMemoryAdd(input: {
  type: NeuroMemoryType;
  content: string;
  tags?: string[];
  metadata?: Record<string, unknown>;
  /** Workspace path. Only its last component is stored. */
  project?: string | null;
}): Promise<NeuroMemoryEntry | null> {
  if (!isTauri()) return null;
  return invoke<NeuroMemoryEntry>("neuro_memory_add", {
    kind: input.type,
    content: input.content,
    tags: input.tags ?? [],
    metadata: input.metadata ?? null,
    project: input.project ?? null,
  });
}

export async function neuroMemorySearch(input: {
  query: string;
  limit?: number;
  types?: NeuroMemoryType[];
  project?: string | null;
  minScore?: number;
  /** Drop entries sharing fewer distinct query terms (a matched tag still passes). */
  minMatched?: number;
  /** Recall raises standing. Pass false for read-only looks (verify). */
  markUsed?: boolean;
}): Promise<NeuroMemoryHit[]> {
  if (!isTauri() || !input.query.trim()) return [];
  return invoke<NeuroMemoryHit[]>("neuro_memory_search", {
    query: input.query,
    limit: input.limit ?? 8,
    types: input.types ?? null,
    project: input.project ?? null,
    minScore: input.minScore ?? null,
    minMatched: input.minMatched ?? null,
    markUsed: input.markUsed ?? true,
  });
}

export async function neuroMemoryList(input?: {
  types?: NeuroMemoryType[];
  project?: string | null;
}): Promise<NeuroMemoryEntry[]> {
  if (!isTauri()) return [];
  return invoke<NeuroMemoryEntry[]>("neuro_memory_list", {
    types: input?.types ?? null,
    project: input?.project ?? null,
  });
}

/** An entry recalled by meaning, with its similarity to the query and the score after project weighting. */
export type NeuroMeaningHit = { entry: NeuroMemoryEntry; similarity: number; score: number; why: string[] };
export type NeuroMeaningResult = { hits: NeuroMeaningHit[]; embedded: number; total: number; on: boolean };
/** Memory vectors for the current embedding model (filled in the background). */
export type NeuroVectorStatus = { on: boolean; model: string; embedded: number; total: number; running: boolean; lastError: string | null };

/**
 * Memory ranked by meaning (the embedding model in Embed model settings), over every
 * entry that has a vector; this project, similar projects and fitting training
 * sets count more. Off (`on: false`) without an embedding model.
 */
export async function neuroMemoryMeaning(input: {
  query: string;
  project?: string | null;
  limit?: number;
  minSimilarity?: number;
}): Promise<NeuroMeaningResult> {
  if (!isTauri() || !input.query.trim()) return { hits: [], embedded: 0, total: 0, on: false };
  return invoke<NeuroMeaningResult>("neuro_memory_meaning", {
    query: input.query,
    project: input.project ?? null,
    limit: input.limit ?? null,
    minSimilarity: input.minSimilarity ?? null,
  });
}

/** Fill in missing memory vectors in the background (this project's first). */
export async function neuroMemoryPrime(project: string | null = null): Promise<NeuroVectorStatus | null> {
  if (!isTauri()) return null;
  return invoke<NeuroVectorStatus>("neuro_memory_prime", { project });
}

export async function neuroMemoryVectorsStatus(): Promise<NeuroVectorStatus | null> {
  if (!isTauri()) return null;
  return invoke<NeuroVectorStatus>("neuro_memory_vectors_status");
}

export type NeuroSimilarProject = { key: string; similarity: number; trainingSet: boolean };

/** The projects and training sets that most resemble this one (by structure). */
export async function neuroProjectSimilar(project: string): Promise<NeuroSimilarProject[]> {
  if (!isTauri() || !project.trim()) return [];
  return invoke<NeuroSimilarProject[]>("neuro_project_similar", { project });
}

/**
 * Cross-chat memory: keep a regular chat's finished exchange (one insight) in its
 * workspace folder's memory, so the other chats there recall it. Without a
 * project the session's own folder is used (the general workspace for chats
 * without a project). False when nothing was worth keeping.
 */
export async function neuroChatRemember(input: {
  project: string | null;
  prompt: string;
  answer: string;
  sessionId: string;
  title?: string | null;
}): Promise<boolean> {
  if (!isTauri() || !input.prompt.trim() || !input.answer.trim()) return false;
  return invoke<boolean>("neuro_chat_remember", {
    project: input.project,
    prompt: input.prompt,
    answer: input.answer,
    title: input.title ?? null,
    sessionId: input.sessionId,
  });
}

export async function neuroMemoryRemove(id: string): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke<boolean>("neuro_memory_remove", { id });
}

export async function neuroMemoryStats(): Promise<NeuroMemoryStats | null> {
  if (!isTauri()) return null;
  return invoke<NeuroMemoryStats>("neuro_memory_stats");
}

/**
 * Always-on workspace plan: the Rust micro agents (propose → critique) over the
 * project's index. Null when the task has no strong match (chat, or not in this project).
 */
export async function neuroWorkspacePlan(input: {
  project: string;
  task: string;
  paths?: string[];
}): Promise<string | null> {
  if (!isTauri() || !input.project.trim() || !input.task.trim()) return null;
  return invoke<string | null>("neuro_workspace_plan", {
    project: input.project,
    task: input.task,
    paths: input.paths ?? null,
  });
}

/** Build or refresh the project's index in the background; resolves to its file count. */
export async function neuroWorkspaceWarm(project: string): Promise<number> {
  if (!isTauri() || !project.trim()) return 0;
  return invoke<number>("neuro_workspace_warm", { project });
}
