import { describe, expect, it } from "vitest";
import { cleanDraft, debateRequest, rewritePrompt, splitSentences } from "./promptDebate";

// Tiny "embedding": [mentions the start menu, mentions clicking].
const vec = (t: string) => [/start menu/i.test(t) ? 1 : 0.05, /click/i.test(t) ? 1 : 0.05];
const embed = async (texts: string[]) => texts.map(vec);

describe("Enhance: Grok drafts, the embedding model reviews", () => {
  it("sends the review back until the draft keeps every part of the request", async () => {
    const prompts: string[] = [];
    const drafts = ["Add a start menu to the desktop.", "Add a start menu to the desktop, and make it open when the button is clicked."];
    const rewrite = async (p: string) => {
      prompts.push(p);
      return drafts[prompts.length - 1]!;
    };
    const out = await debateRequest("Add a start menu. Make it open on click.", [], { modelId: "grok" }, { rewrite, embed, active: true });
    expect(out!.improved).toBe(drafts[1]);
    expect(out!.rounds.map((r) => r.accepted)).toEqual([false, true]);
    expect(out!.rounds[0]!.dropped).toEqual(["Make it open on click."]);
    expect(prompts[1]).toContain('It dropped this part of the request: "Make it open on click."');
    expect(prompts[1]).toContain("YOUR PREVIOUS VERSION:\nAdd a start menu to the desktop.");
  });

  it("sends nothing new when no draft stays close to the request, and is off without embeddings", async () => {
    const rewrite = async () => "Rewrite the whole app in another language.";
    expect(await debateRequest("Add a start menu. Make it open on click.", [], { modelId: "grok" }, { rewrite, embed: async (t) => t.map((x) => (x.startsWith("Rewrite") ? [0, 0, 1] : [1, 1, 0])), active: true })).toBeNull();
    expect(await debateRequest("anything at all here", [], { modelId: "grok" }, { rewrite, embed, active: false })).toBeNull();
  });

  it("cleans the model's reply and builds the review prompt", () => {
    expect(cleanDraft('Improved request: "Add a footer."')).toBe("Add a footer.");
    expect(cleanDraft("```\nAdd a footer.\n```")).toBe("Add a footer.");
    expect(splitSentences("Add a start menu. Ok. Make it open on click.")).toEqual(["Add a start menu.", "Make it open on click."]);
    const p = rewritePrompt("Fix it", ["Current problems in a.js: line 3"]);
    expect(p).toContain("Do not use any tools. Reply with ONLY the rewritten request.");
    expect(p).toContain("- Current problems in a.js: line 3");
  });
});
