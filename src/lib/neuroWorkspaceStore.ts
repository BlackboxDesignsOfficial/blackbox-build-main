/**
 * State of the Neurosymbolic Workspace (Pulsar-style): workspace folders (any
 * folders on this PC, remembered), open file tabs, the selection, unsaved
 * buffers, the tool dock, and whether the Grok Build CLI chat sits beside it.
 * The prompt builder reads this so the CLI (the neural side) always knows what
 * is open, what is selected, and which files have unsaved edits.
 */

import { useSyncExternalStore } from "react";

export type NeuroTab = "check" | "graph" | "memory" | "packs" | "overview";

/** `root` is the workspace folder that owns the file; `rel` is relative to it. */
export type WsTab = { root: string; rel: string };
export type WsSelection = { root: string; rel: string; start: number; end: number; text: string };
export type WsGraphTarget = { root: string; rel: string; name: string };
export type NeuroFocus = { path: string; line?: number; end?: number };

export type WorkspaceRun = { path: string; command: string; exitCode: number | null; stdout: string; stderr: string; timedOut: boolean };

export type WorkspaceState = {
  open: boolean;
  dock: NeuroTab;
  dockOpen: boolean;
  chat: boolean;
  folders: string[];
  root: string | null;
  tabs: WsTab[];
  active: number;
  reveal: { line: number; end: number; nonce: number } | null;
  selection: WsSelection | null;
  /** Absolute paths with unsaved edits. */
  dirty: string[];
  /** Removed from the workspace view (still on disk). */
  hidden: string[];
  /** Editor problems per file (lower-cased absolute path) and the last Run. */
  problems: Record<string, Array<{ line: number; message: string; severity: string }>>;
  lastRun: WorkspaceRun | null;
  graph: WsGraphTarget | null;
  nonce: number;
};

const FOLDERS_KEY = "blackbox-build.ws-folders";

function loadFolders(): string[] {
  try {
    const raw = typeof localStorage === "undefined" ? null : localStorage.getItem(FOLDERS_KEY);
    const list = raw ? (JSON.parse(raw) as unknown) : [];
    return Array.isArray(list) ? list.filter((x): x is string => typeof x === "string" && x.trim().length > 0) : [];
  } catch {
    return [];
  }
}

function saveFolders(folders: string[]): void {
  try {
    localStorage.setItem(FOLDERS_KEY, JSON.stringify(folders));
  } catch {
    /* not remembered this time */
  }
}

const INITIAL = (): WorkspaceState => ({
  open: false,
  dock: "check",
  dockOpen: true,
  chat: true,
  folders: loadFolders(),
  root: null,
  tabs: [],
  active: -1,
  reveal: null,
  selection: null,
  dirty: [],
  hidden: loadHidden(),
  problems: {},
  lastRun: null,
  graph: null,
  nonce: 0,
});

let state: WorkspaceState = INITIAL();
const listeners = new Set<() => void>();

function set(next: Partial<WorkspaceState>): void {
  state = { ...state, ...next, nonce: state.nonce + 1 };
  for (const l of listeners) l();
}

/* ------------------------------------------------------------------ */
/* Paths                                                               */
/* ------------------------------------------------------------------ */

