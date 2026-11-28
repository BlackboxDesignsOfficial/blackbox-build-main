import { describe, expect, it } from "vitest";
import { ledgerFor } from "@/lib/contextPack";
import { AUTOPILOT_NOTE, classifyTask, parseStatus, PROTOCOL_FULL, protocolSection } from "./neuroProtocol";

const REAL_FAILING_PROMPT =
  "i want you to take the html5 ai pc project folder i just made and make an html5 based computer operating system " +
  "that can run different htnl5 related files in it that can be crafted by a stdio mcp directly that is connected to the game with full instruction";

describe("neurosymbolic division of labour", () => {
  it("reads the task shape symbolically", () => {
    expect(classifyTask("what does applyShopBonuses return?", false)).toBe("quick");
    expect(classifyTask("fix the shop bonus rounding", true)).toBe("targeted");
    expect(classifyTask("fix the rounding bug in the shop", false)).toBe("explore");
    expect(classifyTask("refactor the whole inventory system across every module", false)).toBe("open");
    expect(classifyTask("make a snake game in this folder", false)).toBe("build");
    expect(classifyTask(REAL_FAILING_PROMPT, false)).toBe("build");
    expect(classifyTask(REAL_FAILING_PROMPT, false, true)).toBe("build");
    expect(classifyTask("what is this folder for?", false, true)).toBe("quick");
  });

  it("saves on thinking and prose, never on code, and never claims blocks that were not sent", () => {
    expect(PROTOCOL_FULL).toContain("Write complete, working code");
    expect(PROTOCOL_FULL).toContain("Never shorten code, leave placeholders or TODOs");
    expect(PROTOCOL_FULL).toContain("the code is never what gets cut");
    expect(PROTOCOL_FULL).toContain("Prefer precise, targeted edits");
    expect(PROTOCOL_FULL).toContain("neuro_apply applies every edit or none");
    expect(PROTOCOL_FULL).toContain("If PLAN is present");
    expect(PROTOCOL_FULL).toContain("You never need to search for a tool");
    expect(PROTOCOL_FULL).not.toMatch(/terse/i);
  });

  it("sends the full protocol once per session, then a one-line reminder with budget, context and status", () => {
    const ledger = ledgerFor("protocol-test-3");
    const first = protocolSection(ledger, { task: REAL_FAILING_PROMPT, targetsKnown: false, greenfield: true, autopilot: true, contextPct: 3 });
    expect(first.startsWith(PROTOCOL_FULL)).toBe(true);
    expect(first).toContain(AUTOPILOT_NOTE);
    expect(first).toContain("This turn: Build it incrementally");
    expect(first).toContain("The folder is empty. FIRST STEP, this turn: write one small runnable file to disk now");
    expect(first).toContain("Context 3% used.");
    const second = protocolSection(ledger, { task: "what does it return?", targetsKnown: false });
    expect(second).toBe(
      "[symbolic side: recall/plan done, verify after your turn. Answer directly; a few sentences of thinking at most. Brief prose, complete code.]",
    );
    const third = protocolSection(ledger, { task: "continue the task", targetsKnown: false, contextPct: 42.4, autopilot: true });
    expect(third).toContain("Context 42% used.");
    expect(third).toContain("End with DONE or NEXT: <next step>.");
  });

  it("reads the autopilot status line", () => {
    expect(parseStatus("All wired up.\n\nNEURO-DONE")).toEqual({ done: true, next: null });
    expect(parseStatus("Made the shell.\n**NEURO-NEXT: add the window manager**")).toEqual({ done: false, next: "add the window manager" });
    expect(parseStatus("NEURO-NEXT: a\nmore text\nNEURO-NEXT: b")).toEqual({ done: false, next: "b" });
    expect(parseStatus("no status here")).toEqual({ done: false, next: null });
    expect(parseStatus("Built it.\nDONE")).toEqual({ done: true, next: null });
    expect(parseStatus("Shell done.\n**NEXT: add the menu**")).toEqual({ done: false, next: "add the menu" });
    expect(parseStatus("next steps are up to you")).toEqual({ done: false, next: null });
    // Common real-world forms.
    expect(parseStatus("All set.\nStatus: DONE")).toEqual({ done: true, next: null });
    expect(parseStatus("Finished the page.\n✅ Done.")).toEqual({ done: true, next: null });
    expect(parseStatus("Wired it up.\n**Next step:** add the tests")).toEqual({ done: false, next: "add the tests" });
    expect(parseStatus("## Done\n- header\n- footer\n- nav\nStill need the footer links.")).toEqual({ done: false, next: null });
  });
});
