import { describe, expect, it } from "vitest";
import { isMarkupPath, lintMarkup, lintMarkupReport, markupVerifyIssues } from "./markupLint";

const GOOD = `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Desk</title>
  <style>body { margin: 0; }</style>
</head>
<body>
  <main id="desk">
    <img src="logo.png" alt="Blackbox">
    <button type="button">Start</button>
  </main>
  <script>function boot() { return 1; }</script>
</body>
</html>
`;

const BROKEN = `<!DOCTYPE html>
<html lang="en">
<head><meta charset="utf-8"><title>Desk</title></head>
<body>
  <div id="win">
    <section id="win">
      <p>Window</p>
  </div>
  <script>function boot() { return 1; </script>
</body>
</html>
`;

describe("markup lint (atom-html5's linter, vendored)", () => {
  it("knows which files it checks", () => {
    expect(isMarkupPath("os/index.html")).toBe(true);
    expect(isMarkupPath("os/theme.css")).toBe(true);
    expect(isMarkupPath("os/kernel.js")).toBe(false);
    expect(lintMarkup("os/kernel.js", "x")).toEqual([]);
  });

  it("passes a clean page", () => {
    const errors = lintMarkup("index.html", GOOD).filter((f) => f.severity === "error");
    expect(errors).toEqual([]);
    expect(markupVerifyIssues("index.html", GOOD)).toEqual([]);
    expect(lintMarkupReport("index.html", GOOD)).toMatch(/^PASS/);
  });

  it("fails an unclosed tag, a duplicate id and a broken inline script, with lines", () => {
    const findings = lintMarkup("index.html", BROKEN);
    const errors = findings.filter((f) => f.severity === "error");
    expect(errors.length).toBeGreaterThanOrEqual(2);
    expect(findings.some((f) => /id/i.test(f.message) && /win/.test(`${f.message} ${f.found ?? ""}`))).toBe(true);
    const issues = markupVerifyIssues("index.html", BROKEN);
    expect(issues.length).toBeGreaterThan(0);
    expect(issues.every((i) => i.message.startsWith("markup: ") && i.check === "rule")).toBe(true);
    expect(issues.some((i) => (i.line ?? 0) > 1)).toBe(true);
    expect(lintMarkupReport("index.html", BROKEN)).toMatch(/^FAIL/);
  });

  it("checks a stylesheet's braces", () => {
    const issues = markupVerifyIssues("theme.css", "body { margin: 0;\n.a { color: red; }\n");
    expect(issues.length).toBeGreaterThan(0);
    expect(markupVerifyIssues("theme.css", "body { margin: 0; }\n")).toEqual([]);
  });

  it("applies the bundled html5-css3 pack in the editor (rule findings carry their source)", () => {
    const page = GOOD.replace("<body>", "<body>\n  <font color=\"red\">old</font>\n  <center>x</center>");
    const fromPack = lintMarkup("index.html", page).filter((f) => f.source === "html5-css3 pack");
    expect(fromPack.length).toBeGreaterThan(0);
    // ...but the turn-end verify leaves pack rules to the rule check (no double reports).
    expect(markupVerifyIssues("index.html", page).every((i) => !String(i.ruleId).startsWith("html5-css3"))).toBe(true);
  });
});