export const normPath = (p: string) => p.replace(/\\/g, "/").replace(/^\.\//, "").replace(/\/+$/, "");
const lower = (p: string) => normPath(p).toLowerCase();

export function joinPath(root: string, rel: string): string {
  const sep = root.includes("\\") ? "\\" : "/";
  const r = rel.replace(/[\\/]+/g, sep).replace(/^[\\/]+/, "");
  return /[\\/]$/.test(root) ? root + r : `${root}${sep}${r}`;
}

export function tabPath(t: WsTab): string {
  return joinPath(t.root, t.rel);
}

export function dirName(p: string): string {
  const i = Math.max(p.lastIndexOf("\\"), p.lastIndexOf("/"));
  return i > 0 ? p.slice(0, i) : p;
}

/** The workspace folder that owns `abs` (longest match), if any. */
export function ownerFolder(abs: string, folders: string[] = state.folders): string | null {
  const a = lower(abs);
  let best: string | null = null;
  for (const f of folders) {
    const fl = lower(f);
    if ((a === fl || a.startsWith(fl + "/")) && (!best || fl.length > lower(best).length)) best = f;
  }
  return best;
}

/* ------------------------------------------------------------------ */
/* Actions                                                             */
/* ------------------------------------------------------------------ */

/** Tests only. */
export function resetNeuroWorkspace(): void {
  state = { ...INITIAL(), folders: [], hidden: [] };
  for (const l of listeners) l();
}

export function getNeuroWorkspace(): WorkspaceState {
  return state;
}

export function openNeuroWorkspace(tab?: NeuroTab): void {
  set({ open: true, ...(tab ? { dock: tab, dockOpen: true } : {}) });
}

export function closeNeuroWorkspace(): void {
  if (state.open) set({ open: false });
}

export function toggleNeuroWorkspace(): void {
  if (state.open) closeNeuroWorkspace();
  else openNeuroWorkspace();
}

export function setNeuroWorkspaceTab(tab: NeuroTab): void {
  set({ dock: tab, dockOpen: true });
}

export function setDockOpen(open: boolean): void {
  set({ dockOpen: open });
}

export function setChatVisible(chat: boolean): void {
  set({ chat });
}

export function setWorkspaceRoot(root: string | null): void {
  if (root !== state.root) set({ root });
}

/** Add a folder to the workspace (Pulsar: Add Project Folder). Remembered across launches. */
export function addFolder(path: string): void {
  const p = path.trim();
  if (!p) return;
  if (state.folders.some((f) => lower(f) === lower(p))) {
    set({ root: state.folders.find((f) => lower(f) === lower(p)) ?? p });
    return;
  }
  const folders = [...state.folders, p];
  saveFolders(folders);
  set({ folders, root: p });
}

export function removeFolder(path: string): void {
  const folders = state.folders.filter((f) => lower(f) !== lower(path));
  saveFolders(folders);
  const root = state.root && lower(state.root) === lower(path) ? folders[0] ?? null : state.root;
  set({ folders, root });
}

/** Open (or focus) a file tab, optionally revealing a line range. */
export function openFile(input: { root?: string | null; rel: string; line?: number; end?: number }): void {
  const root = input.root ?? state.root;
  if (!root) return;
  const rel = normPath(input.rel);
  let i = state.tabs.findIndex((t) => lower(t.root) === lower(root) && normPath(t.rel).toLowerCase() === rel.toLowerCase());
  const tabs = i === -1 ? [...state.tabs, { root, rel }] : state.tabs;
  if (i === -1) i = tabs.length - 1;
  set({
    open: true,
    root,
    tabs,
    active: i,
    reveal: input.line ? { line: input.line, end: input.end ?? input.line, nonce: state.nonce + 1 } : null,
  });
}

/** Open any file on the PC by absolute path (File → Open): owned by a workspace folder, or its own folder. */
export function openPath(abs: string, line?: number, end?: number): void {
  const root = ownerFolder(abs) ?? dirName(abs);
  const rel = normPath(abs).slice(normPath(root).length).replace(/^\/+/, "");
  openFile({ root, rel, line, end });
}

export function activateTab(index: number): void {
  const tab = state.tabs[index];
  if (!tab) return;
  set({ active: index, root: tab.root, reveal: null });
}

export function closeTab(index: number): void {
  const closed = state.tabs[index];
  const tabs = state.tabs.filter((_, i) => i !== index);
  const active = tabs.length === 0 ? -1 : Math.min(state.active > index ? state.active - 1 : state.active, tabs.length - 1);
  const selection =
    closed && state.selection && lower(state.selection.root) === lower(closed.root) && state.selection.rel === closed.rel
      ? null
      : state.selection;
  const dirty = closed ? state.dirty.filter((p) => lower(p) !== lower(tabPath(closed))) : state.dirty;
  set({ tabs, active, selection, dirty, reveal: null });
}

/** Re-point tabs after a rename on disk. */
export function renameTabs(fromAbs: string, toAbs: string): void {
  const from = lower(fromAbs);
  const tabs = state.tabs.map((t) => {
    const p = lower(tabPath(t));
    if (p !== from && !p.startsWith(from + "/")) return t;
    const moved = normPath(toAbs) + normPath(tabPath(t)).slice(normPath(fromAbs).length);
    const root = ownerFolder(moved) ?? t.root;
    return { root, rel: normPath(moved).slice(normPath(root).length).replace(/^\/+/, "") };
  });
  set({ tabs });
}

export function setSelection(selection: WsSelection | null): void {
  const same =
    selection === state.selection ||
    (selection &&
      state.selection &&
      selection.rel === state.selection.rel &&
      selection.start === state.selection.start &&
      selection.end === state.selection.end &&
      selection.text === state.selection.text);
  if (!same) set({ selection });
}

export function setProblems(abs: string, list: Array<{ line: number; message: string; severity: string }>): void {
  const k = abs.toLowerCase();
  if (JSON.stringify(state.problems[k] ?? []) === JSON.stringify(list)) return;
  set({ problems: { ...state.problems, [k]: list } });
}

export function setLastRun(run: WorkspaceRun | null): void {
  set({ lastRun: run });
}

export function setDirty(abs: string, isDirty: boolean): void {
  const has = state.dirty.some((p) => lower(p) === lower(abs));
  if (isDirty === has) return;
  set({ dirty: isDirty ? [...state.dirty, abs] : state.dirty.filter((p) => lower(p) !== lower(abs)) });
}

export function showGraph(target: WsGraphTarget): void {
  set({ graph: target, dock: "graph", dockOpen: true });
}

/** Plan links, check rows, locate hits: open the file at a line (relative to the current folder, or absolute). */
export function focusNeuroWorkspace(focus: NeuroFocus): void {
  if (/^([A-Za-z]:[\\/]|\/|\\\\)/.test(focus.path)) openPath(focus.path, focus.line, focus.end);
  else openFile({ rel: focus.path, line: focus.line, end: focus.end });
}

/** Hand text to the workspace's own Grok Build CLI chat (never the regular chats). */
export function handToChat(text: string): void {
  if (typeof window === "undefined" || !text.trim()) return;
  window.dispatchEvent(new CustomEvent("bb:neuro-chat-insert", { detail: { text } }));
}

/* Remove from workspace (Pulsar-style): hidden from the tree, untouched on disk. */
const HIDDEN_KEY = "blackbox-build.ws-hidden";

function loadHidden(): string[] {
  try {
    const raw = typeof localStorage === "undefined" ? null : localStorage.getItem(HIDDEN_KEY);
    const list = raw ? (JSON.parse(raw) as unknown) : [];
    return Array.isArray(list) ? list.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

function saveHidden(list: string[]): void {
  try {
    localStorage.setItem(HIDDEN_KEY, JSON.stringify(list));
  } catch {
    /* not remembered this time */
  }
}

export function hidePath(abs: string): void {
  if (state.hidden.some((p) => lower(p) === lower(abs))) return;
  const hidden = [...state.hidden, abs];
  saveHidden(hidden);
  set({ hidden });
}

export function unhidePath(abs: string): void {
  const hidden = state.hidden.filter((p) => lower(p) !== lower(abs));
  saveHidden(hidden);
  set({ hidden });
}

export function isHidden(abs: string, hidden: string[] = state.hidden): boolean {
  const a = lower(abs);
  return hidden.some((p) => a === lower(p));
}

function subscribe(l: () => void): () => void {
  listeners.add(l);
  return () => {
    listeners.delete(l);
  };
}

export function useNeuroWorkspace(): WorkspaceState {
  return useSyncExternalStore(
    subscribe,
    () => state,
    () => state,
  );
}
