//! Propose / critique micro agents over the whole workspace (Rust port of
//! `src/lib/neuroAgents.ts`, atom-mcp agent-a → agent-b).
//!
//! Stronger than the attachment-only TS copy because it reasons over the
//! workspace index: duplication is checked against every definition in the
//! project, call sites are counted across every retrieved file, and candidate
//! files are parse-checked so a broken file is repaired first.
//!
//! Used three ways: the `neuro_plan` MCP tool, the `neuro_workspace_plan` Tauri
//! command the app calls on every coding send, and `neuro_locate` for "where".

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use regex::Regex;

use crate::neuro_index::{with_index, LocateHit};
use crate::neuro_intel::Grounded;
use crate::neuro_memory::{project_key, query_terms, with_memory, MemoryHit, SearchOptions};
use crate::neuro_verify::check_syntax;

pub const PLAN_HEADER: &str =
    "=== PLAN (symbolic propose → critique over the workspace · advisory, check before acting) ===";
const MAX_TARGETS: usize = 6;
const BIG_SYMBOL_LINES: usize = 120;
const REFACTOR_LINES: usize = 60;
const PLAN_CHAR_BUDGET: usize = 1700;

#[derive(Clone)]
struct Target {
    path: String,
    name: String,
    start: usize,
    end: usize,
}

impl Target {
    fn at(&self) -> String {
        format!("{}:{}-{} {}", self.path, self.start, self.end, self.name)
    }
}

struct Facts {
    task: String,
    words: Vec<String>,
    ranked: Vec<Target>,
    texts: HashMap<String, String>,
    broken: Vec<(String, Option<usize>, String)>,
    solutions: Vec<MemoryHit>,
}

fn word_hits(facts: &Facts, words: &[&str]) -> usize {
    let lower = facts.task.to_lowercase();
    words
        .iter()
        .filter(|w| {
            if w.contains(' ') {
                lower.contains(*w)
            } else {
                facts.words.iter().any(|t| t == *w)
            }
        })
        .count()
        .min(3)
}

struct Proposal {
    title: &'static str,
    id: &'static str,
    weight: f64,
    targets: Vec<Target>,
    steps: Vec<String>,
}

const FIX: &[&str] = &[
    "fix",
    "bug",
    "broken",
    "wrong",
    "incorrect",
    "fails",
    "failing",
    "error",
    "crash",
    "never",
    "always",
    "should",
    "issue",
];
const EXTEND: &[&str] = &[
    "add", "also", "include", "support", "extend", "more", "another", "option", "toggle", "setting",
];
const NEW: &[&str] = &[
    "add",
    "new",
    "create",
    "implement",
    "introduce",
    "build",
    "write",
    "make",
];
const REFACTOR: &[&str] = &[
    "refactor",
    "extract",
    "split",
    "too long",
    "cleanup",
    "clean up",
    "simplify",
    "reorganise",
    "reorganize",
    "rename",
];
const DUP: &[&str] = &[
    "duplicate",
    "duplicated",
    "twice",
    "copies",
    "same code",
    "repeated",
];
const ASK: &[&str] = &[
    "why",
    "how",
    "investigate",
    "understand",
    "where",
    "what",
    "explain",
];

