import { describe, expect, it } from "vitest";
import {
  bracketShape,
  checkSyntax,
  enforceableRule,
  failureSentence,
  globToRegExp,
  languageFor,
  renderVerifyNote,
  ruleAppliesToPath,
  verifyFileText,
  type EnforceableRule,
} from "./neuroVerify";

describe("neuro verify: syntax", () => {
  it("maps extensions to lexers", () => {
    expect(languageFor("src/App.tsx")).toBe("js");
    expect(languageFor("src-tauri/src/lib.rs")).toBe("rust");
    expect(languageFor("tsconfig.json")).toBe("json");
    expect(languageFor("README.md")).toBe("prose");
    expect(languageFor("Makefile")).toBe("none");
  });

  it("accepts TSX with apostrophes in JSX text, nested templates and regex literals", () => {
    const tsx = [
      "export function Card({ items }: { items: string[] }) {",
      "  const re = /[(\\[{]/g;",
      "  const html = `${items.map((x) => `<li>${x}</li>`).join(\"\")}`;",
      "  return (",
      "    <div className={`a ${re.test(html) ? \"b\" : \"c\"}`}>",
      "      <p>Don't panic, it's fine (really)</p>",
      "      <Foo bar={items} />",
      "    </div>",
      "  );",
      "}",
    ].join("\n");
    expect(checkSyntax("Card.tsx", tsx)).toMatchObject({ ok: true, checked: "bracket balance" });
  });

  it("reads a regex literal right after an arrow", () => {
    const ts = "const ok = lines.every((l) => /^file:\\/\\//i.test(l));\nconst b = (x) => /\\(/.test(x);\n";
    expect(checkSyntax("a.ts", ts).ok).toBe(true);
  });

  it("reports an unclosed brace at the line that opened it", () => {
    const js = ["function a() {", "  if (x) {", "    return 1;", "}", ""].join("\n");
    const verdict = checkSyntax("a.js", js);
    expect(verdict.ok).toBe(false);
    expect(verdict.issue?.line).toBe(1);
    expect(verdict.issue?.message).toMatch(/^Unclosed "\{"/);
  });

  it("reports a mismatched bracket", () => {
    const verdict = checkSyntax("a.ts", "const x = [1, 2);\n");
    expect(verdict.ok).toBe(false);
    expect(verdict.issue?.message).toMatch(/Mismatched bracket/);
  });

  it("reads Rust lifetimes, char literals and raw strings", () => {
    const rs = [
      "pub struct Doc<'a> { name: &'a str }",
      "fn f<'a>(x: &'a str) -> char { let c = '{'; let q = '\\''; 'outer: loop { break 'outer; } c }",
      'const P: &str = r"C:\\Users\\x\\";',
      'const J: &str = r#"{"a": ")"}"#;',
      "/* nested /* comment ( */ still comment [ */",
      "fn g() -> impl Fn() + Send + 'static { || {} }",
    ].join("\n");
    expect(checkSyntax("doc.rs", rs)).toMatchObject({ ok: true });
  });

  it("reads Python triple quotes and comments", () => {
    const py = ['def f():', '    """doc ( with [ brackets"""', "    # comment ) here", "    return {'a': (1, 2)}", ""].join("\n");
    expect(checkSyntax("f.py", py).ok).toBe(true);
    expect(checkSyntax("f.py", "x = (1,\n").ok).toBe(false);
  });

  it("reads Lua long strings and comments", () => {
    const lua = ["--[[ block ( ]]", "local s = [==[ ) ]==]", "local t = { a = (1) } -- )", ""].join("\n");
    expect(checkSyntax("x.lua", lua).ok).toBe(true);
  });

  it("parses JSON, tolerating JSONC comments and trailing commas", () => {
    expect(checkSyntax("tsconfig.json", '{\n  // c\n  "a": [1, 2,],\n}\n').ok).toBe(true);
    const bad = checkSyntax("package.json", '{\n  "a": 1\n  "b": 2\n}\n');
    expect(bad.ok).toBe(false);
    expect(bad.issue?.line).toBe(3);
  });

  it("checks only script blocks in HTML", () => {
    const html = "<p>a ( b</p>\n<script>\nfunction x() {\n</script>\n";
    const verdict = checkSyntax("index.html", html);
    expect(verdict.ok).toBe(false);
    expect(verdict.issue?.line).toBe(3);
    expect(checkSyntax("index.html", "<p>a ( b</p>").ok).toBe(true);
  });

  it("does not check prose", () => {
    expect(checkSyntax("notes.md", "see (below").ok).toBe(true);
  });
});

