//! Problem matchers: compiler / linter / test output → file:line problems,
//! the way VS Code tasks turn output into the Problems panel
//! (`tasks/common/problemMatcher.ts` and the matchers extensions contribute:
//! `$tsc`, `$eslint-stylish`, `$eslint-compact`, `$msCompile`, `$gcc`, `$go`,
//! plus `$rustc` and a Python / Node traceback matcher).
//!
//! Single-line patterns map capture groups to fields; multi-line patterns
//! (rustc's `-->` line, eslint-stylish's file header + `loop` rows, Python
//! tracebacks) carry state between lines. Pure: text in, problems out.

use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    /// Path as printed (resolve with [`resolve_path`]).
    pub file: String,
    pub line: usize,
    #[serde(default)]
    pub column: Option<usize>,
    /// `error` | `warning` | `info`
    pub severity: String,
    #[serde(default)]
    pub code: Option<String>,
    pub message: String,
    /// Which matcher found it (`tsc`, `rustc`, …).
    pub source: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matcher {
    Tsc,
    Rustc,
    EslintStylish,
    EslintCompact,
    MsCompile,
    Gcc,
    Go,
    Python,
    Node,
}

impl Matcher {
    /// `$tsc`, `tsc`, `$eslint-stylish`, … (tasks.json `problemMatcher` values).
    pub fn parse(name: &str) -> Option<Matcher> {
        let n = name.trim().trim_start_matches('$').to_lowercase();
        Some(match n.as_str() {
            "tsc" | "tsc-watch" | "tsgo-watch" | "typescript" => Matcher::Tsc,
            "rustc" | "rust" | "cargo" => Matcher::Rustc,
            "eslint-stylish" | "eslint" => Matcher::EslintStylish,
            "eslint-compact" => Matcher::EslintCompact,
            "mscompile" | "msbuild" | "csc" | "dotnet" => Matcher::MsCompile,
            "gcc" | "clang" | "cpp" | "nvcc" => Matcher::Gcc,
            "go" => Matcher::Go,
            "python" | "pytest" => Matcher::Python,
            "node" | "nodejs" => Matcher::Node,
            _ => return None,
        })
    }

    pub fn all_safe() -> &'static [Matcher] {
        // `go`'s pattern (file:line: msg) is too generic to run blind.
        &[
            Matcher::Tsc,
            Matcher::Rustc,
            Matcher::EslintStylish,
            Matcher::EslintCompact,
            Matcher::MsCompile,
            Matcher::Gcc,
            Matcher::Python,
            Matcher::Node,
        ]
    }
}

/// Matchers for a command line when the task does not name one.
pub fn matchers_for_command(command: &str) -> Vec<Matcher> {
    let c = command.to_lowercase();
    let mut out = Vec::new();
    let has = |w: &str| {
        c.split(|ch: char| !ch.is_alphanumeric() && ch != '-' && ch != '_')
            .any(|t| t == w)
    };
    if has("tsc")
        || has("vue-tsc")
        || has("typecheck")
        || has("tsgo")
        || c.contains("vite build")
        || has("tauri")
    {
        out.push(Matcher::Tsc);
    }
    if has("cargo") || has("rustc") || has("tauri") {
        out.push(Matcher::Rustc);
    }
    if has("eslint") || has("lint") {
        out.push(Matcher::EslintStylish);
        out.push(Matcher::EslintCompact);
    }
    if has("dotnet") || has("msbuild") || has("csc") || has("cl") || has("tauri") {
        out.push(Matcher::MsCompile);
    }
    if has("gcc")
        || c.contains("g++")
        || has("clang")
        || has("make")
        || has("cmake")
        || has("ninja")
        || has("cc")
    {
        out.push(Matcher::Gcc);
    }
    if has("go") {
        out.push(Matcher::Go);
    }
    if has("python") || has("python3") || has("py") || has("pytest") || has("uv") || has("poetry") {
        out.push(Matcher::Python);
    }
    if has("node")
        || has("npm")
        || has("pnpm")
        || has("yarn")
        || has("bun")
        || has("npx")
        || has("vitest")
        || has("jest")
    {
        out.push(Matcher::Node);
        if !out.contains(&Matcher::Tsc) {
            out.push(Matcher::Tsc);
        }
    }
    if out.is_empty() {
        out.extend_from_slice(Matcher::all_safe());
    }
    out
}

