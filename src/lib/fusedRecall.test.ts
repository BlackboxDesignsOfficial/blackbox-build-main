import { describe, expect, it } from "vitest";
import { cosine, embeddingsActive, getEmbedConfig, rrf, vectorKey } from "./embeddings";
import { fuseCodeHits, fusedRecall, type RecallEntry } from "./fusedRecall";

const e = (id: string, content: string, tags: string[]): RecallEntry => ({ id, type: "pattern", content, tags });

describe("fused recall: BM25 + meaning + graph", () => {
  it("is off by default and recalls without an embedding model (BM25 + graph)", async () => {
    expect(getEmbedConfig().enabled).toBe(false);
    expect(embeddingsActive()).toBe(false);
    const pool = [e("a", "prepared statements", ["sql"]), e("b", "cars", ["cars"]), e("c", "fonts", ["type"]), e("d", "grid", ["css"]), e("x", "escape sql input", ["sql"])];
    const out = await fusedRecall("sql injection", "C:/w", 5, { search: async () => pool, meaning: async () => [] });
    expect(out[0]!.id).toBe("a");
    // x shares a tag with the best hit, so graph expansion lifts it from last.
    expect(out.map((r) => r.id).indexOf("x")).toBeLessThan(4);
    expect(out.map((r) => r.id).indexOf("x")).toBeLessThan(out.map((r) => r.id).indexOf("b"));
  });

  it("lets meaning move a closer entry up, and brings in entries no word matched", async () => {
    const pool = [e("a", "A", ["a"]), e("c", "C", ["c"]), e("d", "D", ["d"]), e("b", "B", ["b"])];
    const without = (await fusedRecall("how to draw a car", "C:/w", 5, { search: async () => pool, meaning: async () => [] })).map((r) => r.id);
    const meaning = async () => [e("b", "B", ["b"]), e("z", "Z: wheels are ellipses in perspective", ["cars"]), e("a", "A", ["a"])];
    const withMeaning = (await fusedRecall("how to draw a car", "C:/w", 5, { search: async () => pool, meaning })).map((r) => r.id);
    expect(without.indexOf("b")).toBe(3);
    expect(withMeaning.indexOf("b")).toBeLessThan(without.indexOf("b"));
    expect(withMeaning).toContain("z");
  });

  it("never waits on a meaning step that fails", async () => {
    const pool = [e("a", "A", ["a"])];
    const out = await fusedRecall("anything at all", "C:/w", 3, { search: async () => pool, meaning: async () => Promise.reject(new Error("offline")) });
    expect(out.map((r) => r.id)).toEqual(["a"]);
  });

  it("lifts code that the best hit calls (graph expansion)", async () => {
    const hits = [
      { path: "shop.ts", name: "applyBonus", kind: "function", start: 1, end: 3 },
      { path: "util.ts", name: "formatDate", kind: "function", start: 1, end: 2 },
      { path: "money.ts", name: "roundPrice", kind: "function", start: 1, end: 2 },
    ];
    const out = await fuseCodeHits("shop bonus", hits, [{ callerName: "applyBonus", callee: "roundPrice" }], 3, { embed: async () => null, read: async () => "" });
    expect(out.map((h) => h.name)).toEqual(["applyBonus", "roundPrice", "formatDate"]);
  });

  it("has correct maths and collision-safe cache keys", () => {
    expect(cosine([1, 0], [1, 0])).toBeCloseTo(1);
    expect(cosine([1, 0], [0, 1])).toBeCloseTo(0);
    const s = rrf([["x", "y"], ["y"]]);
    expect(s.get("y")! > s.get("x")!).toBe(true);
    // Per model and per text: another model never reuses a vector, the same text always does.
    expect(vectorKey("nomic", "hello")).toBe(vectorKey("nomic", "hello"));
    expect(vectorKey("nomic", "hello")).not.toBe(vectorKey("qwen3", "hello"));
    expect(vectorKey("nomic", "hello")).not.toBe(vectorKey("nomic", "hellp"));
  });
});