describe("neuro verify: attribution", () => {
  const broken = ["function a() {", "  return 1;", ""].join("\n");

  it("blames an edit that changed the bracket shape", () => {
    const verdict = verifyFileText({
      path: "a.ts",
      text: broken,
      edits: [{ before: "  return 1;\n}", after: "  return 1;" }],
    });
    expect(verdict.issues).toHaveLength(1);
    expect(verdict.preexisting).toHaveLength(0);
  });

  it("does not blame a shape-neutral edit for an already broken file", () => {
    const verdict = verifyFileText({
      path: "a.ts",
      text: broken,
      edits: [{ before: "return 1;", after: "return 2;" }],
    });
    expect(verdict.issues).toHaveLength(0);
    expect(verdict.preexisting).toHaveLength(1);
  });

  it("blames a whole-file write", () => {
    const verdict = verifyFileText({ path: "a.ts", text: broken, edits: [{ before: null, after: broken }] });
    expect(verdict.issues).toHaveLength(1);
  });

  it("compares shapes, not text", () => {
    expect(bracketShape("f(a, [b])", "x.ts")).toBe(bracketShape("g([c], d)", "x.ts"));
    expect(bracketShape("f(a", "x.ts")).not.toBe(bracketShape("f(a)", "x.ts"));
  });
});

describe("neuro verify: rules", () => {
  const rule: EnforceableRule = {
    id: "r1",
    content: "Use try_update, not fetch_update",
    pattern: "/fetch_update/",
    polarity: "absent",
    files: "*.rs",
  };

  it("builds an enforceable rule only from a rule with a usable pattern", () => {
    expect(
      enforceableRule({ id: "x", type: "rule", content: "c", metadata: { pattern: "foo", files: "src/**/*.ts" } }),
    ).toMatchObject({ polarity: "absent", files: "src/**/*.ts" });
    expect(enforceableRule({ id: "x", type: "insight", content: "c", metadata: { pattern: "foo" } })).toBeNull();
    expect(enforceableRule({ id: "x", type: "rule", content: "c", metadata: {} })).toBeNull();
    expect(enforceableRule({ id: "x", type: "rule", content: "c", metadata: { pattern: "(" } })).toBeNull();
  });

  it("matches globs by basename or by path", () => {
    expect(globToRegExp("*.rs").test("ws.rs")).toBe(true);
    expect(ruleAppliesToPath(rule, "src-tauri/src/mirror/ws.rs")).toBe(true);
    expect(ruleAppliesToPath(rule, "src/ws.ts")).toBe(false);
    expect(ruleAppliesToPath({ ...rule, files: "src/**/*.{ts,tsx}" }, "src/lib/a.tsx")).toBe(true);
    expect(ruleAppliesToPath({ ...rule, files: "src/**/*.{ts,tsx}" }, "other/a.tsx")).toBe(false);
  });

  it("flags a forbidden pattern the edit introduced, with its line", () => {
    const text = "fn a() {}\nfn b() { x.fetch_update(1); }\n";
    const verdict = verifyFileText({
      path: "src-tauri/src/mirror/ws.rs",
      text,
      edits: [{ before: "x.try_update(1)", after: "x.fetch_update(1)" }],
      rules: [rule],
    });
    expect(verdict.issues).toEqual([
      expect.objectContaining({ check: "rule", line: 2, ruleId: "r1" }),
    ]);
    const note = renderVerifyNote([verdict]);
    expect(note).toContain("ws.rs:2");
    expect(note).toContain("breaks rule");
  });

  it("leaves an old violation the edit did not touch as pre-existing", () => {
    const verdict = verifyFileText({
      path: "ws.rs",
      text: "fn b() { x.fetch_update(1); }\n",
      edits: [{ before: "fn a() {}", after: "fn a() { }" }],
      rules: [rule],
    });
    expect(verdict.issues).toHaveLength(0);
    expect(verdict.preexisting).toHaveLength(1);
  });

  it("writes a failure sentence without line numbers so repeats confirm", () => {
    const issue = { check: "parse" as const, line: 120, message: 'Unclosed "{" opened here — 1 bracket(s) never closed.' };
    const a = failureSentence("src/a.ts", issue);
    expect(a).toBe(failureSentence("src/a.ts", { ...issue, line: 9 }));
    expect(a).toContain('unclosed "{"');
    expect(renderVerifyNote([])).toBeNull();
  });
});
