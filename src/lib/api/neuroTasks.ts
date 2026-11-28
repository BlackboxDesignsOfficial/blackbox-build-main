/**
 * API domain: problems from the Coding Agent's build / test / lint runs
 * (Rust `neuro_problems.rs`). The agent's MCP server records them after every
 * `neuro_task` / `neuro_job` run: the latest problems per workspace and run
 * slot (a task id, or the command's program). A clean run of the same slot
 * clears it. The app shows them in the workspace's Problems list and in the
 * next VERIFY note. Outside Tauri every call resolves empty.
 */

import { invoke, isTauri } from "./host";

export type TaskProblem = {
  /** Absolute path. */
  path: string;
  /** Workspace-relative path. */
  rel: string;
  line: number;
  column?: number | null;
  severity: string;
  code?: string | null;
  message: string;
  /** Which matcher found it (tsc, rustc, eslint, …). */
  source: string;
};

export type TaskProblemSlot = {
  slot: string;
  command: string;
  job: string;
  finishedAt: number;
  exitCode: number;
  problems: TaskProblem[];
};

export async function neuroTaskProblems(root: string): Promise<TaskProblemSlot[]> {
  if (!isTauri() || !root.trim()) return [];
  try {
    return (await invoke<TaskProblemSlot[]>("neuro_task_problems", { root })) ?? [];
  } catch {
    return [];
  }
}

export async function neuroTaskProblemsClear(root: string, slot?: string): Promise<void> {
  if (!isTauri() || !root.trim()) return;
  await invoke<void>("neuro_task_problems_clear", { root, slot: slot ?? null });
}

/** A run that failed: a non-zero exit, or an error problem. */
export function slotFailed(slot: TaskProblemSlot): boolean {
  return slot.exitCode !== 0 || slot.problems.some((p) => p.severity === "error");
}