fn propose(f: &Facts) -> Vec<Proposal> {
    let top = f.ranked.first().cloned();
    let mut out = Vec::new();
    if !f.broken.is_empty() {
        out.push(Proposal {
            id: "repair-parse",
            title: "Fix the parse break before anything else",
            weight: 12.0,
            targets: vec![],
            steps: f
                .broken
                .iter()
                .take(3)
                .map(|(p, line, msg)| {
                    let at = line.unwrap_or(1);
                    format!(
                        "Open {p}:{}-{} only and fix: {}",
                        at.saturating_sub(10).max(1),
                        at + 10,
                        msg.split(" — ").next().unwrap_or(msg)
                    )
                })
                .collect(),
        });
    }
    if let Some(sol) = f.solutions.first().filter(|s| s.coverage >= 0.25) {
        out.push(Proposal {
            id: "reuse-solution",
            title: "Do what worked last time",
            weight: 5.0 + (sol.coverage * 4.0).min(4.0),
            targets: top.iter().cloned().collect(),
            steps: vec![
                format!(
                    "Recalled {}: {}",
                    sol.entry.kind,
                    sol.entry.content.chars().take(160).collect::<String>()
                ),
                top.as_ref()
                    .map(|t| format!("Apply the same shape at {}", t.at()))
                    .unwrap_or_else(|| "Locate the matching code first".into()),
            ],
        });
    }
    let w = word_hits(f, FIX) as f64;
    if let Some(t) = &top {
        out.push(Proposal {
            id: "fix-in-place",
            title: "Edit the existing implementation",
            weight: 4.0 + 1.5 * w,
            targets: f.ranked.iter().take(2).cloned().collect(),
            steps: vec![format!("Change {} in place; keep its signature", t.at())],
        });
    }
    let w = word_hits(f, EXTEND) as f64;
    if let (Some(t), true) = (&top, w > 0.0) {
        out.push(Proposal {
            id: "extend-existing",
            title: "Extend what is already there",
            weight: 3.5 + 1.5 * w,
            targets: vec![t.clone()],
            steps: vec![format!(
                "Extend {} rather than adding a parallel path",
                t.at()
            )],
        });
    }
    let w = word_hits(f, NEW) as f64;
    if w > 0.0 {
        out.push(Proposal {
            id: "add-new-unit",
            title: "Write something new, beside its neighbours",
            weight: 1.0 + 1.5 * w + if top.is_some() { 1.0 } else { 0.0 },
            targets: top.iter().cloned().collect(),
            steps: vec![top
                .as_ref()
                .map(|t| format!("Add the new unit in {} after line {}, beside {}, following its conventions", t.path, t.end, t.name))
                .unwrap_or_else(|| "Add the new unit beside the closest existing code".into())],
        });
    }
    let w = word_hits(f, REFACTOR) as f64;
    if let (Some(big), true) = (
        f.ranked
            .iter()
            .find(|t| t.end + 1 - t.start >= REFACTOR_LINES),
        w > 0.0,
    ) {
        out.push(Proposal {
            id: "refactor-extract",
            title: "Pull the part that is doing too much out",
            weight: 3.0 + 2.0 * w,
            targets: vec![big.clone()],
            steps: vec![format!(
                "Extract from {} ({} lines); keep the call shape",
                big.at(),
                big.end + 1 - big.start
            )],
        });
    }
    let w = word_hits(f, DUP) as f64;
    if w > 0.0 {
        out.push(Proposal {
            id: "remove-duplication",
            title: "Collapse the copies first",
            weight: 1.0 + 2.0 * w,
            targets: f.ranked.iter().take(2).cloned().collect(),
            steps: vec!["Merge the copies into one, then make the change once".into()],
        });
    }
    let w = word_hits(f, ASK) as f64;
    out.push(Proposal {
        id: "investigate",
        title: "Find out before deciding",
        weight: 0.5 + w + if top.is_some() { 0.0 } else { 1.5 },
        targets: f.ranked.iter().take(2).cloned().collect(),
        steps: vec![if f.ranked.is_empty() {
            "Use neuro_locate with the names involved; read only the ranges it returns".into()
        } else {
            format!(
                "Read {} first",
                f.ranked
                    .iter()
                    .take(2)
                    .map(Target::at)
                    .collect::<Vec<_>>()
                    .join(" and ")
            )
        }],
    });
    out.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    out.truncate(3);
    out
}

struct Judged {
    p: Proposal,
    score: f64,
    blocked: bool,
    findings: Vec<(u8, String)>, // 3 blocker, 2 major, 1 minor
}

fn call_sites(name: &str, own: &Target, texts: &HashMap<String, String>) -> usize {
    let Ok(re) = Regex::new(&format!(r"(?:^|[^\w$.]){}\s*\(", regex::escape(name))) else {
        return 0;
    };
    let mut n = 0;
    for (path, text) in texts {
        for (i, line) in text.lines().enumerate() {
            if *path == own.path && i + 1 >= own.start && i < own.end {
                continue;
            }
            n += re.find_iter(line).count();
        }
    }
    n
}

