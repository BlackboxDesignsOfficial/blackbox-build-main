//! Workspace index: the symbolic map of a project the micro agents reason over.
//!
//! One cached index per workspace root, refreshed by mtime (stat-only walk at
//! most every few seconds; only changed files are re-read). Retrieval is two
//! stage, like atom-mcp's code_search:
//!
//!   1. file-level BM25 over path parts (×3), symbol names (×2) and each
//!      file's own vocabulary, with stems on both sides and the query
//!      expanded into concepts (synonyms) — cheap, whole workspace;
//!   2. symbol-level scoring inside the best files: a concept in the
//!      symbol's name is worth three in its body, an exact name match more.
//!
//! The outline is regex-based per language (JS/TS, Rust, Python/GDScript,
//! C-family/Go/Java/C#, Lua, CSS). A symbol ends where the next symbol at the
//! same or lower indentation starts.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use regex::Regex;

use crate::neuro_bm25::{split_identifier, tokenize, Bm25Index};
use crate::neuro_memory::query_terms;
use crate::neuro_semantic::{concepts, flat_terms, with_stems};
use crate::neuro_verify::{language_for, Lang};

const MAX_FILES: usize = 6000;
const MAX_WALK_DIRS: usize = 4000;
const MAX_DEPTH: usize = 10;
const MAX_FILE_BYTES: u64 = 1_000_000;
const MAX_VOCAB: usize = 200;
const REFRESH_EVERY: Duration = Duration::from_secs(3);
const STAGE1_FILES: usize = 12;
const MAX_INDEXES: usize = 4;

const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "coverage",
    "vendor",
    "__pycache__",
    "bin",
    "obj",
    "gen",
    "generated",
    "venv",
    "env",
];

const CODE_NOISE: &[&str] = &[
    "const",
    "let",
    "var",
    "return",
    "function",
    "import",
    "export",
    "from",
    "true",
    "false",
    "null",
    "undefined",
    "self",
    "pub",
    "fn",
    "use",
    "mut",
    "impl",
    "struct",
    "if",
    "else",
    "for",
    "while",
    "the",
    "and",
    "this",
    "new",
    "type",
    "string",
    "number",
    "void",
    "async",
    "await",
    "def",
    "class",
    "none",
    "some",
    "ok",
    "err",
    "match",
    "crate",
    "super",
    "static",
    "public",
    "private",
    "int",
    "end",
    "local",
    "then",
    "do",
    "is",
    "in",
    "of",
    "to",
    "be",
    "it",
    "as",
    "or",
    "not",
];

#[derive(Clone, Debug)]
pub struct Sym {
    pub name: String,
    pub kind: &'static str,
    pub start: usize,
    pub end: usize,
    indent: usize,
}

struct FileEntry {
    rel: String,
    mtime: SystemTime,
    size: u64,
    symbols: Vec<Sym>,
    terms: Vec<String>,
}

pub struct WorkspaceIndex {
    root: PathBuf,
    files: Vec<FileEntry>,
    bm25: Bm25Index,
    names: HashMap<String, Vec<(usize, usize)>>,
    refreshed: Option<Instant>,
}

#[derive(Clone, Debug)]
pub struct LocateHit {
    pub path: String,
    pub name: Option<String>,
    pub kind: &'static str,
    pub start: usize,
    pub end: usize,
    pub score: f64,
    pub matched: Vec<String>,
}

/* ------------------------------------------------------------------ */
/* Outline                                                             */
/* ------------------------------------------------------------------ */

struct Pattern {
    re: Regex,
    kind: &'static str,
}

