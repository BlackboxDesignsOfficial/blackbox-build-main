import { describe, expect, it } from "vitest";
import { importSummary } from "./trainingSetImport";
import type { ImportedSet } from "./api/neuroWorkspace";

const set = (title: string, patch: Partial<ImportedSet> = {}): ImportedSet => ({
  name: title.toLowerCase(),
  title,
  passages: 120,
  files: 14,
  skipped: 0,
  added: 120,
  confirmed: 0,
  removed: 0,
  capped: false,
  ...patch,
});

describe("training set import", () => {
  it("says what each set got and how recall will find it", () => {
    expect(importSummary([set("cleo"), set("luau", { passages: 2500, added: 40, removed: 3, capped: true })], true)).toBe(
      "Imported 2 training sets: cleo: 120 passages from 14 files (120 new); luau: 2500 passages from 14 files (40 new, 3 gone), capped. Their vectors fill in the background, so recall finds them by meaning as well as by words.",
    );
    expect(importSummary([set("guide", { files: 1, added: 0 })], false)).toBe(
      "Imported 1 training set: guide: 120 passages (unchanged). Recall finds them by words; an embedding model (Settings → Account → Embed model) finds them by meaning too.",
    );
    expect(importSummary([], true)).toBe("Nothing imported.");
  });
});
