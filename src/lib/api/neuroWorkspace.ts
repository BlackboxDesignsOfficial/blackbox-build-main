/**
 * API domain: Neurosymbolic Workspace (Rust `neuro_workspace.rs`, `neuro_packs.rs`).
 * Outside Tauri every call resolves empty, so `dev:ui` and tests stay quiet.
 */

import { invoke, isTauri } from "./host";
import type { NeuroMemoryEntry } from "./neuroMemory";

export type WsOverview = {
  /** Null when no project is open (memory and training sets only). */
  root: string | null;
  project: string | null;
  files: number;
  symbols: number;
  memory: { total: number; byType: Record<string, number>; file: string };
  enforcedRules: number;
  packs: number;
  packEntries: number;
  typeChecker: boolean;
};

export type WsFileHit = { path: string; score: number; positions: number[] };
export type WsSymbol = { name: string; kind: string; start: number; end: number };
export type WsSlice = { path: string; text: string; start: number; end: number; total: number };
export type WsLocateHit = {
  path: string;
  name: string | null;
  kind: string;
  start: number;
  end: number;
  score: number;
  matched: string[];
};
/** Code a part of the request means, found by the embedding model (`neuro_intel::ground`). */
export type WsGrounded = {
  path: string;
  name: string | null;
  kind: string;
  start: number;
  end: number;
  /** Cosine similarity to the part. */
  similarity: number;
  /** Standard deviations above the code's mean for the part. */
  z: number;
  /** How strongly it is meant: 0.5 at the bar chance does not reach, 1 a deviation above it. */
  strength: number;
};
export type WsGrounding = { on: boolean; parts: WsGrounded[][]; embedded: number; total: number };
export type WsCallSite = { path: string; line: number; text: string; within: string | null };
export type WsGraph = {
  name: string;
  definitions: Array<{ path: string; line: number; end: number; kind: string }>;
  callers: WsCallSite[];
  callees: Array<{ name: string; path: string; line: number }>;
};
export type WsCheckRow = { check: string; pass: boolean; detail: string; line: number | null; skipped: boolean };
export type WsCheckReport = { verdict: "pass" | "fail"; checks: WsCheckRow[]; advisories: string[] };
export type PackSummary = {
  name: string;
  title: string;
  source: string;
  entries: number;
  enforced: number;
  builtin: boolean;
  file: string | null;
};
export type PackEntry = {
  id: string;
  type: string;
  content: string;
  tags: string[];
  metadata: Record<string, unknown>;
};
export type TeachResult = { pack: string; added: number; confirmed: number; skipped: number; removed?: number };
/** A training set taken off the list, and how many of its lessons left memory. */
export type RemovedSet = { pack: string; title: string; forgotten: number };
/** One training set an import made or replaced. */
export type ImportedSet = {
  name: string;
  title: string;
  passages: number;
  files: number;
  skipped: number;
  added: number;
  confirmed: number;
  removed: number;
  capped: boolean;
};

const desktop = () => isTauri();

export async function wsOverview(project: string): Promise<WsOverview | null> {
  return desktop() ? invoke<WsOverview>("neuro_ws_overview", { project }) : null;
}

export async function wsFindFiles(project: string, query: string, limit = 40): Promise<WsFileHit[]> {
  return desktop() ? invoke<WsFileHit[]>("neuro_ws_find_files", { project, query, limit }) : [];
}

export async function wsOutline(project: string, path: string): Promise<WsSymbol[]> {
  return desktop() ? invoke<WsSymbol[]>("neuro_ws_outline", { project, path }) : [];
}

export async function wsRead(project: string, path: string, start?: number, end?: number): Promise<WsSlice | null> {
  return desktop()
    ? invoke<WsSlice>("neuro_ws_read", { project, path, start: start ?? null, end: end ?? null })
    : null;
}

export async function wsLocate(project: string, query: string, limit = 20): Promise<WsLocateHit[]> {
  return desktop() ? invoke<WsLocateHit[]>("neuro_ws_locate", { project, query, limit }) : [];
}

/** The semantic stage: each text (the request, then its parts) grounded in the workspace's code by meaning. */
export async function wsGround(project: string, parts: string[], limit = 6): Promise<WsGrounding | null> {
  return desktop() ? invoke<WsGrounding>("neuro_ws_ground", { project, parts, limit }) : null;
}

export async function wsGraph(project: string, name: string, path?: string | null): Promise<WsGraph | null> {
  return desktop() ? invoke<WsGraph>("neuro_ws_graph", { project, name, path: path ?? null }) : null;
}

export async function wsCheck(input: {
  project: string;
  path: string;
  code?: string;
  start?: number | null;
  end?: number | null;
  constraints?: string;
  types?: boolean;
}): Promise<WsCheckReport | null> {
  if (!desktop()) return null;
  return invoke<WsCheckReport>("neuro_ws_check", {
    project: input.project,
    path: input.path,
    code: input.code?.trim() ? input.code : null,
    start: input.start ?? null,
    end: input.end ?? null,
    constraints: input.constraints ?? null,
    types: input.types ?? false,
  });
}

export async function packList(): Promise<PackSummary[]> {
  return desktop() ? invoke<PackSummary[]>("neuro_pack_list") : [];
}

export async function packEntries(name: string): Promise<PackEntry[]> {
  return desktop() ? invoke<PackEntry[]>("neuro_pack_entries", { name }) : [];
}

export async function packImport(path: string): Promise<PackSummary[]> {
  return desktop() ? invoke<PackSummary[]>("neuro_pack_import", { path }) : [];
}

/** Documentation and examples straight into training sets (a folder: one set per subfolder), taught into memory. */
export async function packImportDocs(path: string): Promise<ImportedSet[]> {
  return desktop() ? invoke<ImportedSet[]>("neuro_pack_import_docs", { path }) : [];
}

export async function packTeach(name: string): Promise<TeachResult | null> {
  return desktop() ? invoke<TeachResult>("neuro_pack_teach", { name }) : null;
}

/** Delete a taught training set and the lessons it wrote into memory. */
export async function packRemove(name: string): Promise<RemovedSet | null> {
  return desktop() ? invoke<RemovedSet>("neuro_pack_remove", { name }) : null;
}

export async function memoryUpdate(id: string, content?: string, tags?: string[]): Promise<NeuroMemoryEntry | null> {
  return desktop()
    ? invoke<NeuroMemoryEntry>("neuro_memory_update", { id, content: content ?? null, tags: tags ?? null })
    : null;
}
