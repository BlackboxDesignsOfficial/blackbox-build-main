import { describe, expect, it } from "vitest";
import { BUILTIN_PACKS } from "./builtinPacks";

describe("built-in knowledge packs", () => {
  it("are well formed for the pack importer", () => {
    const ids = new Set<string>();
    for (const p of BUILTIN_PACKS) {
      expect(p.name).toMatch(/^[a-z0-9-]+$/);
      expect(p.entries.length).toBeGreaterThan(40);
      for (const e of p.entries) {
        expect(ids.has(e.id)).toBe(false);
        ids.add(e.id);
        expect(["rule", "pattern", "insight", "lesson", "failure"]).toContain(e.type);
        expect(e.content.length).toBeGreaterThan(40);
        expect(e.content.length).toBeLessThan(600);
        expect(e.tags.length).toBeGreaterThan(0);
        expect(typeof e.metadata.source).toBe("string");
      }
    }
    expect(BUILTIN_PACKS.map((p) => p.name)).toEqual(["web-dev-fundamentals", "responsive-web-design-2025", "html5-drawing"]);
  });

  it("checks JS / HTML rules with Datalog over syntax trees, and only PHP (no parser) with regex", async () => {
    const all = BUILTIN_PACKS.flatMap((p) => p.entries);
    const regex = all.filter((e) => typeof e.metadata.pattern === "string");
    expect(regex.length).toBe(1);
    expect(regex[0]!.metadata.files).toBe("*.php");
    const mysql = new RegExp(String(regex[0]!.metadata.pattern), "i");
    expect(mysql.test("$r = mysql_query($sql);")).toBe(true);
    expect(mysql.test("$r = mysqli_query($db, $sql);")).toBe(false);
    const datalog = all.filter((e) => typeof e.metadata.datalog === "string").map((e) => e.metadata.datalog);
    expect(datalog.sort()).toEqual(["no-document-write", "viewport-zoom"]);
    const { default: rules } = await import("./prolog/rules.pl?raw");
    for (const id of datalog) expect(rules).toContain(`"${id}"`);
  });

  it("covers the drawing subjects the user asked for", () => {
    const draw = BUILTIN_PACKS.find((p) => p.name === "html5-drawing")!;
    const text = draw.entries.map((e) => e.content).join(" ").toLowerCase();
    for (const subject of ["folds", "satin", "facets", "pearls", "chains", "wheelbase", "reflection", "devicepixelratio", "beziercurveto"]) {
      expect(text).toContain(subject);
    }
  });
});
