import { describe, expect, it } from "vitest";
import {
  coversIdentifiers,
  hybridScores,
  memoryRecallScore,
  splitIdentifier,
  tokenize,
  tokenizeLeaves,
} from "./neuroBm25";

describe("neuroBm25", () => {
  it("splits camelCase and acronyms the way the ranker was trained", () => {
    expect(splitIdentifier("getScreenLineCount")).toEqual([
      "get",
      "screen",
      "line",
      "count",
    ]);
    expect(splitIdentifier("HTTPServer")).toEqual(["http", "server"]);
    expect(splitIdentifier("TextEditor")).toEqual(["text", "editor"]);
  });

  it("drops the glued form from leaves so prose can cover an identifier", () => {
    expect(tokenizeLeaves("getScreenLineCount")).toEqual([
      "get",
      "screen",
      "line",
      "count",
    ]);
    expect(tokenize("getScreenLineCount")).toContain("getscreenlinecount");
    expect(
      coversIdentifiers(
        "get_screen_line_count.rs",
        "src/get_screen_line_count.rs",
        "getScreenLineCount",
      ),
    ).toBe(true);
    expect(coversIdentifiers("Button.tsx", "src/Button.tsx", "text editor")).toBe(
      false,
    );
  });

  it("ranks a rare term above a long common document and keeps content first", () => {
    const docs = [
      { name: "zzz.rs", path: "a/zzz.rs", body: "alpha alpha alpha alpha alpha" },
      { name: "aaa.rs", path: "b/aaa.rs", body: "alpha rareterm rareterm" },
    ];
    const scores = hybridScores("rareterm", docs);
    expect(scores[1]!).toBeGreaterThan(scores[0]!);
  });

  it("weights a rule above an insight at the same BM25 and coverage", () => {
    expect(memoryRecallScore(2, 1, "rule", 0)).toBeGreaterThan(
      memoryRecallScore(2, 1, "insight", 0),
    );
    expect(memoryRecallScore(2, 1, "failure", 1)).toBeGreaterThan(
      memoryRecallScore(2, 1, "failure", 0),
    );
  });
});
