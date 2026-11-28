/**
 * API domain: the workspace's real file system (Rust `neuro_fs.rs`): any folder
 * or file on this PC. Outside Tauri every call resolves empty.
 */

import { invoke, isTauri } from "./host";

export type FsItem = { name: string; path: string; isDir: boolean; size: number; mtime: number };
export type FsText = { path: string; text: string; size: number; mtime: number; binary: boolean; tooLarge: boolean };
export type FsStat = { path: string; exists: boolean; isDir: boolean; size: number; mtime: number };

const desktop = () => isTauri();

export async function fsDrives(): Promise<string[]> {
  return desktop() ? invoke<string[]>("neuro_fs_drives") : [];
}

export async function fsList(path: string): Promise<FsItem[]> {
  return desktop() ? invoke<FsItem[]>("neuro_fs_list", { path }) : [];
}

export async function fsReadText(path: string): Promise<FsText | null> {
  return desktop() ? invoke<FsText>("neuro_fs_read", { path }) : null;
}

/** Rejects with a message starting "changed on disk" when the file moved under you. */
export async function fsWriteText(path: string, text: string, expectedMtime?: number, force = false): Promise<FsStat | null> {
  return desktop()
    ? invoke<FsStat>("neuro_fs_write", { path, text, expectedMtime: expectedMtime ?? null, force })
    : null;
}

export async function fsStat(paths: string[]): Promise<FsStat[]> {
  return desktop() && paths.length ? invoke<FsStat[]>("neuro_fs_stat", { paths }) : [];
}

export async function fsCreate(path: string, dir: boolean): Promise<string | null> {
  return desktop() ? invoke<string>("neuro_fs_create", { path, dir }) : null;
}

export async function fsRename(from: string, to: string): Promise<string | null> {
  return desktop() ? invoke<string>("neuro_fs_rename", { from, to }) : null;
}

export async function fsReveal(path: string): Promise<void> {
  if (desktop()) await invoke("neuro_fs_reveal", { path });
}

export async function fsPickFolder(): Promise<string | null> {
  return desktop() ? invoke<string | null>("neuro_fs_pick_folder") : null;
}

/** New Project: an empty folder `name` in Documents/Blackbox Code Projects; its path. Rejects with the reason a name is not usable. */
export async function fsNewProject(name: string): Promise<string | null> {
  return desktop() ? invoke<string>("neuro_fs_new_project", { name }) : null;
}

export type RunResult = { command: string; exitCode: number | null; stdout: string; stderr: string; ms: number; timedOut: boolean };

/** atom-script's job: run a file with the right interpreter, capture output (Rust neuro_run). */
export async function neuroRun(path: string, timeoutMs = 30000): Promise<RunResult> {
  if (!desktop()) throw new Error("Running files needs the desktop app.");
  return invoke<RunResult>("neuro_run", { path, timeoutMs });
}

export async function fsPickFiles(): Promise<string[]> {
  return desktop() ? invoke<string[]>("neuro_fs_pick_files") : [];
}

export type FsBinary = { path: string; mime: string; base64: string; size: number };

/** A file as base64 + MIME (images, fonts, media for the live preview); null outside the desktop app. */
export async function fsReadBase64(path: string, maxBytes = 3 * 1024 * 1024): Promise<FsBinary | null> {
  return desktop() ? invoke<FsBinary>("neuro_fs_read_base64", { path, maxBytes }) : null;
}