fn pats(list: &[(&str, &'static str)]) -> Vec<Pattern> {
    list.iter()
        .filter_map(|(re, kind)| Regex::new(re).ok().map(|re| Pattern { re, kind }))
        .collect()
}

fn patterns(lang: Lang) -> &'static [Pattern] {
    static JS: OnceLock<Vec<Pattern>> = OnceLock::new();
    static RS: OnceLock<Vec<Pattern>> = OnceLock::new();
    static PY: OnceLock<Vec<Pattern>> = OnceLock::new();
    static C: OnceLock<Vec<Pattern>> = OnceLock::new();
    static LUA: OnceLock<Vec<Pattern>> = OnceLock::new();
    static CSS: OnceLock<Vec<Pattern>> = OnceLock::new();
    match lang {
        Lang::Js | Lang::Markup => JS.get_or_init(|| {
            pats(&[
                (r"^(\s*)(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s*([A-Za-z_$][\w$]*)", "function"),
                (r"^(\s*)(?:export\s+)?(?:default\s+)?(?:abstract\s+)?class\s+([A-Za-z_$][\w$]*)", "class"),
                (r"^(\s*)(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*(?::[^=]{0,80})?=\s*(?:async\s+)?(?:function\b|\([^)]*\)\s*(?::[^=]{0,60})?=>|[A-Za-z_$][\w$]*\s*=>|use[A-Z]\w*\(|memo\(|forwardRef\(|React\.memo\()", "function"),
                (r"^(\s*)(?:export\s+)?(?:declare\s+)?(?:interface|type|enum)\s+([A-Za-z_$][\w$]*)", "type"),
                (r"^(\s+)(?:(?:public|private|protected|static|readonly|async|override|get|set)\s+)*([A-Za-z_$][\w$]*)\s*\([^)]*\)\s*(?::\s*[^={]{1,80})?\{\s*$", "method"),
            ])
        }),
        Lang::Rust => RS.get_or_init(|| {
            pats(&[
                (r#"^(\s*)(?:pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?(?:extern\s+"[^"]*"\s+)?fn\s+([A-Za-z_]\w*)"#, "function"),
                (r"^(\s*)(?:pub(?:\([^)]*\))?\s+)?(?:struct|enum|trait|union|type)\s+([A-Za-z_]\w*)", "type"),
                (r"^(\s*)(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_]\w*)\s*\{", "module"),
                (r"^(\s*)impl(?:<[^>]*>)?\s+(?:[\w:<>, ]+?\s+for\s+)?([A-Za-z_]\w*)", "impl"),
                (r"^(\s*)macro_rules!\s*([A-Za-z_]\w*)", "macro"),
            ])
        }),
        Lang::Python => PY.get_or_init(|| {
            pats(&[
                (r"^(\s*)(?:async\s+)?def\s+([A-Za-z_]\w*)", "function"),
                (r"^(\s*)class\s+([A-Za-z_]\w*)", "class"),
                (r"^(\s*)(?:static\s+)?func\s+([A-Za-z_]\w*)", "function"),
            ])
        }),
        Lang::C => C.get_or_init(|| {
            pats(&[
                (r"^(\s*)(?:public\s+|private\s+|internal\s+|export\s+)?(?:abstract\s+|sealed\s+|static\s+|data\s+)*(?:class|struct|namespace|interface|enum|object)\s+([A-Za-z_]\w*)", "type"),
                (r"^(\s*)func\s+(?:\([^)]*\)\s*)?([A-Za-z_]\w*)", "function"),
                (r"^(\s*)fun\s+(?:<[^>]*>\s*)?([A-Za-z_]\w*)", "function"),
                (r"^(\s+)(?:(?:public|private|protected|internal|static|virtual|override|async|final|abstract|synchronized)\s+)+[\w<>\[\],.? ]+\s+([A-Za-z_]\w*)\s*\(", "method"),
                (r"^()(?:static\s+|inline\s+|extern\s+)*[A-Za-z_][\w\s\*&:<>,]*?\b([A-Za-z_]\w*)\s*\([^;]*$", "function"),
            ])
        }),
        Lang::Lua => LUA.get_or_init(|| {
            pats(&[
                (r"^(\s*)(?:local\s+)?function\s+([\w.:]+)", "function"),
                (r"^(\s*)(?:local\s+)?([\w.]+)\s*=\s*function\b", "function"),
            ])
        }),
        Lang::Css | Lang::Scss => CSS.get_or_init(|| pats(&[(r"^()([.#][A-Za-z_][\w-]*)[^{;]*\{", "rule")])),
        _ => &[],
    }
}

const NOT_NAMES: &[&str] = &[
    "if", "for", "while", "switch", "catch", "return", "function", "else", "with", "do", "try",
    "new", "typeof", "sizeof", "await", "match", "loop", "defer", "go",
];

fn indent_of(line: &str) -> usize {
    line.chars()
        .take_while(|c| c.is_whitespace())
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

pub fn outline(path: &str, text: &str) -> Vec<Sym> {
    let pats = patterns(language_for(path));
    if pats.is_empty() {
        return Vec::new();
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut syms: Vec<Sym> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.len() > 400 {
            continue;
        }
        for p in pats {
            let Some(caps) = p.re.captures(line) else {
                continue;
            };
            let Some(name) = caps.get(2).map(|m| m.as_str()) else {
                continue;
            };
            if NOT_NAMES.contains(&name) {
                continue;
            }
            syms.push(Sym {
                name: name.to_string(),
                kind: p.kind,
                start: i + 1,
                end: i + 1,
                indent: caps.get(1).map(|m| indent_of(m.as_str())).unwrap_or(0),
            });
            break;
        }
    }
    let mut last = lines.len();
    while last > 0 && lines[last - 1].trim().is_empty() {
        last -= 1;
    }
    for i in 0..syms.len() {
        let mut end = last.max(syms[i].start);
        for j in i + 1..syms.len() {
            if syms[j].indent <= syms[i].indent {
                end = syms[j].start.saturating_sub(1).max(syms[i].start);
                break;
            }
        }
        while end > syms[i].start && lines.get(end - 1).is_some_and(|l| l.trim().is_empty()) {
            end -= 1;
        }
        syms[i].end = end;
    }
    syms.truncate(400);
    syms
}

/* ------------------------------------------------------------------ */
/* Index                                                               */
/* ------------------------------------------------------------------ */

fn name_terms(name: &str) -> Vec<String> {
    let mut out: Vec<String> = split_identifier(name.trim_start_matches(['.', '#']))
        .into_iter()
        .map(|t| t.to_lowercase())
        .collect();
    out.push(name.to_lowercase());
    out
}

fn analyze(root: &Path, rel: String, mtime: SystemTime, size: u64) -> Option<FileEntry> {
    let text = std::fs::read_to_string(root.join(&rel)).ok()?;
    let symbols = outline(&rel, &text);
    let mut terms: Vec<String> = Vec::new();
    let stemless = rel.rsplit_once('.').map(|(s, _)| s).unwrap_or(&rel);
    let path_terms: Vec<String> = stemless
        .split(['/', '\\'])
        .flat_map(name_terms)
        .filter(|t| t.len() >= 2)
        .collect();
    for _ in 0..3 {
        terms.extend(path_terms.iter().cloned());
    }
    for sym in &symbols {
        let n = name_terms(&sym.name);
        terms.extend(n.iter().cloned());
        terms.extend(n);
    }
    let mut freq: HashMap<String, usize> = HashMap::new();
    for t in tokenize(&text) {
        if t.len() >= 3
            && !CODE_NOISE.contains(&t.as_str())
            && !t.bytes().all(|b| b.is_ascii_digit())
        {
            *freq.entry(t).or_insert(0) += 1;
        }
    }
    let mut vocab: Vec<(String, usize)> = freq.into_iter().collect();
    vocab.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    terms.extend(vocab.into_iter().take(MAX_VOCAB).map(|(t, _)| t));
    Some(FileEntry {
        rel,
        mtime,
        size,
        symbols,
        terms: with_stems(terms),
    })
}

fn walk(root: &Path) -> Vec<(String, SystemTime, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    let mut dirs = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        dirs += 1;
        if dirs > MAX_WALK_DIRS || out.len() >= MAX_FILES {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < MAX_DEPTH
                    && !name.starts_with('.')
                    && !SKIP_DIRS.contains(&name.as_str())
                {
                    stack.push((entry.path(), depth + 1));
                }
                continue;
            }
            if !kind.is_file()
                || matches!(language_for(&name), Lang::None | Lang::Prose | Lang::Json)
            {
                continue;
            }
            if name.ends_with(".min.js") || name.ends_with(".d.ts") || name.contains(".bundle.") {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.len() > MAX_FILE_BYTES {
                continue;
            }
            let Ok(mtime) = meta.modified() else { continue };
            let Ok(rel) = entry
                .path()
                .strip_prefix(root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
            else {
                continue;
            };
            out.push((rel, mtime, meta.len()));
        }
    }
    out
}

impl WorkspaceIndex {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            files: Vec::new(),
            bm25: Bm25Index::new(),
            names: HashMap::new(),
            refreshed: None,
        }
    }

    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    pub fn symbol_count(&self) -> usize {
        self.files.iter().map(|f| f.symbols.len()).sum()
    }

    fn refresh(&mut self, force: bool) {
        if !force && self.refreshed.is_some_and(|t| t.elapsed() < REFRESH_EVERY) {
            return;
        }
        let listing = walk(&self.root);
        let mut old: HashMap<String, FileEntry> = std::mem::take(&mut self.files)
            .into_iter()
            .map(|f| (f.rel.clone(), f))
            .collect();
        let mut changed = self.refreshed.is_none();
        let mut next = Vec::with_capacity(listing.len());
        for (rel, mtime, size) in listing {
            match old.remove(&rel) {
                Some(f) if f.mtime == mtime && f.size == size => next.push(f),
                _ => {
                    changed = true;
                    if let Some(f) = analyze(&self.root, rel, mtime, size) {
                        next.push(f);
                    }
                }
            }
        }
        if !old.is_empty() {
            changed = true;
        }
        self.files = next;
        if changed {
            let mut bm25 = Bm25Index::new();
            let mut names: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
            for (i, f) in self.files.iter().enumerate() {
                bm25.add(i, &f.terms);
                for (j, s) in f.symbols.iter().enumerate() {
                    names.entry(s.name.to_lowercase()).or_default().push((i, j));
                }
            }
            self.bm25 = bm25;
            self.names = names;
        }
        self.refreshed = Some(Instant::now());
    }

    /// Where a name is defined anywhere in the workspace.
    pub fn definitions(&self, name: &str) -> Vec<(String, Sym)> {
        self.names
            .get(&name.to_lowercase())
            .map(|list| {
                list.iter()
                    .filter_map(|(f, s)| {
                        let file = self.files.get(*f)?;
                        Some((file.rel.clone(), file.symbols.get(*s)?.clone()))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Ranked symbols (or files) for a query, plus the text of every stage-2 file.
    /// `prefer` paths are always included in stage 2.
    pub fn locate(
        &self,
        query: &str,
        limit: usize,
        prefer: &[String],
    ) -> (Vec<LocateHit>, HashMap<String, String>) {
        let terms = query_terms(query);
        let mut texts: HashMap<String, String> = HashMap::new();
        if terms.is_empty() || self.files.is_empty() {
            return (Vec::new(), texts);
        }
        let cs = concepts(&terms);
        let flat = flat_terms(&cs);
        let mut stage1: Vec<(usize, f64)> = self.bm25.search(&flat);
        stage1.sort_by(|a, b| b.1.total_cmp(&a.1));
        stage1.truncate(STAGE1_FILES);
        for p in prefer {
            let normal = p.replace('\\', "/");
            if let Some(i) = self
                .files
                .iter()
                .position(|f| normal.ends_with(&f.rel) || f.rel.ends_with(&normal))
            {
                if !stage1.iter().any(|(j, _)| *j == i) {
                    let top = stage1.first().map(|s| s.1).unwrap_or(1.0);
                    stage1.insert(0, (i, top));
                }
            }
        }
        let best = stage1.first().map(|s| s.1).unwrap_or(1.0).max(f64::EPSILON);

        let mut hits: Vec<LocateHit> = Vec::new();
        for (fi, fscore) in &stage1 {
            let Some(file) = self.files.get(*fi) else {
                continue;
            };
            let Ok(text) = std::fs::read_to_string(self.root.join(&file.rel)) else {
                continue;
            };
            let lines: Vec<&str> = text.lines().collect();
            let file_share = fscore / best;
            let mut any = false;
            for sym in &file.symbols {
                let name_set: HashSet<String> =
                    with_stems(name_terms(&sym.name)).into_iter().collect();
                let body_end = sym.end.min(sym.start + 400).min(lines.len());
                let body = lines
                    .get(sym.start.saturating_sub(1)..body_end)
                    .map(|b| b.join("\n"))
                    .unwrap_or_default();
                let body_set: HashSet<String> = with_stems(tokenize(&body)).into_iter().collect();
                let mut name_hits = Vec::new();
                let mut body_hits = Vec::new();
                for c in &cs {
                    if c.variants.iter().any(|v| name_set.contains(v)) {
                        name_hits.push(c.term.clone());
                    } else if c.variants.iter().any(|v| body_set.contains(v)) {
                        body_hits.push(c.term.clone());
                    }
                }
                if name_hits.is_empty() && body_hits.len() < 2 {
                    continue;
                }
                let exact = terms.iter().any(|t| t.eq_ignore_ascii_case(&sym.name));
                let score = file_share * 2.0
                    + name_hits.len() as f64 * 3.0
                    + body_hits.len() as f64
                    + if exact { 4.0 } else { 0.0 };
                any = true;
                let mut matched = name_hits;
                matched.extend(body_hits);
                hits.push(LocateHit {
                    path: file.rel.clone(),
                    name: Some(sym.name.clone()),
                    kind: sym.kind,
                    start: sym.start,
                    end: sym.end,
                    score: (score * 100.0).round() / 100.0,
                    matched,
                });
            }
            if !any && file_share >= 0.5 {
                hits.push(LocateHit {
                    path: file.rel.clone(),
                    name: None,
                    kind: "file",
                    start: 1,
                    end: lines.len().max(1),
                    score: (file_share * 2.0 * 100.0).round() / 100.0,
                    matched: Vec::new(),
                });
            }
            texts.insert(file.rel.clone(), text);
        }
        hits.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then(a.path.cmp(&b.path))
                .then(a.start.cmp(&b.start))
        });
        hits.truncate(limit.max(1));
        (hits, texts)
    }
}

static INDEXES: Mutex<Option<HashMap<PathBuf, WorkspaceIndex>>> = Mutex::new(None);

/// Run `f` against the (refreshed) index for `root`.
pub fn with_index<R>(root: &Path, f: impl FnOnce(&WorkspaceIndex) -> R) -> R {
    index_for(root, false, f)
}

/// Like [`with_index`], but re-checks every file now (no refresh throttle):
/// for tools that are about to change code (rename) or must see edits made
/// a moment ago.
pub fn with_fresh_index<R>(root: &Path, f: impl FnOnce(&WorkspaceIndex) -> R) -> R {
    index_for(root, true, f)
}

fn index_for<R>(root: &Path, force: bool, f: impl FnOnce(&WorkspaceIndex) -> R) -> R {
    let mut guard = INDEXES.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    let key = root.to_path_buf();
    if !map.contains_key(&key) && map.len() >= MAX_INDEXES {
        if let Some(evict) = map.keys().next().cloned() {
            map.remove(&evict);
        }
    }
    let index = map
        .entry(key.clone())
        .or_insert_with(|| WorkspaceIndex::new(key));
    index.refresh(force);
    f(index)
}

/* ------------------------------------------------------------------ */
/* Graph + workspace accessors (guide graph.js)                        */
/* ------------------------------------------------------------------ */

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallSite {
    pub path: String,
    pub line: usize,
    pub text: String,
    /// Enclosing symbol, when the call sits inside one.
    pub within: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Callee {
    pub name: String,
    pub path: String,
    pub line: usize,
}

/// A symbol, or a whole file without symbols (`end` 0), that search can rank.
#[derive(Clone, Debug)]
pub struct ChunkRef {
    pub path: String,
    pub name: Option<String>,
    pub kind: &'static str,
    pub start: usize,
    pub end: usize,
    pub stamp: u64,
}

const CALL_KEYWORDS: &[&str] = &[
    "if",
    "for",
    "while",
    "switch",
    "catch",
    "return",
    "function",
    "match",
    "loop",
    "typeof",
    "sizeof",
    "new",
    "await",
    "async",
    "super",
    "self",
    "Some",
    "Ok",
    "Err",
    "None",
    "Box",
    "Vec",
    "String",
    "format",
    "println",
    "vec",
    "assert",
    "assert_eq",
    "require",
    "import",
    "export",
    "console",
];

impl WorkspaceIndex {
    /// Every indexed file, project-relative.
    pub fn file_paths(&self) -> Vec<String> {
        self.files.iter().map(|f| f.rel.clone()).collect()
    }

    /// Every symbol (and every file without one) as a rankable chunk, with a
    /// stamp that changes whenever its file does (embedding cache keys).
    pub fn chunks(&self) -> Vec<ChunkRef> {
        let mut out = Vec::new();
        for f in &self.files {
            let nanos = f
                .mtime
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            let stamp = nanos ^ f.size.rotate_left(32);
            if f.symbols.is_empty() {
                out.push(ChunkRef {
                    path: f.rel.clone(),
                    name: None,
                    kind: "file",
                    start: 1,
                    end: 0,
                    stamp,
                });
                continue;
            }
            for s in &f.symbols {
                out.push(ChunkRef {
                    path: f.rel.clone(),
                    name: Some(s.name.clone()),
                    kind: s.kind,
                    start: s.start,
                    end: s.end,
                    stamp,
                });
            }
        }
        out
    }

    pub fn outline_of(&self, rel: &str) -> Option<Vec<Sym>> {
        let normal = rel.replace('\\', "/");
        self.files
            .iter()
            .find(|f| f.rel == normal)
            .map(|f| f.symbols.clone())
    }

    /// Where `name(` is called, across the workspace (definitions excluded).
    pub fn callers(&self, name: &str, limit: usize) -> Vec<CallSite> {
        let Ok(re) = Regex::new(&format!(
            r"(?:^|[^\w$.])(?:\w+\.)?{}\s*(?:::<[^>]*>)?\(",
            regex::escape(name)
        )) else {
            return Vec::new();
        };
        let lower = name.to_lowercase();
        let mut out = Vec::new();
        for file in &self.files {
            if out.len() >= limit {
                break;
            }
            let Ok(text) = std::fs::read_to_string(self.root.join(&file.rel)) else {
                continue;
            };
            if !text.contains(name) {
                continue;
            }
            for (i, line) in text.lines().enumerate() {
                if !re.is_match(line) {
                    continue;
                }
                let n = i + 1;
                let defined_here = file
                    .symbols
                    .iter()
                    .any(|s| s.start == n && s.name.to_lowercase() == lower);
                if defined_here {
                    continue;
                }
                let within = file
                    .symbols
                    .iter()
                    .filter(|s| s.start <= n && s.end >= n)
                    .max_by_key(|s| s.start)
                    .map(|s| s.name.clone());
                out.push(CallSite {
                    path: file.rel.clone(),
                    line: n,
                    text: line.trim().chars().take(160).collect(),
                    within,
                });
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }

    /// What a symbol calls that is defined somewhere in the workspace.
    pub fn callees(&self, rel: &str, name: &str, limit: usize) -> Vec<Callee> {
        let normal = rel.replace('\\', "/");
        let Some(file) = self.files.iter().find(|f| f.rel == normal) else {
            return Vec::new();
        };
        let Some(sym) = file.symbols.iter().find(|s| s.name == name) else {
            return Vec::new();
        };
        let Ok(text) = std::fs::read_to_string(self.root.join(&file.rel)) else {
            return Vec::new();
        };
        let Ok(re) = Regex::new(r"([A-Za-z_$][\w$]*)\s*(?:::<[^>]*>)?\(") else {
            return Vec::new();
        };
        let body: Vec<&str> = text
            .lines()
            .skip(sym.start)
            .take(sym.end.saturating_sub(sym.start))
            .collect();
        let mut out: Vec<Callee> = Vec::new();
        for line in body {
            for caps in re.captures_iter(line) {
                let called = &caps[1];
                if called == name
                    || CALL_KEYWORDS.contains(&called)
                    || out.iter().any(|c| c.name == called)
                {
                    continue;
                }
                if let Some((path, def)) = self.definitions(called).into_iter().next() {
                    out.push(Callee {
                        name: def.name.clone(),
                        path,
                        line: def.start,
                    });
                    if out.len() >= limit {
                        return out;
                    }
                }
            }
        }
        out
    }
}

/// Pulsar fuzzy-finder style scoring: query characters in order (case-insensitive),
/// rewarded for consecutive runs, segment starts (after / _ - . or a camel hump)
/// and for landing in the file name; shorter paths win ties.
pub fn fuzzy_score(query: &str, path: &str) -> Option<(f64, Vec<usize>)> {
    let q: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .collect();
    if q.is_empty() {
        return Some((0.0, Vec::new()));
    }
    let chars: Vec<char> = path.chars().collect();
    let lower: Vec<char> = chars.iter().flat_map(|c| c.to_lowercase()).collect();
    if lower.len() != chars.len() {
        return None;
    }
    let base_start = path
        .rfind(['/', '\\'])
        .map(|i| path[..=i].chars().count())
        .unwrap_or(0);
    let score_from = |from: usize| -> Option<(f64, Vec<usize>)> {
        let mut positions = Vec::with_capacity(q.len());
        let mut at = from;
        for qc in &q {
            let found = (at..lower.len()).find(|&i| lower[i] == *qc)?;
            positions.push(found);
            at = found + 1;
        }
        let mut score = 0.0;
        for (k, &p) in positions.iter().enumerate() {
            score += 1.0;
            if k > 0 && positions[k - 1] + 1 == p {
                score += 2.0;
            }
            let prev = if p == 0 { '/' } else { chars[p - 1] };
            let boundary = matches!(prev, '/' | '\\' | '_' | '-' | '.' | ' ')
                || (chars[p].is_uppercase() && prev.is_lowercase());
            if boundary {
                score += 2.5;
            }
            if p >= base_start {
                score += 1.5;
            }
        }
        let span = positions.last().copied().unwrap_or(0) - positions.first().copied().unwrap_or(0);
        score -= span as f64 * 0.04;
        score -= chars.len() as f64 * 0.01;
        Some((score, positions))
    };
    // Prefer a match inside the file name; fall back to the whole path.
    match (score_from(base_start), score_from(0)) {
        (Some(a), Some(b)) => Some(if a.0 >= b.0 { a } else { b }),
        (a, b) => a.or(b),
    }
}