fn critique(
    props: Vec<Proposal>,
    f: &Facts,
    defs: &dyn Fn(&str) -> Option<String>,
    warnings: &[MemoryHit],
) -> Vec<Judged> {
    let idents: Vec<String> = Regex::new(r"[A-Za-z_$][\w$]{3,}")
        .map(|re| {
            re.find_iter(&f.task)
                .map(|m| m.as_str().to_string())
                .collect()
        })
        .unwrap_or_default();
    let mut out: Vec<Judged> = props
        .into_iter()
        .map(|p| {
            let mut findings: Vec<(u8, String)> = Vec::new();
            if p.targets.is_empty() && p.id != "repair-parse" && p.id != "investigate" {
                findings.push((1, "no concrete target found in the workspace".into()));
            }
            for t in &p.targets {
                let calls = call_sites(&t.name, t, &f.texts);
                if calls > 5 {
                    findings.push((
                        2,
                        format!("{} has {calls} call sites in the retrieved files", t.name),
                    ));
                } else if calls > 0 {
                    findings.push((1, format!("{} has {calls} call site(s)", t.name)));
                }
                let span = t.end + 1 - t.start;
                if span > BIG_SYMBOL_LINES && p.id != "refactor-extract" {
                    findings.push((
                        1,
                        format!("{} is {span} lines; edit by range, not whole", t.name),
                    ));
                }
                if p.id != "repair-parse" {
                    if let Some((path, line, _)) =
                        f.broken.iter().find(|(path, _, _)| *path == t.path)
                    {
                        findings.push((
                            2,
                            format!(
                                "{path} does not parse{}",
                                line.map(|l| format!(" at line {l}")).unwrap_or_default()
                            ),
                        ));
                    }
                }
            }
            if p.id == "add-new-unit" {
                if let Some(found) = idents.iter().find_map(|id| defs(id)) {
                    findings.push((3, format!("{found}; a second copy is duplication")));
                }
            }
            for hit in warnings {
                let text = hit.entry.content.to_lowercase();
                let touches = p.targets.iter().any(|t| {
                    text.contains(&t.name.to_lowercase())
                        || text.contains(&crate::neuro_verify::base_name(&t.path).to_lowercase())
                });
                if touches {
                    let sev = if hit.entry.kind == "failure" { 2 } else { 1 };
                    findings.push((
                        sev,
                        format!(
                            "{} on record: {}",
                            hit.entry.kind,
                            hit.entry.content.chars().take(120).collect::<String>()
                        ),
                    ));
                }
            }
            let cost: f64 = findings
                .iter()
                .map(|(s, _)| match s {
                    3 => 100.0,
                    2 => 12.0,
                    1 => 3.0,
                    _ => 0.0,
                })
                .sum();
            let blocked = findings.iter().any(|(s, _)| *s == 3);
            Judged {
                score: (p.weight * 10.0 - cost).round(),
                blocked,
                findings,
                p,
            }
        })
        .collect();
    out.sort_by(|a, b| a.blocked.cmp(&b.blocked).then(b.score.total_cmp(&a.score)));
    out
}

/// What the plan's confidence is made of (the same scale as `src/lib/planConfidence.ts`).
pub struct Signals {
    /// How well the first target matches the task (0–1; 1 when it is named in it).
    pub matched: f64,
    /// How far the best candidate leads the runner-up (0–1), None with one candidate.
    pub margin: Option<f64>,
    pub targets: usize,
    pub prior: bool,
    pub failed_before: bool,
    pub broken: bool,
    pub investigate: bool,
    pub concerns: usize,
    /// Words and meaning (the embedding model) both point at the first target.
    pub agree: bool,
}

/// The plan's confidence: (score 0–1, level). High: start at the targets; medium:
/// read the first target, then decide; low: a hint only, locate first.
pub fn score_plan(s: &Signals) -> (f64, &'static str) {
    let focus = match s.targets {
        0 => 0.3,
        1 | 2 => 1.0,
        3 | 4 => 0.75,
        5 | 6 => 0.55,
        _ => 0.4,
    };
    let mut v = 0.10
        + 0.45 * s.matched.clamp(0.0, 1.0)
        + 0.25 * s.margin.unwrap_or(0.5).clamp(0.0, 1.0)
        + 0.20 * focus;
    if s.prior {
        v += 0.08;
    }
    if s.agree {
        v += 0.06;
    }
    if s.failed_before {
        v -= 0.12;
    }
    if s.broken {
        v -= 0.10;
    }
    v -= 0.06 * s.concerns.min(2) as f64;
    if s.investigate {
        v = v.min(0.4);
    }
    let v = (v.clamp(0.05, 0.95) * 100.0).round() / 100.0;
    let level = if v >= 0.70 {
        "high"
    } else if v >= 0.45 {
        "medium"
    } else {
        "low"
    };
    (v, level)
}