struct Patterns {
    tsc: Regex,
    rustc_head: Regex,
    rustc_at: Regex,
    eslint_file: Regex,
    eslint_row: Regex,
    eslint_compact: Regex,
    ms: Regex,
    gcc: Regex,
    go: Regex,
    py_frame: Regex,
    py_error: Regex,
    pytest_short: Regex,
    node_at: Regex,
    node_error: Regex,
}

fn pats() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| Patterns {
        // VS Code `$tsc` (typescript-language-features problemPatterns)
        tsc: Regex::new(r"^([^\s].*?)[\(:](\d+)[,:](\d+)(?:\):\s+|\s+-\s+)(error|warning|info)\s+TS(\d+)\s*:\s*(.*)$").unwrap(),
        // rust-analyzer's `$rustc`: header line, then `--> file:line:col`
        rustc_head: Regex::new(r"^(warning|warn|error)(?:\[(\w+)\])?: (.*)$").unwrap(),
        rustc_at: Regex::new(r"^\s*-->\s+(.*?):(\d+):(\d+)\s*$").unwrap(),
        // `$eslint-stylish`: a file line, then indented `line:col severity message rule`
        eslint_file: Regex::new(r"^((?:[a-zA-Z]:)?[./\\]*[^\s:]+\.\w+)$").unwrap(),
        eslint_row: Regex::new(r"^\s+(\d+):(\d+)\s+(error|warning|info)\s+(.+?)(?:\s\s+(\S+))?\s*$").unwrap(),
        eslint_compact: Regex::new(r"^(.+):\sline\s(\d+),\scol\s(\d+),\s(Error|Warning|Info)\s-\s(.+)\s\((.+)\)$").unwrap(),
        // `$msCompile`
        ms: Regex::new(r"^\s*(?:\s*\d+>)?(\S.*?)(?:\((\d+|\d+,\d+|\d+,\d+,\d+,\d+)\))?\s*:\s+(?:(\S+)\s+)?((?:fatal +)?error|warning|info)\s+(\w+\d+)?\s*:\s*(.*)$").unwrap(),
        // `$gcc`
        gcc: Regex::new(r"^(.*?):(\d+):(\d*):?\s+(?:fatal\s+)?(warning|error|note):\s+(.*)$").unwrap(),
        // `$go`
        go: Regex::new(r"^([^:]*: )?((?:.:)?[^:]*):(\d+)(?::(\d+))?: (.*)$").unwrap(),
        py_frame: Regex::new(r#"^\s*File "(.+)", line (\d+)"#).unwrap(),
        py_error: Regex::new(r"^(\w+(?:Error|Exception|Warning|Exit|Interrupt))(?::\s*(.*))?$").unwrap(),
        pytest_short: Regex::new(r"^(?:FAILED|ERROR)\s+([^\s:]+\.py)::(\S+)\s+-\s+(.*)$").unwrap(),
        node_at: Regex::new(r"^(?:\s+at .*?\(?)((?:[A-Za-z]:)?[^\s:()]+\.(?:m?[jt]sx?|cjs|cts|mts|vue|svelte)):(\d+):(\d+)\)?\s*$").unwrap(),
        node_error: Regex::new(r"^(?:Uncaught\s+)?(\w*Error|Error)(?: \[[\w_]+\])?: (.*)$").unwrap(),
    })
}

