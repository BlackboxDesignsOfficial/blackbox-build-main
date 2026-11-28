import { describe, expect, it, beforeEach } from "vitest";
import {
  DeliveryLedger,
  estimateTokens,
  renderContextPack,
  resetContextPackLedgers,
  stripPackedAttachmentRefs,
  WHOLE_FILE_TOKENS,
  type PackFile,
} from "./contextPack";

const SOURCE = [
  "export function getScreenLineCount() {",
  "  return screen.lines.length;",
  "}",
  "",
  "export function unrelatedHelper() {",
  "  return computeTaxes(year);",
  "}",
  "",
].join("\n");

function file(text: string, path = "src/editor.ts"): PackFile {
  return { path, name: "editor.ts", text };
}

describe("context pack", () => {
  beforeEach(() => resetContextPackLedgers());

  it("counts tokens the way the atom-mcp budget does", () => {
    expect(estimateTokens("")).toBe(0);
    expect(estimateTokens("abcd")).toBe(2);
  });

  it("inlines the matching symbol and leaves the other one out when the budget is tight", () => {
    const ledger = new DeliveryLedger();
    const padded = `${SOURCE}\n${"// pad\n".repeat(400)}`;
    const pack = renderContextPack({
      task: "screen line count",
      files: [file(padded)],
      ledger,
      budget: 900,
    });
    expect(pack).toContain("getScreenLineCount");
    expect(pack).toContain("do not read these files whole");
    expect(pack).not.toContain("return computeTaxes");
  });

  it("sends a small file once, then only an already-sent line", () => {
    const text = "export const answer = 1;\n";
    expect(estimateTokens(text)).toBeLessThan(WHOLE_FILE_TOKENS);
    const ledger = new DeliveryLedger();
    const first = renderContextPack({
      task: "answer",
      files: [file(text, "src/answer.ts")],
      ledger,
    });
    expect(first).toContain("export const answer = 1;");
    const second = renderContextPack({
      task: "answer",
      files: [file(text, "src/answer.ts")],
      ledger,
    });
    expect(second).toContain("already sent, unchanged");
    expect(second).not.toContain("export const answer = 1;");
  });

  it("sends a symbol again after its body changes", () => {
    const ledger = new DeliveryLedger();
    const input = {
      task: "screen line count",
      files: [file(SOURCE)],
      ledger,
      budget: 6000,
    };
    const first = renderContextPack(input);
    expect(first).toContain("screen.lines.length");
    const changed = SOURCE.replace("screen.lines.length", "viewport.rows");
    const second = renderContextPack({ ...input, files: [file(changed)] });
    expect(second).toContain("viewport.rows");
  });

  it("strips @path only for files that were packed", () => {
    const raw = "fix the count\n\n@C:/proj/src/editor.ts\n@C:/proj/shot.png";
    expect(stripPackedAttachmentRefs(raw, ["C:/proj/src/editor.ts"])).toBe(
      "fix the count\n\n@C:/proj/shot.png",
    );
  });

  it("keeps the skeleton when no symbol matches, and does not paste every body", () => {
    const ledger = new DeliveryLedger();
    const padded = `${SOURCE}\n${"// pad\n".repeat(400)}`;
    const pack = renderContextPack({
      task: "",
      files: [file(padded)],
      ledger,
    });
    expect(pack).toContain("symbols");
    expect(pack).toContain("getScreenLineCount");
    expect(pack).not.toContain("screen.lines.length");
    expect(pack).not.toContain("return computeTaxes");
  });
});