/// The plan's `Confidence:` line.
pub fn confidence_line(score: f64, level: &str, reasons: &[String]) -> String {
    let advice = match level {
        "high" => "start at the first target",
        "medium" => "read the first target before editing; adjust if it does not fit",
        _ => "a hint only: locate the code first",
    };
    let why = if reasons.is_empty() {
        String::new()
    } else {
        format!(" ({})", reasons.join("; "))
    };
    format!("Confidence: {level} {score:.2} · {advice}{why}")
}

fn plan_confidence(
    best: &Judged,
    hits: &[LocateHit],
    meant: &[Grounded],
    terms: &[String],
    concept_count: usize,
    facts: &Facts,
) -> String {
    let first = best.p.targets.first();
    let hit = match first {
        Some(t) => hits
            .iter()
            .find(|h| h.path == t.path && h.name.as_deref() == Some(t.name.as_str())),
        None => hits.first(),
    };
    let named = first.is_some_and(|t| terms.iter().any(|w| w.eq_ignore_ascii_case(&t.name)));
    let matched = hit.map(|h| h.matched.len()).unwrap_or(0);
    let words = if named {
        1.0
    } else {
        (matched as f64 / concept_count.max(1) as f64).min(1.0)
    };
    // The semantic stage: how strongly the embedding model links the request to the first target.
    let by_meaning = first.and_then(|t| {
        meant
            .iter()
            .find(|g| g.path == t.path && g.name.as_deref() == Some(t.name.as_str()))
    });
    let meaning = by_meaning.map(|g| f64::from(g.strength)).unwrap_or(0.0);
    let margin = if hit.is_none() && by_meaning.is_some() {
        // Found by meaning alone: how far it stands out from the next meaning match.
        match (meant.first(), meant.get(1)) {
            (Some(a), Some(b)) if a.z > 0.0 => Some(f64::from((a.z - b.z) / a.z).clamp(0.0, 1.0)),
            _ => None,
        }
    } else {
        match (hits.first(), hits.get(1)) {
            (Some(a), Some(b)) if a.score > 0.0 => {
                Some(((a.score - b.score) / a.score).clamp(0.0, 1.0))
            }
            _ => None,
        }
    };
    let on_record = |t: &str| t.starts_with("failure on record");
    let signals = Signals {
        matched: words.max(meaning),
        margin,
        targets: best.p.targets.len(),
        prior: !facts.solutions.is_empty(),
        failed_before: best.findings.iter().any(|(s, t)| *s >= 2 && on_record(t)),
        broken: !facts.broken.is_empty() && best.p.id != "repair-parse",
        investigate: best.p.id == "investigate",
        concerns: best
            .findings
            .iter()
            .filter(|(s, t)| *s >= 2 && !on_record(t))
            .count(),
        agree: by_meaning.is_some() && (named || matched > 0),
    };
    let (score, level) = score_plan(&signals);
    let mut reasons = Vec::new();
    match (first, named) {
        (Some(t), true) => reasons.push(format!("{} is named in the task", t.name)),
        (Some(t), false) if signals.agree => {
            reasons.push(format!("words and meaning agree on {}", t.name))
        }
        (Some(t), false) if meaning > words => reasons.push(format!(
            "{} matches the request by meaning ({meaning:.2})",
            t.name
        )),
        (Some(t), false) if matched > 0 => reasons.push(format!(
            "{} matches {matched} of {} task terms",
            t.name,
            concept_count.max(1)
        )),
        _ => {}
    }
    if let Some(m) = margin {
        if m >= 0.35 {
            reasons.push("clear best candidate".into());
        } else if m < 0.1 && hit.is_some() {
            let top = hits[0].score;
            let alike = hits.iter().take_while(|h| h.score >= top * 0.9).count();
            reasons.push(format!("{alike} candidates score alike"));
        }
    }
    if signals.prior {
        reasons.push("a similar task was solved before".into());
    }
    if signals.failed_before {
        reasons.push("a similar attempt failed at a target".into());
    }
    if signals.broken {
        reasons.push("a candidate file does not parse".into());
    }
    if signals.investigate {
        reasons.push("the planner suggests reading first".into());
    }
    reasons.truncate(3);
    confidence_line(score, level, &reasons)
}

