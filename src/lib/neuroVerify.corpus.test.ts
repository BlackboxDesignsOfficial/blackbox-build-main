/**
 * False-alarm guard: every source file in this repo compiles, so the
 * verifier must call every one of them clean. A failure here is a lexer bug,
 * not a bug in the file it names.
 */
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";
import { checkSyntax } from "./neuroVerify";

const ROOT = join(__dirname, "..", "..");
const SKIP = new Set(["node_modules", "target", "dist", ".git", ".neuro-backup", ".neuro-logs", "gen"]);

function walk(dir: string, exts: RegExp, out: string[]): string[] {
  let names: string[] = [];
  try {
    names = readdirSync(dir);
  } catch {
    return out;
  }
  for (const name of names) {
    if (SKIP.has(name)) continue;
    const full = join(dir, name);
    let isDir = false;
    try {
      isDir = statSync(full).isDirectory();
    } catch {
      continue;
    }
    if (isDir) walk(full, exts, out);
    else if (exts.test(name)) out.push(full);
  }
  return out;
}

describe("neuro verify corpus", () => {
  it("calls every TypeScript and Rust source file in this repo clean", () => {
    const files = [
      ...walk(join(ROOT, "src"), /\.(ts|tsx)$/, []),
      ...walk(join(ROOT, "src-tauri", "src"), /\.rs$/, []),
    ];
    expect(files.length).toBeGreaterThan(100);
    const alarms: string[] = [];
    for (const file of files) {
      const verdict = checkSyntax(file, readFileSync(file, "utf8"));
      if (!verdict.ok) {
        alarms.push(`${relative(ROOT, file)}:${verdict.issue?.line} ${verdict.issue?.message}`);
      }
    }
    expect(alarms).toEqual([]);
  }, 60_000);
});
