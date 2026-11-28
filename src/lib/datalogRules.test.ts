import { describe, expect, it } from "vitest";
import { extractFacts } from "./astFacts";
import { factsToProlog } from "./datalogRules";

describe("AST facts (Lezer) for the Datalog rule layer", () => {
  it("extracts calls, definitions and imports from JavaScript", () => {
    const f = extractFacts("app.js", "import x from './x.js';\nfunction boot() {\n  document.write('<p>');\n  console.log(1);\n}\nclass Shop {}\n")!;
    expect(f.calls).toContainEqual([3, "document.write"]);
    expect(f.calls).toContainEqual([4, "console.log"]);
    expect(f.defs).toContainEqual(["function", "boot", 2]);
    expect(f.defs).toContainEqual(["class", "Shop", 6]);
    expect(f.imports).toContain("./x.js");
  });

  it("reads HTML elements, attributes and inline scripts", () => {
    const page = '<!DOCTYPE html>\n<html><head>\n<meta name="viewport" content="width=device-width, user-scalable=no">\n</head><body><script>\ndocument.write("x");\n</script></body></html>';
    const f = extractFacts("page.html", page)!;
    expect(f.elements.find((e) => e.tag === "meta")).toMatchObject({ line: 3, attrs: { name: "viewport", content: "width=device-width, user-scalable=no" } });
    expect(f.calls).toContainEqual([5, "document.write"]);
  });

  it("reads CSS declarations and Python calls", () => {
    expect(extractFacts("s.css", "body {\n  color: red;\n}")!.css).toContainEqual([2, "color", "red"]);
    const py = extractFacts("m.py", "import os\ndef run():\n    os.system('x')\n")!;
    expect(py.calls).toContainEqual([3, "os.system"]);
    expect(py.defs).toContainEqual(["function", "run", 2]);
    expect(py.imports).toContain("os");
    expect(extractFacts("x.php", "<?php mysql_query($q);")).toBeNull();
  });

  it("writes facts grouped by predicate", () => {
    const f = extractFacts("page.html", '<meta name="viewport" content="a">\n<meta name="x" content="b">')!;
    const text = factsToProlog("page.html", f);
    const preds = text.trim().split("\n").map((l) => l.slice(0, l.indexOf("(")));
    expect(preds).toEqual(["ast_element", "ast_element", "ast_attr", "ast_attr", "ast_attr", "ast_attr"]);
  });
});