/// What the semantic stage did for this plan.
enum Meaning {
    /// No embedding model is set up.
    Off,
    /// Set up, but it failed (the server is down, say).
    Unavailable(String),
    /// The symbols the request means, best first (may be empty).
    On(Vec<Grounded>),
}

impl Meaning {
    fn grounded(&self) -> &[Grounded] {
        match self {
            Meaning::On(g) => g,
            _ => &[],
        }
    }

    fn line(&self) -> Option<String> {
        match self {
            Meaning::Off => Some("Meaning: off (no embedding model in Settings → Account → Embed model); matched by words only.".into()),
            Meaning::Unavailable(e) => Some(format!("Meaning: unavailable ({}); matched by words only.", e.chars().take(140).collect::<String>())),
            Meaning::On(g) if g.is_empty() => Some("Meaning: no code stands out for this request by meaning.".into()),
            Meaning::On(g) => {
                let at: Vec<String> = g
                    .iter()
                    .take(4)
                    .map(|g| format!("{}:{}-{} {} ({:.2})", g.path, g.start, g.end, g.name.as_deref().unwrap_or("(file)"), g.strength))
                    .collect();
                Some(format!("By meaning: {}", at.join(" · ")))
            }
        }
    }
}

fn render(
    judged: &[Judged],
    locations: &[LocateHit],
    meaning: &Meaning,
    recall: &[MemoryHit],
    checked: usize,
    broken: usize,
    confidence: &str,
) -> Option<String> {
    let best = judged.iter().find(|j| !j.blocked)?;
    let mut lines = vec![PLAN_HEADER.to_string(), confidence.to_string()];
    if let Some(line) = meaning.line() {
        lines.push(line);
    }
    if !locations.is_empty() {
        let at: Vec<String> = locations
            .iter()
            .take(4)
            .map(|h| match &h.name {
                Some(n) => format!("{}:{}-{} {}", h.path, h.start, h.end, n),
                None => h.path.clone(),
            })
            .collect();
        lines.push(format!("Where: {}", at.join(" · ")));
    }
    lines.push(format!("Recommended: {}", best.p.title));
    for step in &best.p.steps {
        lines.push(format!("  → {step}"));
    }
    let concerns: Vec<&str> = best.findings.iter().map(|(_, t)| t.as_str()).collect();
    if !concerns.is_empty() {
        lines.push(format!("  watch: {}", concerns.join("; ")));
    }
    let others: Vec<String> = judged
        .iter()
        .filter(|j| !std::ptr::eq(*j, best))
        .map(|j| {
            let worst = j
                .findings
                .iter()
                .find(|(s, _)| *s == 3)
                .or_else(|| j.findings.iter().find(|(s, _)| *s == 2));
            match (j.blocked, worst) {
                (true, Some((_, t))) => format!("{} (ruled out: {t})", j.p.title),
                (false, Some((_, t))) => format!("{} ({t})", j.p.title),
                _ => j.p.title.to_string(),
            }
        })
        .collect();
    if !others.is_empty() {
        lines.push(format!("Also weighed: {}", others.join(" · ")));
    }
    for hit in recall.iter().take(3) {
        let core = hit.entry.metadata.get("source").and_then(|v| v.as_str()) == Some("core");
        lines.push(format!(
            "Recall [{}{}]: {}",
            hit.entry.kind,
            if core { " · core" } else { "" },
            hit.entry.content.chars().take(170).collect::<String>()
        ));
    }
    lines.push(if broken == 0 {
        format!(
            "Checks: {checked} candidate file(s) parse clean. Run neuro_verify on what you edit."
        )
    } else {
        format!("Checks: {broken} of {checked} candidate file(s) do not parse (see Recommended).")
    });
    let mut text = lines.join("\n");
    while text.chars().count() > PLAN_CHAR_BUDGET && lines.len() > 4 {
        lines.remove(lines.len() - 2);
        text = lines.join("\n");
    }
    Some(text)
}

pub struct PlanInput<'a> {
    pub root: &'a Path,
    pub task: &'a str,
    pub prefer: &'a [String],
}