fn sev(raw: &str) -> String {
    let l = raw.trim().to_lowercase();
    if l.contains("error") || l == "e" || l.contains("fatal") {
        "error".into()
    } else if l.starts_with("warn") || l == "w" {
        "warning".into()
    } else {
        "info".into()
    }
}

fn num(s: Option<regex::Match<'_>>) -> Option<usize> {
    s.and_then(|m| m.as_str().parse().ok())
}

fn looks_like_path(p: &str) -> bool {
    let p = p.trim();
    !p.is_empty()
        && p.len() < 400
        && !p.contains("://")
        && p.contains('.')
        && !p.starts_with("at ")
        && !p
            .chars()
            .any(|c| c == '<' || c == '>' || c == '|' || c == '"' || c == '*')
}

/// Run the given matchers over `text` (ANSI already stripped). Problems are
/// de-duplicated and capped.
pub fn run(text: &str, matchers: &[Matcher], cap: usize) -> Vec<Problem> {
    let p = pats();
    let mut out: Vec<Problem> = Vec::new();
    let mut seen: HashSet<(String, usize, String)> = HashSet::new();
    let mut push = |out: &mut Vec<Problem>, prob: Problem| {
        let key = (
            prob.file.to_lowercase(),
            prob.line,
            prob.message.chars().take(120).collect::<String>(),
        );
        if seen.insert(key) {
            out.push(prob);
        }
    };
    let lines: Vec<&str> = text.lines().collect();
    let on = |m: Matcher| matchers.contains(&m);

    // rustc state: pending header waiting for its --> line
    let mut rust_pending: Option<(String, Option<String>, String)> = None;
    // eslint-stylish state: current file header
    let mut eslint_file: Option<String> = None;
    // python state: last frame seen in a traceback
    let mut py_frame: Option<(String, usize)> = None;
    // node state: error message waiting for its first stack frame
    let mut node_pending: Option<(String, String)> = None;

    for (i, raw) in lines.iter().enumerate() {
        if out.len() >= cap {
            break;
        }
        let line = raw.trim_end_matches('\r');

        if on(Matcher::Tsc) {
            if let Some(c) = p.tsc.captures(line) {
                if looks_like_path(&c[1]) {
                    push(
                        &mut out,
                        Problem {
                            file: c[1].trim().to_string(),
                            line: num(c.get(2)).unwrap_or(1),
                            column: num(c.get(3)),
                            severity: sev(&c[4]),
                            code: Some(format!("TS{}", &c[5])),
                            message: c[6].trim().to_string(),
                            source: "tsc".into(),
                        },
                    );
                    continue;
                }
            }
        }

        if on(Matcher::Rustc) {
            if let Some(c) = p.rustc_head.captures(line) {
                let message = c[3].trim().to_string();
                // summary lines ("could not compile", "aborting", counts) are not problems
                let summary = message.starts_with("could not compile")
                    || message.starts_with("aborting due to")
                    || message.contains("warning emitted")
                    || message.contains("warnings emitted")
                    || message.starts_with("build failed");
                rust_pending = if summary {
                    None
                } else {
                    Some((
                        sev(&c[1]),
                        c.get(2).map(|m| m.as_str().to_string()),
                        message,
                    ))
                };
                continue;
            }
            if let Some((severity, code, message)) = rust_pending.clone() {
                if let Some(c) = p.rustc_at.captures(line) {
                    push(
                        &mut out,
                        Problem {
                            file: c[1].trim().to_string(),
                            line: num(c.get(2)).unwrap_or(1),
                            column: num(c.get(3)),
                            severity,
                            code,
                            message,
                            source: "rustc".into(),
                        },
                    );
                    rust_pending = None;
                    continue;
                }
                if line.trim().is_empty() {
                    rust_pending = None;
                }
            }
        }

        if on(Matcher::EslintCompact) {
            if let Some(c) = p.eslint_compact.captures(line) {
                push(
                    &mut out,
                    Problem {
                        file: c[1].trim().to_string(),
                        line: num(c.get(2)).unwrap_or(1),
                        column: num(c.get(3)),
                        severity: sev(&c[4]),
                        code: Some(c[6].to_string()),
                        message: c[5].trim().to_string(),
                        source: "eslint".into(),
                    },
                );
                continue;
            }
        }

        if on(Matcher::EslintStylish) {
            if let Some(c) = p.eslint_row.captures(line) {
                if let Some(file) = eslint_file.clone() {
                    push(
                        &mut out,
                        Problem {
                            file,
                            line: num(c.get(1)).unwrap_or(1),
                            column: num(c.get(2)),
                            severity: sev(&c[3]),
                            code: c.get(5).map(|m| m.as_str().to_string()),
                            message: c[4].trim().to_string(),
                            source: "eslint".into(),
                        },
                    );
                    continue;
                }
            }
            if !line.starts_with(char::is_whitespace) {
                eslint_file = p
                    .eslint_file
                    .captures(line.trim())
                    .map(|c| c[1].to_string())
                    .filter(|f| {
                        looks_like_path(f)
                            && lines.get(i + 1).is_some_and(|n| p.eslint_row.is_match(n))
                    });
            }
        }

        if on(Matcher::MsCompile) {
            if let Some(c) = p.ms.captures(line) {
                if looks_like_path(&c[1]) {
                    let loc = c.get(2).map(|m| m.as_str()).unwrap_or("1");
                    let mut parts = loc.split(',').filter_map(|x| x.parse::<usize>().ok());
                    let ln = parts.next().unwrap_or(1);
                    let col = parts.next();
                    push(
                        &mut out,
                        Problem {
                            file: c[1].trim().to_string(),
                            line: ln,
                            column: col,
                            severity: sev(&c[4]),
                            code: c.get(5).map(|m| m.as_str().to_string()),
                            message: c[6].trim().to_string(),
                            source: "msCompile".into(),
                        },
                    );
                    continue;
                }
            }
        }

        if on(Matcher::Gcc) {
            if let Some(c) = p.gcc.captures(line) {
                if looks_like_path(&c[1]) && &c[4] != "note" {
                    push(
                        &mut out,
                        Problem {
                            file: c[1].trim().to_string(),
                            line: num(c.get(2)).unwrap_or(1),
                            column: num(c.get(3)),
                            severity: sev(&c[4]),
                            code: None,
                            message: c[5].trim().to_string(),
                            source: "gcc".into(),
                        },
                    );
                    continue;
                }
            }
        }

        if on(Matcher::Go) {
            if let Some(c) = p.go.captures(line) {
                let file = c[2].trim();
                if looks_like_path(file) && file.ends_with(".go") {
                    push(
                        &mut out,
                        Problem {
                            file: file.to_string(),
                            line: num(c.get(3)).unwrap_or(1),
                            column: num(c.get(4)),
                            severity: "error".into(),
                            code: None,
                            message: c[5].trim().to_string(),
                            source: "go".into(),
                        },
                    );
                    continue;
                }
            }
        }

        if on(Matcher::Python) {
            if let Some(c) = p.pytest_short.captures(line) {
                push(
                    &mut out,
                    Problem {
                        file: c[1].to_string(),
                        line: 1,
                        column: None,
                        severity: "error".into(),
                        code: Some(c[2].to_string()),
                        message: c[3].trim().to_string(),
                        source: "pytest".into(),
                    },
                );
                continue;
            }
            if let Some(c) = p.py_frame.captures(line) {
                let file = c[1].to_string();
                // frames inside the interpreter / site-packages are not the user's code
                let lower = file.to_lowercase().replace('\\', "/");
                if !lower.contains("site-packages")
                    && !lower.contains("/lib/python")
                    && !lower.starts_with('<')
                {
                    py_frame = Some((file, num(c.get(2)).unwrap_or(1)));
                }
                continue;
            }
            if let Some((file, ln)) = py_frame.clone() {
                if let Some(c) = p.py_error.captures(line.trim()) {
                    push(
                        &mut out,
                        Problem {
                            file,
                            line: ln,
                            column: None,
                            severity: if c[1].ends_with("Warning") {
                                "warning".into()
                            } else {
                                "error".into()
                            },
                            code: Some(c[1].to_string()),
                            message: c
                                .get(2)
                                .map(|m| m.as_str().trim().to_string())
                                .filter(|m| !m.is_empty())
                                .unwrap_or_else(|| c[1].to_string()),
                            source: "python".into(),
                        },
                    );
                    py_frame = None;
                    continue;
                }
            }
        }

        if on(Matcher::Node) {
            if let Some(c) = p.node_error.captures(line.trim()) {
                node_pending = Some((c[1].to_string(), c[2].trim().to_string()));
                continue;
            }
            if let Some((kind, message)) = node_pending.clone() {
                if let Some(c) = p.node_at.captures(line) {
                    let file = c[1].to_string();
                    let lower = file.to_lowercase();
                    if lower.contains("node_modules")
                        || lower.starts_with("node:")
                        || lower.contains("internal/")
                    {
                        continue;
                    }
                    push(
                        &mut out,
                        Problem {
                            file,
                            line: num(c.get(2)).unwrap_or(1),
                            column: num(c.get(3)),
                            severity: "error".into(),
                            code: Some(kind),
                            message,
                            source: "node".into(),
                        },
                    );
                    node_pending = None;
                    continue;
                }
                if !line.trim_start().starts_with("at ") && !line.trim().is_empty() {
                    node_pending = None;
                }
            }
        }
    }
    out
}

