import { describe, expect, it } from "vitest";
import { enhancePrompt, renderEnhancement } from "./promptEnhance";

const noHistory = { search: async () => [] };

describe("prompt enhancement (symbolic, no model call)", () => {
  it("resolves 'this' to the open file and the selection", async () => {
    const lines = await enhancePrompt(
      { text: "make this responsive", folder: "C:/os", activeFile: "C:/os/index.html", selection: { start: 12, end: 30 } },
      noHistory,
    );
    expect(lines[0]).toBe('"this / it" refers to C:/os/index.html lines 12-30 (selected).');
  });

  it("adds current problems only when the message asks for a fix", async () => {
    const problems = [
      { line: 7, message: "<div> opened here is never closed", severity: "error" },
      { line: 9, message: "duplicate id win", severity: "warning" },
    ];
    const fix = await enhancePrompt({ text: "fix the errors", folder: "C:/os", activeFile: "C:/os/index.html", problems }, noHistory);
    expect(fix.some((l) => l.startsWith("Current problems in index.html: line 7: <div> opened here is never closed; line 9: duplicate id win"))).toBe(true);
    const unrelated = await enhancePrompt({ text: "add a clock to the taskbar", folder: "C:/os", activeFile: "C:/os/index.html", problems }, noHistory);
    expect(unrelated.some((l) => l.startsWith("Current problems"))).toBe(false);
  });

  it("adds the last failed run when the message is about errors or running", async () => {
    const lastRun = { command: "node kernel.js", exitCode: 1, stdout: "", stderr: "ReferenceError: desk is not defined\n    at boot (kernel.js:4:3)", timedOut: false };
    const lines = await enhancePrompt({ text: "it crashes when I run it", folder: "C:/os", lastRun }, noHistory);
    expect(lines.some((l) => l.startsWith("Last run: `node kernel.js` exited 1:") && l.includes("ReferenceError"))).toBe(true);
    const ok = await enhancePrompt({ text: "it crashes when I run it", folder: "C:/os", lastRun: { ...lastRun, exitCode: 0 } }, noHistory);
    expect(ok.some((l) => l.startsWith("Last run"))).toBe(false);
  });

  it("brings in similar past solutions and failures from the learning loop", async () => {
    const search = async () => [
      { type: "rule", content: "irrelevant" },
      { type: "solution", content: "Solved: add a start menu (changed os/menu.js)" },
      { type: "failure", content: "Did not finish: start menu via canvas. Two turns without progress." },
    ];
    const lines = await enhancePrompt({ text: "add a start menu with app icons", folder: "C:/os" }, { search });
    expect(lines).toContain("A similar task was solved before: Solved: add a start menu (changed os/menu.js)");
    expect(lines.some((l) => l.startsWith("A similar attempt did not work before (avoid repeating it):"))).toBe(true);
    expect(lines.some((l) => l.startsWith("Done means:"))).toBe(true);
  });

  it("leaves a plain question alone", async () => {
    expect(await enhancePrompt({ text: "what does boot() return?", folder: "C:/os" }, noHistory)).toEqual([]);
    expect(renderEnhancement([])).toBe("");
    expect(renderEnhancement(["a"])).toBe("=== REQUEST CONTEXT (added by Blackbox Code from the workspace) ===\n• a");
  });
});

describe("prompt enhancement: drawing guidance", () => {
  it("attaches the most relevant drawing guidance when asked to draw something", async () => {
    const search = async () => [
      { type: "rule", content: "Never block zooming in the viewport meta tag.", tags: ["viewport", "accessibility"] },
      { type: "pattern", content: "Place folds where fabric is stressed: tension folds radiate from pull points.", tags: ["clothing", "folds"] },
      { type: "pattern", content: "Render metals with high-contrast multi-stop gradients.", tags: ["jewelry", "metal"] },
    ];
    const lines = await enhancePrompt({ text: "draw a satin dress with a gold necklace on the avatar", folder: "C:/avatar-game" }, { search });
    expect(lines).toContain("Drawing guidance: Place folds where fabric is stressed: tension folds radiate from pull points.");
    expect(lines).toContain("Drawing guidance: Render metals with high-contrast multi-stop gradients.");
    expect(lines.some((l) => l.includes("viewport"))).toBe(false);
  });
});
