//! The guide's symbolic verify (Adapted Neurosymbolic Guide §7–8), integrated
//! directly: five checks on a file, or on a proposed change to it.
//!
//!   parse        the file as the change would leave it (lexer-aware, JSON parsed)
//!   types        real diagnostics from the project's TypeScript (when available)
//!   duplication  outlined before and after: only definitions the change ADDS
//!                count, names are qualified (UI.render ≠ Match.render), CSS
//!                rules are ignored; plus "this block is already in the file"
//!   constraints  the caller's own conditions, one per line:
//!                  applyShopBonuses        must appear (a bare identifier)
//!                  must not: editor_set    must not appear
//!                  must match: /return\s+total/
//!                  max lines: 80           a budget
//!   rules        memory rules with an enforceable pattern; other recalled
//!                rules and failures come back as advice, not verdicts.

use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;
use serde::Serialize;

use crate::neuro_index::outline;
use crate::neuro_memory::{with_memory, SearchOptions};
use crate::neuro_verify::{
    check_syntax, rule_applies_to, rule_from_entry, rule_violation, to_regex,
};

const MIN_BLOCK_LINES: usize = 3;
const MIN_BLOCK_CHARS: usize = 60;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckRow {
    pub check: String,
    pub pass: bool,
    pub detail: String,
    pub line: Option<usize>,
    pub skipped: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckReport {
    pub verdict: String,
    pub checks: Vec<CheckRow>,
    pub advisories: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeDiag {
    pub line: usize,
    pub col: usize,
    pub code: Option<i64>,
    pub category: String,
    pub message: String,
}

pub struct CheckInput<'a> {
    pub path: &'a str,
    /// The file as it is now.
    pub current: &'a str,
    /// Proposed code. None = check the file itself.
    pub code: Option<&'a str>,
    /// 1-based inclusive line range the code replaces. None = appended.
    pub replace: Option<(usize, usize)>,
    pub constraints: &'a str,
    pub project: Option<String>,
    /// Type diagnostics already gathered for the file (None = not run).
    pub types: Option<Result<Vec<TypeDiag>, String>>,
}

fn row(check: &str, pass: bool, detail: impl Into<String>, line: Option<usize>) -> CheckRow {
    CheckRow {
        check: check.into(),
        pass,
        detail: detail.into(),
        line,
        skipped: false,
    }
}

/// The file as the change would leave it.
pub fn apply_change(current: &str, code: &str, replace: Option<(usize, usize)>) -> String {
    match replace {
        Some((start, end)) if start >= 1 && end >= start => {
            let lines: Vec<&str> = current.lines().collect();
            let s = (start - 1).min(lines.len());
            let e = end.min(lines.len());
            let mut out: Vec<&str> = lines[..s].to_vec();
            out.extend(code.lines());
            out.extend(&lines[e..]);
            out.join("\n")
        }
        _ => {
            if current.is_empty() {
                code.to_string()
            } else {
                format!("{}\n{}", current.trim_end_matches('\n'), code)
            }
        }
    }
}

/* ------------------------------------------------------------------ */
/* Duplication                                                         */
/* ------------------------------------------------------------------ */

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Introduced {
    pub kind: String,
    pub name: String,
    pub before: usize,
    pub after: usize,
    pub lines: Vec<usize>,
}

/// Qualified definition counts: methods and nested functions carry their parent's name.
fn count_symbols(text: &str, path: &str) -> HashMap<String, (String, String, Vec<usize>)> {
    let syms = outline(path, text);
    let mut out: HashMap<String, (String, String, Vec<usize>)> = HashMap::new();
    for (i, s) in syms.iter().enumerate() {
        if s.kind == "rule" {
            continue; // repeated CSS selectors are normal
        }
        let parent = syms[..i].iter().rev().find(|p| {
            p.start < s.start
                && p.end >= s.start
                && matches!(p.kind, "class" | "impl" | "type" | "module")
        });
        let qualified = match parent {
            Some(p) => format!("{}.{}", p.name, s.name),
            None => s.name.clone(),
        };
        let entry = out
            .entry(qualified.clone())
            .or_insert_with(|| (s.kind.to_string(), qualified, Vec::new()));
        entry.2.push(s.start);
    }
    out
}

/// Definitions the change adds a second (or further) copy of. A file that
/// already had duplicates does not block every later edit, only one that adds.
pub fn duplicate_symbols(before: &str, after: &str, path: &str) -> Vec<Introduced> {
    let was = count_symbols(before, path);
    let now = count_symbols(after, path);
    let mut out: Vec<Introduced> = now
        .into_iter()
        .filter_map(|(key, (kind, name, lines))| {
            let before = was.get(&key).map(|e| e.2.len()).unwrap_or(0);
            (lines.len() >= 2 && lines.len() > before).then(|| Introduced {
                kind,
                name,
                before,
                after: lines.len(),
                lines: lines.into_iter().take(6).collect(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Names defined more than once in a file as it stands (pre-existing, advisory).
pub fn existing_duplicates(text: &str, path: &str) -> Vec<(String, Vec<usize>)> {
    let mut out: Vec<(String, Vec<usize>)> = count_symbols(text, path)
        .into_values()
        .filter(|(_, _, lines)| lines.len() >= 2)
        .map(|(_, name, lines)| (name, lines))
        .collect();
    out.sort();
    out
}

fn structure_only() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:[\s{}()\[\];,]*|</?[\w-]+\s*/?>)$").expect("static regex"))
}

/// (row, normalised) for lines that carry content.
fn meaningful_lines(text: &str) -> Vec<(usize, String)> {
    text.lines()
        .enumerate()
        .filter_map(|(i, l)| {
            let norm = l.split_whitespace().collect::<Vec<_>>().join(" ");
            (!norm.is_empty() && !structure_only().is_match(&norm)).then_some((i, norm))
        })
        .collect()
}

/// Where `block` already sits in `haystack` outside `exclude` (1-based inclusive).
pub fn block_exists_elsewhere(
    haystack: &str,
    block: &str,
    exclude: Option<(usize, usize)>,
) -> Option<(usize, usize)> {
    let needle = meaningful_lines(block);
    if needle.len() < MIN_BLOCK_LINES
        || needle.iter().map(|(_, n)| n.len()).sum::<usize>() < MIN_BLOCK_CHARS
    {
        return None;
    }
    let hay = meaningful_lines(haystack);
    if hay.len() < needle.len() {
        return None;
    }
    for i in 0..=hay.len() - needle.len() {
        if (0..needle.len()).all(|j| hay[i + j].1 == needle[j].1) {
            let start = hay[i].0 + 1;
            let end = hay[i + needle.len() - 1].0 + 1;
            if exclude.is_some_and(|(a, b)| start >= a && end <= b) {
                continue;
            }
            return Some((start, end));
        }
    }
    None
}

/* ------------------------------------------------------------------ */
/* Constraints                                                         */
/* ------------------------------------------------------------------ */

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CKind {
    NotMatch,
    Match,
    Absent,
    Present,
    MaxLines,
    MaxChars,
}

#[derive(Clone, Debug)]
pub struct Constraint {
    pub kind: CKind,
    pub value: String,
    pub source: String,
}

fn directives() -> &'static [(Regex, CKind)] {
    static D: OnceLock<Vec<(Regex, CKind)>> = OnceLock::new();
    D.get_or_init(|| {
        [
            (r"(?i)^must\s+not\s+match\s*:?\s*(.+)$", CKind::NotMatch),
            (r"(?i)^must\s+match\s*:?\s*(.+)$", CKind::Match),
            (
                r"(?i)^(?:must\s+not|never|forbid|no)\s*:?\s+(.+)$",
                CKind::Absent,
            ),
            (r"(?i)^(?:must|always|require)\s*:?\s+(.+)$", CKind::Present),
            (r"(?i)^max\s+lines\s*:?\s*(\d+)$", CKind::MaxLines),
            (
                r"(?i)^max\s+(?:length|chars)\s*:?\s*(\d+)$",
                CKind::MaxChars,
            ),
        ]
        .into_iter()
        .filter_map(|(re, k)| Regex::new(re).ok().map(|re| (re, k)))
        .collect()
    })
}

/// One condition per line. A bare identifier is a presence check; other prose is ignored.
pub fn parse_constraints(text: &str) -> Vec<Constraint> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches(['-', '*', '•']).trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        if let Some((kind, value)) = directives().iter().find_map(|(re, k)| {
            re.captures(line)
                .and_then(|c| c.get(1))
                .map(|m| (*k, m.as_str().trim().to_string()))
        }) {
            out.push(Constraint {
                kind,
                value,
                source: line.to_string(),
            });
        } else if !line.contains(char::is_whitespace) {
            out.push(Constraint {
                kind: CKind::Present,
                value: line.to_string(),
                source: line.to_string(),
            });
        }
    }
    out
}

pub fn evaluate_constraint(c: &Constraint, code: &str) -> CheckRow {
    let mut r = row("constraint", true, "", None);
    r.detail = match c.kind {
        CKind::MaxLines => {
            let n = code.lines().count();
            let limit: usize = c.value.parse().unwrap_or(usize::MAX);
            r.pass = n <= limit;
            format!("{} — {n} line(s), limit {limit}", c.source)
        }
        CKind::MaxChars => {
            let n = code.chars().count();
            let limit: usize = c.value.parse().unwrap_or(usize::MAX);
            r.pass = n <= limit;
            format!("{} — {n} char(s), limit {limit}", c.source)
        }
        CKind::Match | CKind::NotMatch => match to_regex(&c.value) {
            None => {
                r.skipped = true;
                format!("{} — not a usable regex, skipped", c.source)
            }
            Some(re) => {
                let hit = re.find(code);
                r.pass = if c.kind == CKind::Match {
                    hit.is_some()
                } else {
                    hit.is_none()
                };
                if let Some(m) = hit {
                    r.line = Some(code[..m.start()].matches('\n').count() + 1);
                }
                format!(
                    "{} — {}",
                    c.source,
                    if hit.is_some() {
                        "matched"
                    } else {
                        "did not match"
                    }
                )
            }
        },
        CKind::Present | CKind::Absent => {
            let lower = code.to_lowercase();
            let at = lower.find(&c.value.to_lowercase());
            r.pass = if c.kind == CKind::Present {
                at.is_some()
            } else {
                at.is_none()
            };
            if let Some(i) = at {
                r.line = Some(lower[..i].matches('\n').count() + 1);
            }
            format!(
                "{} — {} \"{}\"",
                c.source,
                if at.is_some() {
                    "found"
                } else {
                    "did not find"
                },
                c.value
            )
        }
    };
    r
}

/* ------------------------------------------------------------------ */
/* The five checks                                                     */
/* ------------------------------------------------------------------ */

pub fn run_checks(input: CheckInput<'_>) -> CheckReport {
    let mut checks: Vec<CheckRow> = Vec::new();
    let mut advisories: Vec<String> = Vec::new();
    let after = match input.code {
        Some(code) => apply_change(input.current, code, input.replace),
        None => input.current.to_string(),
    };
    let subject = input.code.unwrap_or(input.current);

    // Types first: for TypeScript the type checker's syntactic diagnostics are the better parse.
    let mut types_covered_parse = false;
    match &input.types {
        Some(Ok(diags)) => {
            let errors: Vec<&TypeDiag> = diags.iter().filter(|d| d.category == "error").collect();
            types_covered_parse = true;
            let mut r = row(
                "types",
                errors.is_empty(),
                if errors.is_empty() {
                    format!(
                        "type-checks clean{}",
                        if diags.is_empty() {
                            String::new()
                        } else {
                            format!(" ({} warning(s))", diags.len())
                        }
                    )
                } else {
                    errors
                        .iter()
                        .take(6)
                        .map(|d| {
                            format!("line {}: TS{} {}", d.line, d.code.unwrap_or(0), d.message)
                        })
                        .collect::<Vec<_>>()
                        .join("; ")
                },
                errors.first().map(|d| d.line),
            );
            if errors.len() > 6 {
                r.detail
                    .push_str(&format!("; … +{} more", errors.len() - 6));
            }
            checks.push(r);
        }
        Some(Err(why)) => {
            let mut r = row("types", true, format!("not run: {why}"), None);
            r.skipped = true;
            checks.push(r);
        }
        None => {}
    }
    if !types_covered_parse {
        let v = check_syntax(input.path, &after);
        checks.push(match v.issue.filter(|_| !v.ok) {
            Some(issue) => row("parse", false, issue.message, issue.line),
            None => row("parse", true, format!("parses clean ({})", v.checked), None),
        });
    }

    if let Some(code) = input.code {
        let introduced = duplicate_symbols(input.current, &after, input.path);
        checks.push(if introduced.is_empty() {
            row(
                "duplication",
                true,
                "adds nothing that is already there",
                None,
            )
        } else {
            row(
                "duplication",
                false,
                introduced
                    .iter()
                    .map(|s| {
                        format!(
                            "{} `{}` would be defined {}× (lines {})",
                            s.kind,
                            s.name,
                            s.after,
                            s.lines
                                .iter()
                                .map(|l| l.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
                introduced.first().and_then(|s| s.lines.first().copied()),
            )
        });
        if let Some((a, b)) = block_exists_elsewhere(input.current, code, input.replace) {
            checks.push(row(
                "duplication",
                false,
                format!("this block is already in the file at lines {a}-{b}"),
                Some(a),
            ));
        }
    } else {
        let dups = existing_duplicates(input.current, input.path);
        let mut r = row(
            "duplication",
            true,
            if dups.is_empty() {
                "no name is defined twice".to_string()
            } else {
                format!(
                    "already defined more than once: {}",
                    dups.iter()
                        .take(5)
                        .map(|(n, l)| format!(
                            "{n} (lines {})",
                            l.iter()
                                .map(|x| x.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ))
                        .collect::<Vec<_>>()
                        .join("; ")
                )
            },
            dups.first().and_then(|(_, l)| l.first().copied()),
        );
        if !dups.is_empty() {
            advisories.push(format!(
                "{} name(s) are defined more than once in this file already.",
                dups.len()
            ));
            r.skipped = false;
        }
        checks.push(r);
    }

    for c in parse_constraints(input.constraints) {
        checks.push(evaluate_constraint(&c, subject));
    }

    let query = format!(
        "{}\n{}",
        input.path,
        subject.chars().take(300).collect::<String>()
    );
    let recalled = with_memory(|m| {
        m.search(
            &query,
            8,
            &SearchOptions {
                types: vec!["rule".into(), "failure".into()],
                project: input.project.clone(),
                min_score: None,
                min_matched: 2,
                mark_used: false,
                include_core: true,
                similar: Default::default(),
            },
        )
    });
    let scoped: Vec<_> = with_memory(|m| m.all(&["rule".to_string()], None))
        .iter()
        .filter_map(rule_from_entry)
        .filter(|r| r.files.is_some() && rule_applies_to(r, input.path))
        .collect();
    let mut seen: Vec<String> = Vec::new();
    for rule in scoped.iter().chain(
        recalled
            .iter()
            .filter_map(|h| rule_from_entry(&h.entry))
            .filter(|r| rule_applies_to(r, input.path))
            .collect::<Vec<_>>()
            .iter(),
    ) {
        if seen.contains(&rule.id) {
            continue;
        }
        seen.push(rule.id.clone());
        match rule_violation(rule, subject) {
            Some((line, message)) => checks.push(row(
                "rule",
                false,
                format!("\"{}\": {message}", rule.content),
                line,
            )),
            None => checks.push(row(
                "rule",
                true,
                format!("\"{}\" holds", rule.content),
                None,
            )),
        }
    }
    for hit in &recalled {
        if !seen.contains(&hit.entry.id) && rule_from_entry(&hit.entry).is_none() {
            advisories.push(format!("[{}] {}", hit.entry.kind, hit.entry.content));
        }
    }

    let failed = checks.iter().any(|c| !c.pass && !c.skipped);
    CheckReport {
        verdict: if failed { "fail".into() } else { "pass".into() },
        checks,
        advisories,
    }
}

/// Plain-text form for the MCP tool.
pub fn report_text(path: &str, report: &CheckReport) -> String {
    let mut lines = vec![format!("check {path}: {}", report.verdict.to_uppercase())];
    for c in &report.checks {
        let mark = if c.skipped {
            "–"
        } else if c.pass {
            "✓"
        } else {
            "✗"
        };
        let at = c.line.map(|l| format!(" (line {l})")).unwrap_or_default();
        lines.push(format!("{mark} {}{at}: {}", c.check, c.detail));
    }
    for a in report.advisories.iter().take(6) {
        lines.push(format!("advice: {a}"));
    }
    lines.join("\n")
}