/// Workspace-relative display path for a matched file (`cwd` = where the
/// command ran, `root` = workspace). Absolute paths outside the workspace are
/// kept absolute.
pub fn resolve_path(
    file: &str,
    cwd: &std::path::Path,
    root: &std::path::Path,
) -> (std::path::PathBuf, String) {
    let cleaned = file.trim().trim_start_matches("./").replace('\\', "/");
    let p = std::path::PathBuf::from(&cleaned);
    let abs = if p.is_absolute() || cleaned.chars().nth(1) == Some(':') {
        p
    } else {
        cwd.join(&cleaned)
    };
    let abs_s = abs.to_string_lossy().replace('\\', "/");
    let root_s = root
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string();
    let rel = if abs_s
        .to_lowercase()
        .starts_with(&(root_s.to_lowercase() + "/"))
    {
        abs_s[root_s.len() + 1..].to_string()
    } else {
        abs_s.clone()
    };
    // collapse ./ and ../ for display
    let mut parts: Vec<&str> = Vec::new();
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    let rel = if rel.starts_with('/') {
        format!("/{}", parts.join("/"))
    } else {
        parts.join("/")
    };
    (abs, rel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsc_both_formats() {
        let out = "src/app.ts(12,5): error TS2345: Argument of type 'string' is not assignable.\nsrc/b.tsx:3:1 - error TS1005: ';' expected.\nFound 2 errors.";
        let probs = run(out, &[Matcher::Tsc], 50);
        assert_eq!(probs.len(), 2);
        assert_eq!(probs[0].file, "src/app.ts");
        assert_eq!(probs[0].line, 12);
        assert_eq!(probs[0].column, Some(5));
        assert_eq!(probs[0].code.as_deref(), Some("TS2345"));
        assert_eq!(probs[1].file, "src/b.tsx");
        assert_eq!(probs[1].message, "';' expected.");
    }

    #[test]
    fn rustc_header_and_location() {
        let out = "error[E0308]: mismatched types\n  --> src\\main.rs:10:18\n   |\n10 |     let x: u32 = \"a\";\nwarning: unused variable: `y`\n --> src/lib.rs:4:9\nerror: could not compile `demo` (bin \"demo\") due to 1 previous error\n";
        let probs = run(out, &[Matcher::Rustc], 50);
        assert_eq!(probs.len(), 2, "{probs:?}");
        assert_eq!(probs[0].file, "src\\main.rs");
        assert_eq!(probs[0].code.as_deref(), Some("E0308"));
        assert_eq!(probs[0].severity, "error");
        assert_eq!(probs[1].severity, "warning");
    }

    #[test]
    fn eslint_stylish_loop() {
        let out = "\nC:\\proj\\src\\a.js\n  3:7   error    'x' is assigned a value but never used  no-unused-vars\n  9:1   warning  Unexpected console statement             no-console\n\n✖ 2 problems (1 error, 1 warning)\n";
        let probs = run(out, &[Matcher::EslintStylish], 50);
        assert_eq!(probs.len(), 2, "{probs:?}");
        assert_eq!(probs[0].file, "C:\\proj\\src\\a.js");
        assert_eq!(probs[0].code.as_deref(), Some("no-unused-vars"));
        assert_eq!(probs[1].line, 9);
    }

    #[test]
    fn ms_gcc_go() {
        let ms = "Program.cs(14,13): error CS0103: The name 'foo' does not exist in the current context [C:\\p\\p.csproj]";
        let probs = run(ms, &[Matcher::MsCompile], 10);
        assert_eq!(probs[0].code.as_deref(), Some("CS0103"));
        assert_eq!(probs[0].line, 14);
        let gcc =
            "main.c:5:10: fatal error: stdio.hh: No such file or directory\nmain.c:7:3: note: here";
        let probs = run(gcc, &[Matcher::Gcc], 10);
        assert_eq!(probs.len(), 1);
        assert_eq!(probs[0].severity, "error");
        let go = "./main.go:8:2: undefined: fmt.Printl";
        let probs = run(go, &[Matcher::Go], 10);
        assert_eq!(probs[0].file, "./main.go");
    }

    #[test]
    fn python_traceback_and_pytest() {
        let out = "Traceback (most recent call last):\n  File \"C:\\app\\main.py\", line 3, in <module>\n    import foo\n  File \"C:\\app\\foo.py\", line 7\nZeroDivisionError: division by zero\nFAILED tests/test_x.py::test_add - assert 1 == 2\n";
        let probs = run(out, &[Matcher::Python], 10);
        assert_eq!(probs.len(), 2, "{probs:?}");
        assert_eq!(probs[0].file, "C:\\app\\foo.py");
        assert_eq!(probs[0].line, 7);
        assert_eq!(probs[0].code.as_deref(), Some("ZeroDivisionError"));
        assert_eq!(probs[1].source, "pytest");
    }

    #[test]
    fn node_error_with_first_user_frame() {
        let out = "TypeError: Cannot read properties of undefined (reading 'x')\n    at run (C:\\game\\src\\loop.js:42:13)\n    at node:internal/main:1:1\n";
        let probs = run(out, &[Matcher::Node], 10);
        assert_eq!(probs.len(), 1);
        assert_eq!(probs[0].line, 42);
        assert_eq!(probs[0].code.as_deref(), Some("TypeError"));
    }

    #[test]
    fn matcher_choice_and_paths() {
        assert!(matchers_for_command("cargo check").contains(&Matcher::Rustc));
        assert!(matchers_for_command("pnpm exec tsc -b").contains(&Matcher::Tsc));
        assert!(matchers_for_command("py -m pytest").contains(&Matcher::Python));
        assert_eq!(
            Matcher::parse("$eslint-stylish"),
            Some(Matcher::EslintStylish)
        );
        let root = std::path::Path::new("/w");
        let (_, rel) = resolve_path("src/../src/a.ts", std::path::Path::new("/w/app"), root);
        assert_eq!(rel, "app/src/a.ts");
    }
}