/// The plan, or None when the task has no strong match in the workspace
/// (chit-chat, or a project that does not contain the thing asked about).
pub fn plan(input: PlanInput<'_>) -> Option<String> {
    let terms = query_terms(input.task);
    if terms.len() < 2 {
        return None;
    }
    let (hits, texts, defs_cache) = with_index(input.root, |idx| {
        let (hits, texts) = idx.locate(input.task, 10, input.prefer);
        let idents: Vec<String> = Regex::new(r"[A-Za-z_$][\w$]{3,}")
            .map(|re| {
                re.find_iter(input.task)
                    .map(|m| m.as_str().to_string())
                    .collect()
            })
            .unwrap_or_default();
        let mut defs: HashMap<String, String> = HashMap::new();
        for id in idents {
            // Only identifier-shaped words (camelCase, snake_case, digits), not plain English.
            if !id
                .chars()
                .skip(1)
                .any(|c| c.is_ascii_uppercase() || c == '_' || c.is_ascii_digit())
            {
                continue;
            }
            if let Some((path, sym)) = idx.definitions(&id).into_iter().next() {
                defs.insert(
                    id.to_lowercase(),
                    format!("{} already exists at {}:{}", sym.name, path, sym.start),
                );
            }
        }
        (hits, texts, defs)
    });
    // Always-on must stay quiet unless the workspace really answers the task: a top
    // symbol matching two or more of its concepts and at least 40% of them, or by name.
    let concept_count = crate::neuro_semantic::concepts(&terms).len().max(1);
    let strong = hits.iter().take(3).any(|h| {
        let Some(name) = h.name.as_deref() else {
            return false;
        };
        let exact = terms.iter().any(|t| t.eq_ignore_ascii_case(name));
        exact || (h.matched.len() >= 2 && h.matched.len() * 5 >= concept_count * 2)
    });
    // The semantic stage: the request grounded in the code by meaning (Coding Embed),
    // so code that does what was asked is found whatever words it uses.
    let meaning = if crate::neuro_embed::active_config().is_none() {
        Meaning::Off
    } else {
        match crate::neuro_intel::ground(input.root, &[input.task.to_string()], MAX_TARGETS) {
            Ok(g) => Meaning::On(
                g.parts
                    .into_iter()
                    .next()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|g| g.name.is_some())
                    .collect(),
            ),
            Err(e) => Meaning::Unavailable(e),
        }
    };
    // Or by meaning alone: a symbol that clearly stands out for the request.
    let meant_strongly = meaning
        .grounded()
        .first()
        .is_some_and(|g| g.strength >= MEANING_STRONG);
    if !strong && !meant_strongly {
        return None;
    }
    let ranked = fuse_targets(&hits, meaning.grounded());
    let mut texts = texts;
    for t in &ranked {
        if !texts.contains_key(&t.path) {
            if let Ok(text) = std::fs::read_to_string(input.root.join(&t.path)) {
                texts.insert(t.path.clone(), text);
            }
        }
    }
    let mut broken = Vec::new();
    for (path, text) in &texts {
        let v = check_syntax(path, text);
        if let Some(issue) = v.issue.filter(|_| !v.ok) {
            broken.push((path.clone(), issue.line, issue.message));
        }
    }
    broken.sort();
    let project = project_key(&input.root.to_string_lossy());
    // Solutions and warnings from similar projects (and fitting training sets) count more.
    let similar = crate::neuro_profile::similarities_for_path(&input.root.to_string_lossy());
    let query = format!(
        "{}\n{}",
        input.task,
        ranked
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    );
    let (solutions, warnings) = with_memory(|m| {
        let sol = m.search(
            &query,
            3,
            &SearchOptions {
                types: vec!["solution".into(), "pattern".into()],
                project: project.clone(),
                min_score: None,
                min_matched: 2,
                mark_used: true,
                include_core: false,
                similar: similar.clone(),
            },
        );
        let warn = m.search(
            &query,
            4,
            &SearchOptions {
                types: vec!["rule".into(), "failure".into(), "lesson".into()],
                project: project.clone(),
                min_score: None,
                min_matched: 2,
                mark_used: false,
                include_core: true,
                similar: similar.clone(),
            },
        );
        (sol, warn)
    });
    let facts = Facts {
        task: input.task.to_string(),
        words: input
            .task
            .to_lowercase()
            .split(|c: char| !c.is_ascii_alphabetic() && c != '\'')
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect(),
        ranked,
        texts,
        broken,
        solutions,
    };
    let props = propose(&facts);
    let lookup = |id: &str| defs_cache.get(&id.to_lowercase()).cloned();
    let judged = critique(props, &facts, &lookup, &warnings);
    let best = judged.iter().find(|j| !j.blocked)?;
    let confidence = plan_confidence(
        best,
        &hits,
        meaning.grounded(),
        &terms,
        concept_count,
        &facts,
    );
    render(
        &judged,
        &hits,
        &meaning,
        &warnings,
        facts.texts.len(),
        facts.broken.len(),
        &confidence,
    )
}

