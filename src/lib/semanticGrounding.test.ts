import { describe, expect, it } from "vitest";
import { groundRequest, meaningLine, semanticNotice, semanticStatus, splitRequirements, type Grounding } from "./semanticGrounding";
import { ensureEmbedModel } from "./embeddings";

describe("semantic stage", () => {
  it("splits a request into its separate requirements", () => {
    expect(
      splitRequirements("Restore the open tabs after a crash, and show a toast when it worked. Also keep the scroll position of each tab"),
    ).toEqual(["Restore the open tabs after a crash", "show a toast when it worked", "keep the scroll position of each tab"]);
    expect(splitRequirements("- add a dark theme toggle\n- remember the choice between runs\n1. ok")).toEqual([
      "add a dark theme toggle",
      "remember the choice between runs",
    ]);
    // One requirement has no parts; fragments under three words are not parts.
    expect(splitRequirements("Fix the rounding of shop bonuses")).toEqual([]);
    expect(splitRequirements("Fix it. Thanks!")).toEqual([]);
    // Code blocks are not requirements.
    expect(splitRequirements("Rename the cart total helper\n```ts\nconst a = 1; then b();\n```\nthen update its tests everywhere")).toEqual([
      "Rename the cart total helper",
      "update its tests everywhere",
    ]);
    expect(splitRequirements(Array.from({ length: 9 }, (_, i) => `make step ${i} work`).join("\n"))).toHaveLength(5);
  });

  it("says in the plan what the stage did, and in the chat when it did not run", () => {
    const g: Grounding = {
      clauses: [
        { id: 0, text: "restore tabs and show a toast", grounded: [] },
        { id: 1, text: "restore tabs", grounded: [] },
        { id: 2, text: "show a toast", grounded: [] },
      ],
      embedded: 812,
      total: 1204,
      model: "qwen3-embedding",
    };
    expect(meaningLine(g)).toBe("Meaning: qwen3-embedding grounded the request and its 2 parts in the code (812 of 1204 symbols embedded; the rest fill in the background).");
    expect(meaningLine(null, { state: "off", detail: "", at: 1 })).toBe("Meaning: off (no embedding model); matched by words only.");
    expect(meaningLine(null, { state: "unavailable", detail: "connection refused", at: 1 })).toBe("Meaning: unavailable (connection refused); matched by words only.");
    expect(meaningLine(null, { state: "loading", detail: "", at: 1 })).toBe("Meaning: the embedding model is still loading; matched by words only this time.");
    expect(semanticNotice({ state: "on", detail: "", at: 1 })).toBeNull();
    expect(semanticNotice({ state: "loading", detail: "", at: 1 })).toBeNull();
    expect(semanticNotice({ state: "off", detail: "", at: 1 })).toContain("Settings → Account → Embed model");
    expect(semanticNotice({ state: "unavailable", detail: "the embedding server does not answer", at: 1 })).toContain("by words only");
  });

  it("does not run outside the desktop app", async () => {
    expect(await ensureEmbedModel()).toEqual({ ready: false, ms: 0 });
    expect(await groundRequest("C:/proj", "restore the tabs after a crash")).toBeNull();
    expect(semanticStatus().state).toBe("off");
  });
});
