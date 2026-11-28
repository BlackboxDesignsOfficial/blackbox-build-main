import { describe, expect, it } from "vitest";
import { confidenceLine, matchReasons, planConfidenceOf, planTerms, scoreMargin, scorePlan, targetMatch } from "./planConfidence";
import { prologConfidence, renderPrologPlan } from "./prologPlanner";
import { protocolSection } from "./neuroProtocol";
import { ledgerFor } from "./contextPack";

describe("plan confidence", () => {
  it("scores the evidence on the Rust planner's scale", () => {
    expect(scorePlan({ matched: 1, margin: 0.6, targets: 2, prior: true })).toMatchObject({ score: 0.95, level: "high" });
    expect(scorePlan({ matched: 0.5, margin: 0.2, targets: 3 }).level).toBe("medium");
    expect(scorePlan({ matched: 0.3, margin: 0.05, targets: 6, failedBefore: true, concerns: 1 }).level).toBe("low");
    expect(scorePlan({ matched: 1, margin: 0.6, targets: 2, investigate: true }).level).toBe("low");
    expect(scorePlan({ matched: 1, margin: 0.6, targets: 2, duplicates: true, broken: true }).score).toBeLessThan(0.8);
  });

  it("writes and reads the Confidence line", () => {
    const line = confidenceLine({ score: 0.84, level: "high", reasons: ["applyBonus is named in the task"] });
    expect(line).toBe("Confidence: high 0.84 · start at the first target (applyBonus is named in the task)");
    expect(planConfidenceOf(`=== PLAN ===\n${line}\nEdit…`)).toBe("high");
    expect(planConfidenceOf("=== PLAN ===\nConfidence: low 0.30 · a hint only: locate the code first")).toBe("low");
    expect(planConfidenceOf("=== PLAN ===\nWhere: a.ts:1-9 run")).toBeNull();
    expect(planConfidenceOf(null)).toBeNull();
  });

  it("measures how well a target fits the task", () => {
    expect(targetMatch("fix applyBonus rounding", "applyBonus")).toBe(1);
    expect(targetMatch("round the shop bonus", "applyShopBonus", { body: "return Math.round(total * bonus)" })).toBeGreaterThan(0.6);
    expect(targetMatch("round the shop bonus", "renderFooter", { body: "return <footer/>" })).toBe(0);
    expect(targetMatch("round the shop bonus totals", "x", { matched: ["round", "bonus"] })).toBeCloseTo(0.5);
    expect(planTerms("Fix the code please, then update the cart totals")).toEqual(["cart", "totals"]);
    expect(scoreMargin([10, 4])).toBeCloseTo(0.6);
    expect(scoreMargin([10])).toBeNull();
    expect(matchReasons("fix applyBonus", "applyBonus", 1, [10, 9.5, 9.2, 3])).toEqual(["applyBonus is named in the task", "3 candidates score alike"]);
  });

  it("the logic plan carries it, and a weak plan turns the turn into a search first", () => {
    const plan = { steps: [{ action: "edit", file: "src/shop.ts", name: "applyBonus", line: 12, end: 30 }], callers: [], duplicates: [], prior: ["src/shop.ts"] };
    const strong = prologConfidence("fix applyBonus rounding in the shop", plan, [
      { path: "src/shop.ts", name: "applyBonus", score: 9, matched: ["bonus", "shop"] },
      { path: "src/ui.ts", name: "render", score: 3, matched: ["shop"] },
    ]);
    expect(strong.level).toBe("high");
    const text = renderPrologPlan(plan, strong)!;
    expect(text.split("\n")[1]).toMatch(/^Confidence: high 0\.\d\d · start at the first target \(applyBonus is named in the task; clear best candidate; a similar solved task changed src\/shop\.ts\)$/);

    const weak = prologConfidence("make the thing nicer", { ...plan, prior: [], steps: [plan.steps[0]!, ...Array.from({ length: 6 }, (_, i) => ({ ...plan.steps[0]!, name: `f${i}` }))] }, [
      { path: "src/shop.ts", name: "applyBonus", score: 5, matched: [] },
      { path: "src/ui.ts", name: "render", score: 4.9, matched: [] },
    ]);
    expect(weak.level).toBe("low");
    const ledger = ledgerFor("plan-confidence-test");
    const first = protocolSection(ledger, { task: "make the thing nicer", targetsKnown: false, planConfidence: "low" });
    expect(first).toContain("The PLAN is only a hint: locate the code first.");
    expect(first).toContain("Confidence line says how far to trust it");
    const later = protocolSection(ledger, { task: "make the thing nicer", targetsKnown: true, planConfidence: "medium" });
    expect(later).toContain("Read the PLAN's first target before editing.");
  });

  it("counts meaning: a target found by meaning alone, and words and meaning agreeing", () => {
    const meant = (name: string, z: number, strength: number) => ({ path: "src/session.ts", name, kind: "function", start: 12, end: 40, similarity: 0.6, z, strength });
    const grounding = { model: "m", embedded: 9, total: 9, clauses: [{ id: 0, text: "bring the tabs back after a crash", grounded: [meant("restoreWorkspace", 5.2, 0.95), meant("loadSession", 3.4, 0.6)] }] };
    const plan = { steps: [{ action: "edit", file: "src/session.ts", name: "restoreWorkspace", line: 12, end: 40, via: "meaning", sim: 95 }], callers: [], duplicates: [] };
    // No word of the request is in the code, yet the plan is not a mere hint.
    const byMeaning = prologConfidence("bring the tabs back after a crash", plan, [{ path: "src/ui.ts", name: "renderTabs", score: 4, matched: ["tabs"] }], grounding);
    expect(byMeaning.level).not.toBe("low");
    expect(byMeaning.reasons[0]).toBe("restoreWorkspace matches the request by meaning (0.95)");
    const wordsOnly = prologConfidence("bring the tabs back after a crash", plan, [{ path: "src/ui.ts", name: "renderTabs", score: 4, matched: ["tabs"] }]);
    expect(wordsOnly.level).toBe("low");
    // Both point at the same target: agreement adds to the score.
    const found = [{ path: "src/session.ts", name: "restoreWorkspace", score: 6, matched: ["tabs"] }, { path: "src/ui.ts", name: "renderTabs", score: 5, matched: ["tabs"] }];
    const agree = prologConfidence("bring the tabs back after a crash", plan, found, grounding);
    expect(agree.reasons[0]).toBe("words and meaning agree on restoreWorkspace");
    expect(agree.score).toBeGreaterThan(prologConfidence("bring the tabs back after a crash", plan, found).score);
    expect(scorePlan({ matched: 0.4, margin: 0.2, targets: 2, agree: true }).score).toBeCloseTo(scorePlan({ matched: 0.4, margin: 0.2, targets: 2 }).score + 0.06, 5);
  });
});