/// A meaning match this strong (a standard deviation past chance, half of one
/// past the bar) is enough for a plan when the words find nothing.
const MEANING_STRONG: f32 = 0.75;

/// Word hits and meaning hits merged by reciprocal rank: a symbol both find
/// comes first, ties keep the words' order.
fn fuse_targets(hits: &[LocateHit], meant: &[Grounded]) -> Vec<Target> {
    let words = hits.iter().filter_map(|h| {
        Some(Target {
            path: h.path.clone(),
            name: h.name.clone()?,
            start: h.start,
            end: h.end,
        })
    });
    let meaning = meant.iter().filter_map(|g| {
        Some(Target {
            path: g.path.clone(),
            name: g.name.clone()?,
            start: g.start,
            end: g.end,
        })
    });
    let mut fused: Vec<(Target, f64)> = Vec::new();
    for list in [words.collect::<Vec<_>>(), meaning.collect::<Vec<_>>()] {
        for (rank, t) in list.into_iter().enumerate() {
            let w = 1.0 / (61.0 + rank as f64);
            match fused
                .iter_mut()
                .find(|(o, _)| o.path == t.path && o.start == t.start)
            {
                Some((_, s)) => *s += w,
                None => fused.push((t, w)),
            }
        }
    }
    fused.sort_by(|a, b| b.1.total_cmp(&a.1));
    fused
        .into_iter()
        .map(|(t, _)| t)
        .take(MAX_TARGETS)
        .collect()
}

/// "Where does X live": ranked symbols with line ranges.
pub fn locate_text(root: &Path, query: &str, limit: usize) -> String {
    let (hits, _) = with_index(root, |idx| idx.locate(query, limit, &[]));
    if hits.is_empty() {
        return format!(
            "Nothing in {} matches that. Try the names you expect in the code.",
            root.display()
        );
    }
    let mut out = vec![format!("{} location(s), best first:", hits.len())];
    for h in hits {
        let what = h
            .name
            .as_deref()
            .map(|n| format!("{} {n}", h.kind))
            .unwrap_or_else(|| "file".into());
        let why = if h.matched.is_empty() {
            String::new()
        } else {
            format!(" (matches: {})", h.matched.join(", "))
        };
        out.push(format!("{}:{}-{} {what}{why}", h.path, h.start, h.end));
    }
    out.join("\n")
}

fn root_of(project: &str) -> Option<PathBuf> {
    let p = PathBuf::from(project.trim());
    p.is_dir().then_some(p)
}

/// Always-on: the app asks for a plan on every coding send with no attachments.
#[tauri::command]
pub async fn neuro_workspace_plan(
    project: String,
    task: String,
    paths: Option<Vec<String>>,
) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        // A plain thread: the semantic stage's embedding client runs its own runtime.
        std::thread::spawn(move || {
            let root = root_of(&project)?;
            let prefer = paths.unwrap_or_default();
            plan(PlanInput {
                root: &root,
                task: &task,
                prefer: &prefer,
            })
        })
        .join()
        .ok()
        .flatten()
    })
    .await
    .map_err(|e| format!("neuro plan failed: {e}"))
}

/// Build (or refresh) the workspace index in the background so the first plan is fast.
#[tauri::command]
pub async fn neuro_workspace_warm(project: String) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let files = root_of(&project)
            .map(|root| {
                let files = with_index(&root, |idx| idx.file_count());
                // Embed the code in the background, so the semantic stage can ground requests in all of it.
                crate::neuro_intel::fill_in_background(&root);
                files
            })
            .unwrap_or(0);
        // Profile the project too, so recall can weigh other projects by resemblance.
        let _ = crate::neuro_profile::observe(&project);
        files
    })
    .await
    .map_err(|e| format!("neuro index failed: {e}"))
}

#[cfg(test)]
#[path = "neuro_agents_tests.rs"]
mod tests;
