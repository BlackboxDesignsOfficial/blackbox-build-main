//! Training sets (knowledge packs in the code): JSON files of the six memory
//! kinds, tagged and sourced, some carrying an enforceable pattern. Teaching a
//! set writes its entries into symbolic memory in one pass; teaching it again
//! keeps what is unchanged and drops what the set no longer has.
//!
//! Sets live in `<app data>/knowledge-packs/*.json`. The built-in set is the
//! `core` lessons. Your own documentation and examples come in directly
//! (`import_docs`): each subfolder of a folder becomes a set, every readable
//! file becomes passages (prose by section, code blocks and example files as
//! patterns), the set is taught, and memory's vectors are filled in the
//! background so recall finds its passages by meaning as well as by words.
//! Removing a set deletes its file and the lessons it wrote into memory.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::neuro_memory::{with_memory, PackItem};

const MIN_ENTRY_CHARS: usize = 40;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackEntry {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "type", default = "insight")]
    pub kind: String,
    pub content: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub metadata: serde_json::Map<String, serde_json::Value>,
}

fn insight() -> String {
    "insight".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pack {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub entries: Vec<PackEntry>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackSummary {
    pub name: String,
    pub title: String,
    pub source: String,
    pub entries: usize,
    pub enforced: usize,
    pub builtin: bool,
    pub file: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeachResult {
    pub pack: String,
    pub added: usize,
    pub confirmed: usize,
    pub skipped: usize,
    /// Entries an earlier version of the set taught that it no longer has.
    pub removed: usize,
}

/// A training set taken off the list, and how many of its lessons left memory.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovedSet {
    pub pack: String,
    pub title: String,
    pub forgotten: usize,
}

/// One training set an import made (or replaced).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedSet {
    pub name: String,
    pub title: String,
    /// Entries in the set.
    pub passages: usize,
    /// Files read into it.
    pub files: usize,
    /// Files left out (binary, PDF, office, too large, unreadable).
    pub skipped: usize,
    pub added: usize,
    pub confirmed: usize,
    pub removed: usize,
    /// The set reached the passage cap; the rest of the folder was not read.
    pub capped: bool,
}

pub fn packs_dir() -> PathBuf {
    crate::paths::app_data_root().join("knowledge-packs")
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(60).collect()
}

fn core_pack() -> Pack {
    Pack {
        name: "core".into(),
        title: "Blackbox Build core lessons".into(),
        source: "built in".into(),
        version: 1,
        entries: crate::neuro_core_pack::PACK
            .iter()
            .enumerate()
            .map(|(i, (kind, content, tags))| PackEntry {
                id: format!("core_{i}"),
                kind: (*kind).into(),
                content: (*content).into(),
                tags: tags.iter().map(|t| (*t).to_string()).collect(),
                metadata: serde_json::Map::new(),
            })
            .collect(),
    }
}

fn read_pack(path: &Path) -> Option<Pack> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut pack: Pack = serde_json::from_str(&text).ok()?;
    pack.entries.retain(|e| !e.content.trim().is_empty());
    if pack.entries.is_empty() {
        return None;
    }
    if pack.name.trim().is_empty() {
        pack.name = slug(&path.file_stem()?.to_string_lossy());
    }
    Some(pack)
}

fn summary(pack: &Pack, builtin: bool, file: Option<&Path>) -> PackSummary {
    PackSummary {
        name: pack.name.clone(),
        title: if pack.title.is_empty() {
            pack.name.clone()
        } else {
            pack.title.clone()
        },
        source: pack.source.clone(),
        entries: pack.entries.len(),
        enforced: pack
            .entries
            .iter()
            .filter(|e| e.metadata.get("pattern").and_then(|v| v.as_str()).is_some())
            .count(),
        builtin,
        file: file.map(|f| f.to_string_lossy().into_owned()),
    }
}

pub fn list() -> Vec<PackSummary> {
    let mut out = vec![summary(&core_pack(), true, None)];
    if let Ok(entries) = std::fs::read_dir(packs_dir()) {
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        files.sort();
        for f in files {
            if let Some(pack) = read_pack(&f) {
                out.push(summary(&pack, false, Some(&f)));
            }
        }
    }
    out
}

pub fn load(name: &str) -> Option<Pack> {
    locate(name)
        .map(|(pack, _)| pack)
        .or_else(|| (name == "core").then(core_pack))
}

/// The on-disk set for `name`, never the built-in core lessons.
fn locate(name: &str) -> Option<(Pack, PathBuf)> {
    if name.trim().is_empty() || name == "core" {
        return None;
    }
    let dir = packs_dir();
    let direct = dir.join(format!("{}.json", slug(name)));
    if let Some(pack) = read_pack(&direct) {
        if pack.name != "core" && (pack.name == name || slug(&pack.name) == slug(name)) {
            return Some((pack, direct));
        }
    }
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find_map(|path| {
            if path.extension().is_some_and(|x| x == "json") {
                read_pack(&path)
                    .filter(|pack| pack.name == name && pack.name != "core")
                    .map(|pack| (pack, path))
            } else {
                None
            }
        })
}

/// Delete a taught training set: its file, the lessons it wrote, and its profile.
/// The built-in core set has no file and cannot be removed.
pub fn remove(name: &str) -> Result<RemovedSet, String> {
    let (pack, file) =
        locate(name).ok_or_else(|| format!("no training set named {}", name.trim()))?;
    let forgotten = with_memory(|m| m.forget_pack(&pack.name))?;
    std::fs::remove_file(&file).map_err(|e| format!("remove training set: {e}"))?;
    crate::neuro_profile::forget(&format!("pack:{}", pack.name));
    Ok(RemovedSet {
        title: if pack.title.is_empty() {
            pack.name.clone()
        } else {
            pack.title.clone()
        },
        pack: pack.name,
        forgotten,
    })
}

fn save(pack: &Pack) -> Result<PathBuf, String> {
    let dir = packs_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("packs folder: {e}"))?;
    let file = dir.join(format!("{}.json", slug(&pack.name)));
    let text = serde_json::to_string_pretty(pack).map_err(|e| e.to_string())?;
    std::fs::write(&file, text).map_err(|e| format!("write pack: {e}"))?;
    Ok(file)
}

/// Import one pack file, or every pack JSON under a folder (depth 6).
pub fn import(path: &str) -> Result<Vec<PackSummary>, String> {
    let p = PathBuf::from(path.trim().trim_matches('"'));
    let mut files: Vec<PathBuf> = Vec::new();
    if p.is_file() {
        files.push(p.clone());
    } else if p.is_dir() {
        let mut stack = vec![(p.clone(), 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in entries.flatten() {
                let path = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                if path.is_dir() {
                    if depth < 6 && !name.starts_with('.') && name != "node_modules" {
                        stack.push((path, depth + 1));
                    }
                } else if name.ends_with(".json")
                    && !matches!(
                        name.as_str(),
                        "package.json" | "package-lock.json" | "tsconfig.json"
                    )
                {
                    files.push(path);
                }
            }
        }
    } else {
        return Err(format!("{} is not a file or folder", p.display()));
    }
    let mut out = Vec::new();
    for f in files {
        if let Some(pack) = read_pack(&f) {
            let saved = save(&pack)?;
            out.push(summary(&pack, false, Some(&saved)));
        }
    }
    if out.is_empty() {
        return Err(
            "no training sets found (a training set is a JSON object with an \"entries\" array)"
                .into(),
        );
    }
    Ok(out)
}

fn clean(line: &str) -> String {
    let no_box: String = line
        .chars()
        .filter(|c| (*c as u32) < 0x2500 || (*c as u32) > 0x259f)
        .collect();
    no_box
        .trim()
        .trim_start_matches(['-', '*', '•', '>', '#'])
        .trim()
        .replace("**", "")
        .replace('`', "")
}

/// File glob for a pack's scope ("html", "text.html.basic", "css", "cleo" ...).
fn files_for_scope(scope: &str) -> Option<&'static str> {
    let s = scope.to_lowercase();
    let has = |w: &str| {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|p| p == w)
    };
    if has("html") || has("htm") || has("markup") {
        Some("*.{html,htm,xhtml}")
    } else if has("css") || has("scss") || has("less") || has("style") || has("styles") {
        Some("*.{css,scss,less}")
    } else if has("ts") || has("typescript") || has("tsx") {
        Some("*.{ts,tsx,mts,cts}")
    } else if has("js") || has("javascript") || has("script") || has("jsx") {
        Some("*.{js,mjs,cjs,jsx}")
    } else if has("cleo") || has("cleo5") || has("sanny") || has("scm") {
        Some("*.{txt,cs}")
    } else if has("rust") || has("rs") {
        Some("*.rs")
    } else if has("python") || has("py") {
        Some("*.py")
    } else if has("lua") || has("luau") {
        Some("*.{lua,luau}")
    } else {
        None
    }
}

/// A pack rule with a pattern is only machine-checked on the files its scope
/// names. Packs say "scope": "html"; the rule engine reads "files": a glob.
/// Without a scope it can map, the rule stays advice (pattern dropped), so an
/// HTML rule is never enforced on a .js or .rs file.
fn scope_rule_files(meta: &mut serde_json::Map<String, serde_json::Value>) {
    if meta.contains_key("files") || !meta.contains_key("pattern") {
        return;
    }
    let scope = match meta.get("scope").or_else(|| meta.get("scopes")) {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    };
    match files_for_scope(&scope) {
        Some(glob) => {
            meta.insert("files".into(), serde_json::Value::String(glob.into()));
        }
        None => {
            meta.remove("pattern");
            meta.remove("polarity");
            meta.insert(
                "unenforced".into(),
                serde_json::Value::String("no file scope".into()),
            );
        }
    }
}

pub fn teach(name: &str) -> Result<TeachResult, String> {
    let pack = load(name).ok_or_else(|| format!("no pack named {name}"))?;
    teach_pack(&pack)
}

/// Teach a set: every entry into memory in one pass. A reworded entry (same id)
/// replaces its old wording, and what an earlier version taught beyond the set's
/// current entries is removed.
fn teach_pack(pack: &Pack) -> Result<TeachResult, String> {
    // A set made from a folder gets that folder's profile, so recall can weigh its
    // lessons by how much its examples resemble the current project.
    let source = Path::new(pack.source.trim());
    if source.is_dir() {
        let _ = crate::neuro_profile::observe_as(source, &format!("pack:{}", pack.name));
    }
    let items: Vec<PackItem> = pack
        .entries
        .iter()
        .map(|e| {
            let mut tags = e.tags.clone();
            tags.push(pack.name.clone());
            let mut metadata = e.metadata.clone();
            scope_rule_files(&mut metadata);
            PackItem {
                kind: e.kind.clone(),
                content: e.content.clone(),
                tags,
                metadata,
                knowledge_id: e.id.clone(),
            }
        })
        .collect();
    let taught = with_memory(|m| m.replace_pack(&pack.name, items))?;
    Ok(TeachResult {
        pack: pack.name.clone(),
        added: taught.added,
        confirmed: taught.confirmed,
        skipped: taught.skipped,
        removed: taught.removed,
    })
}

/* ------------------------------------------------------------------ */
/* Importing documentation and examples                                */
/* ------------------------------------------------------------------ */

/// Entries one imported set holds at most (memory keeps 20,000 in all).
const IMPORT_MAX_ENTRIES: usize = 2500;
/// A passage: long enough to stand on its own, short enough to embed and recall precisely.
const PASSAGE_CHARS: usize = 900;
const IMPORT_MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const IMPORT_MAX_DEPTH: usize = 8;
/// Pieces of one example file at most (the start of a file says the most).
const CODE_PIECES_PER_FILE: usize = 8;

fn skip_dir(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "node_modules"
                | "dist"
                | "build"
                | "target"
                | "out"
                | "bin"
                | "obj"
                | "__pycache__"
                | "venv"
        )
}

/// Never read as text: media, archives, binaries, fonts, office files and PDFs.
fn skip_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "package-lock.json"
            | "pnpm-lock.yaml"
            | "yarn.lock"
            | "cargo.lock"
            | "thumbs.db"
            | "desktop.ini"
    ) || lower.ends_with(".min.js")
        || lower.ends_with(".min.css")
    {
        return true;
    }
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    matches!(
        ext,
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "bmp"
            | "ico"
            | "icns"
            | "webp"
            | "avif"
            | "tif"
            | "tiff"
            | "psd"
            | "xcf"
            | "kra"
            | "mp3"
            | "wav"
            | "ogg"
            | "flac"
            | "m4a"
            | "aac"
            | "mp4"
            | "m4v"
            | "mkv"
            | "avi"
            | "mov"
            | "webm"
            | "zip"
            | "7z"
            | "rar"
            | "gz"
            | "tgz"
            | "bz2"
            | "xz"
            | "zst"
            | "tar"
            | "exe"
            | "dll"
            | "so"
            | "dylib"
            | "bin"
            | "dat"
            | "iso"
            | "img"
            | "msi"
            | "cab"
            | "pdb"
            | "obj"
            | "o"
            | "a"
            | "lib"
            | "class"
            | "jar"
            | "pyc"
            | "pyo"
            | "wasm"
            | "ttf"
            | "otf"
            | "woff"
            | "woff2"
            | "eot"
            | "pdf"
            | "doc"
            | "docx"
            | "xls"
            | "xlsx"
            | "ppt"
            | "pptx"
            | "odt"
            | "ods"
            | "odp"
            | "epub"
            | "db"
            | "sqlite"
            | "sqlite3"
            | "map"
    )
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TextKind {
    Prose,
    Html,
    Code,
}

fn text_kind(rel: &str) -> TextKind {
    let ext = rel
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "md" | "markdown" | "mdx" | "txt" | "text" | "rst" | "adoc" | "asciidoc" | "org"
        | "wiki" => TextKind::Prose,
        "html" | "htm" | "xhtml" => TextKind::Html,
        _ => TextKind::Code,
    }
}

/// Every readable file under `dir` (depth-limited), as (absolute, relative) paths; also how many were left out.
fn domain_files(dir: &Path, depth_limit: usize) -> (Vec<(PathBuf, String)>, usize) {
    let mut files = Vec::new();
    let mut skipped = 0usize;
    let mut stack = vec![(dir.to_path_buf(), String::new(), 0usize)];
    while let Some((at, rel, depth)) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&at) else {
            continue;
        };
        let mut items: Vec<_> = read.flatten().collect();
        items.sort_by_key(|e| e.file_name());
        for e in items {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            let r = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() {
                if depth < depth_limit && !skip_dir(&name) {
                    stack.push((path, r, depth + 1));
                }
            } else if meta.len() > 0 && !name.starts_with('.') {
                if skip_file(&name) || meta.len() > IMPORT_MAX_FILE_BYTES {
                    skipped += 1;
                } else {
                    files.push((path, r));
                }
            }
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    (files, skipped)
}

/// The sets a folder holds: each subfolder is one, files lying next to the
/// subfolders form one named after the folder, and a folder without
/// subfolders is a single set.
fn domains(root: &Path) -> Vec<(String, PathBuf, usize)> {
    let name_of = |p: &Path| {
        p.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "documents".into())
    };
    let mut subdirs: Vec<PathBuf> = std::fs::read_dir(root)
        .map(|r| {
            r.flatten()
                .filter(|e| e.metadata().is_ok_and(|m| m.is_dir()))
                .filter(|e| !skip_dir(&e.file_name().to_string_lossy()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    subdirs.sort();
    if subdirs.is_empty() {
        return vec![(name_of(root), root.to_path_buf(), IMPORT_MAX_DEPTH)];
    }
    let mut out = vec![(name_of(root), root.to_path_buf(), 0)];
    out.extend(
        subdirs
            .into_iter()
            .map(|d| (name_of(&d), d, IMPORT_MAX_DEPTH)),
    );
    out
}

/// HTML as text: markup, scripts and styles dropped; headings, list items and code kept.
pub(crate) fn html_to_text(html: &str) -> String {
    use regex::Regex;
    use std::sync::LazyLock;
    static DROP: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            "<!--.*?-->",
            "<script\\b.*?</script\\s*>",
            "<style\\b.*?</style\\s*>",
            "<noscript\\b.*?</noscript\\s*>",
            "<template\\b.*?</template\\s*>",
            "<svg\\b.*?</svg\\s*>",
            "<iframe\\b.*?</iframe\\s*>",
        ]
        .iter()
        .filter_map(|p| Regex::new(&format!("(?is){p}")).ok())
        .collect()
    });
    static PRE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new("(?is)<pre\\b[^>]*>(.*?)</pre\\s*>").ok());
    static CODE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new("(?is)<code\\b[^>]*>(.*?)</code\\s*>").ok());
    static HEAD: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new("(?i)<h([1-6])\\b[^>]*>").ok());
    static ITEM: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new("(?i)<li\\b[^>]*>").ok());
    static BREAK: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new("(?i)<(br|hr)\\b[^>]*>|</(p|div|section|article|h[1-6]|li|ul|ol|table|tr|blockquote|dd|dt|header|footer|main|nav)\\s*>").ok()
    });
    static CELL: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new("(?i)</t[dh]\\s*>").ok());
    static TAG: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new("(?s)<[^>]+>").ok());
    let mut t = html.to_string();
    for re in DROP.iter() {
        t = re.replace_all(&t, "").into_owned();
    }
    let strip = |s: &str| {
        TAG.as_ref()
            .map(|re| re.replace_all(s, "").into_owned())
            .unwrap_or_else(|| s.to_string())
    };
    if let Some(re) = PRE.as_ref() {
        t = re
            .replace_all(&t, |c: &regex::Captures| {
                format!("\n\n```\n{}\n```\n\n", strip(&c[1]))
            })
            .into_owned();
    }
    if let Some(re) = CODE.as_ref() {
        t = re
            .replace_all(&t, |c: &regex::Captures| format!("`{}`", strip(&c[1])))
            .into_owned();
    }
    if let Some(re) = HEAD.as_ref() {
        t = re
            .replace_all(&t, |c: &regex::Captures| {
                format!("\n\n{} ", "#".repeat(c[1].parse::<usize>().unwrap_or(2)))
            })
            .into_owned();
    }
    if let Some(re) = ITEM.as_ref() {
        t = re.replace_all(&t, "\n- ").into_owned();
    }
    if let Some(re) = BREAK.as_ref() {
        t = re.replace_all(&t, "\n").into_owned();
    }
    if let Some(re) = CELL.as_ref() {
        t = re.replace_all(&t, " | ").into_owned();
    }
    decode_entities(&strip(&t))
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest[1..].find(';').map(|i| i + 1).filter(|i| *i <= 10);
        let decoded = end.and_then(|end| {
            let code = &rest[1..end];
            let ch = if let Some(hex) = code.strip_prefix("#x").or_else(|| code.strip_prefix("#X"))
            {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(dec) = code.strip_prefix('#') {
                dec.parse::<u32>().ok().and_then(char::from_u32)
            } else {
                match code.to_ascii_lowercase().as_str() {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some(' '),
                    "hellip" => Some('…'),
                    "mdash" => Some('—'),
                    "ndash" => Some('–'),
                    "copy" => Some('©'),
                    "reg" => Some('®'),
                    _ => None,
                }
            };
            ch.map(|c| (c, end))
        });
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A hard requirement, stated as one: imported prose is a rule only when it says so outright.
fn is_hard_rule(s: &str) -> bool {
    let lower = s.trim_start().to_lowercase();
    ["never ", "always ", "must ", "do not ", "don't ", "avoid "]
        .iter()
        .any(|w| lower.starts_with(w))
}

/// Up to `max` characters, cut at a line end when one is near.
fn cut_at_line(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max).collect();
    match head.rfind('\n') {
        Some(i) if i > max / 2 => head[..i].to_string(),
        _ => head,
    }
}

/// Collects a set's passages: de-duplicated, ids stable across imports (from the text).
struct Passages {
    set: String,
    entries: Vec<PackEntry>,
    seen: HashSet<String>,
}

impl Passages {
    fn new(set: &str) -> Self {
        Passages {
            set: set.to_string(),
            entries: Vec::new(),
            seen: HashSet::new(),
        }
    }

    fn full(&self) -> bool {
        self.entries.len() >= IMPORT_MAX_ENTRIES
    }

    fn push(&mut self, kind: &str, content: String, section: &str, file: &str) {
        let content = content.trim().to_string();
        if content.chars().count() < MIN_ENTRY_CHARS || self.full() {
            return;
        }
        let key: String = content
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !self.seen.insert(key) {
            return;
        }
        let mut tags: Vec<String> = section
            .split(|c: char| !c.is_alphanumeric())
            .chain(
                file.rsplit('/')
                    .next()
                    .unwrap_or("")
                    .split(|c: char| !c.is_alphanumeric()),
            )
            .map(str::to_lowercase)
            .filter(|t| t.len() >= 3 && !t.chars().all(|c| c.is_ascii_digit()))
            .take(5)
            .collect();
        tags.dedup();
        let mut metadata = serde_json::Map::new();
        metadata.insert("file".into(), serde_json::Value::String(file.to_string()));
        if !section.is_empty() {
            metadata.insert(
                "section".into(),
                serde_json::Value::String(section.to_string()),
            );
        }
        let id = format!(
            "{}-{:016x}",
            self.set,
            crate::neuro_vectors::fnv64(&[content.as_bytes()])
        );
        self.entries.push(PackEntry {
            id,
            kind: kind.into(),
            content,
            tags,
            metadata,
        });
    }

    /// Prose (Markdown, text, converted HTML): paragraphs by section; code blocks as patterns.
    fn prose(&mut self, rel: &str, text: &str) {
        let mut section = String::new();
        let mut para = String::new();
        let mut code: Option<String> = None;
        let flush = |me: &mut Passages, para: &mut String, section: &str| {
            let body = para.split_whitespace().collect::<Vec<_>>().join(" ");
            para.clear();
            if body.is_empty() {
                return;
            }
            let head = if section.is_empty() {
                String::new()
            } else {
                format!("{section}: ")
            };
            let room = PASSAGE_CHARS.saturating_sub(head.chars().count()).max(200);
            let mut piece = String::new();
            let mut out = Vec::new();
            for sentence in body.split_inclusive(['.', '!', '?']) {
                if !piece.is_empty() && piece.chars().count() + sentence.chars().count() > room {
                    out.push(std::mem::take(&mut piece));
                }
                piece.push_str(sentence);
            }
            if !piece.trim().is_empty() {
                out.push(piece);
            }
            for p in out {
                let p: String = p.trim().chars().take(room).collect();
                let kind = if is_hard_rule(&p) { "rule" } else { "insight" };
                me.push(kind, format!("{head}{p}"), section, rel);
            }
        };
        for raw in text.lines() {
            let t = raw.trim_end();
            if t.trim_start().starts_with("```") || t.trim_start().starts_with("~~~") {
                match code.take() {
                    Some(block) => {
                        let block = block.trim_matches('\n').to_string();
                        if !block.trim().is_empty() {
                            let label = if section.is_empty() {
                                format!("Example from {rel}")
                            } else {
                                format!("{section} (example)")
                            };
                            let room = PASSAGE_CHARS.saturating_sub(label.chars().count() + 10);
                            self.push(
                                "pattern",
                                format!("{label}:\n```\n{}\n```", cut_at_line(&block, room)),
                                &section,
                                rel,
                            );
                        }
                    }
                    None => {
                        flush(self, &mut para, &section);
                        code = Some(String::new());
                    }
                }
                continue;
            }
            if let Some(block) = code.as_mut() {
                block.push_str(raw);
                block.push('\n');
                continue;
            }
            let line = t.trim();
            let boxy = line
                .chars()
                .filter(|c| (*c as u32) >= 0x2500 && (*c as u32) <= 0x259f)
                .count();
            if boxy * 3 > line.chars().count().max(1) {
                continue;
            }
            if line.starts_with('#') {
                flush(self, &mut para, &section);
                section = clean(line).chars().take(80).collect();
                continue;
            }
            if line.is_empty()
                || line.starts_with("- ")
                || line.starts_with("* ")
                || line.starts_with("• ")
            {
                flush(self, &mut para, &section);
                if line.is_empty() {
                    continue;
                }
            }
            if !para.is_empty() {
                para.push(' ');
            }
            para.push_str(&clean(line));
        }
        if let Some(block) = code {
            para.push_str(&block);
        }
        flush(self, &mut para, &section);
    }

    /// Example and source files: pieces at blank lines, each a pattern named by its file.
    fn code(&mut self, rel: &str, text: &str) {
        let mut pieces: Vec<String> = Vec::new();
        let mut cur = String::new();
        for line in text.lines() {
            let blank = line.trim().is_empty();
            if blank && cur.chars().count() >= PASSAGE_CHARS / 2 {
                pieces.push(std::mem::take(&mut cur));
                continue;
            }
            if cur.chars().count() + line.chars().count() + 1 > PASSAGE_CHARS
                && !cur.trim().is_empty()
            {
                pieces.push(std::mem::take(&mut cur));
            }
            cur.push_str(line);
            cur.push('\n');
        }
        if !cur.trim().is_empty() {
            pieces.push(cur);
        }
        let total = pieces.len().min(CODE_PIECES_PER_FILE);
        for (i, piece) in pieces.into_iter().take(CODE_PIECES_PER_FILE).enumerate() {
            let label = if total > 1 {
                format!("Example {rel} (part {} of {total})", i + 1)
            } else {
                format!("Example {rel}")
            };
            let body = cut_at_line(piece.trim_matches('\n'), PASSAGE_CHARS);
            self.push("pattern", format!("{label}:\n{body}"), "", rel);
        }
    }

    fn file(&mut self, rel: &str, text: &str) {
        let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        match text_kind(rel) {
            TextKind::Prose => self.prose(rel, &text),
            TextKind::Html => self.prose(rel, &html_to_text(&text)),
            TextKind::Code => self.code(rel, &text),
        }
    }
}

/// A set's name from its folder: never the built-in `core`, and unique enough without ASCII letters.
fn set_name(title: &str) -> String {
    let s = slug(title);
    if s.is_empty() || s == "core" {
        format!(
            "set-{:08x}",
            crate::neuro_vectors::fnv64(&[title.as_bytes()]) as u32
        )
    } else {
        s
    }
}

fn imported(
    pack: &Pack,
    files: usize,
    skipped: usize,
    capped: bool,
    taught: &TeachResult,
) -> ImportedSet {
    ImportedSet {
        name: pack.name.clone(),
        title: if pack.title.is_empty() {
            pack.name.clone()
        } else {
            pack.title.clone()
        },
        passages: pack.entries.len(),
        files,
        skipped,
        added: taught.added,
        confirmed: taught.confirmed,
        removed: taught.removed,
        capped,
    }
}

/// Import documentation and examples straight into training sets and teach them:
/// a folder gives one set per subfolder (files lying next to the subfolders form
/// one named after the folder; a folder without subfolders is one set), a single
/// document gives one set, and training-set JSON files come in as they are.
/// Importing the same folder again replaces its sets. Memory's vectors are filled
/// in the background afterwards, so recall finds the passages by meaning too.
pub fn import_docs(path: &str) -> Result<Vec<ImportedSet>, String> {
    let p = PathBuf::from(path.trim().trim_matches('"'));
    let mut out = Vec::new();
    if p.is_file() {
        if let Some(pack) = p
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("json"))
            .then(|| read_pack(&p))
            .flatten()
        {
            save(&pack)?;
            let taught = teach_pack(&pack)?;
            out.push(imported(&pack, 1, 0, false, &taught));
        } else {
            let bytes = std::fs::read(&p).map_err(|e| format!("read {}: {e}", p.display()))?;
            if bytes.contains(&0) {
                return Err(format!("{} is not a text file", p.display()));
            }
            let title = p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "document".into());
            let name = set_name(&title);
            let mut passages = Passages::new(&name);
            let rel = p
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            passages.file(&rel, &String::from_utf8_lossy(&bytes));
            if passages.entries.is_empty() {
                return Err(format!("no usable passages in {}", p.display()));
            }
            let pack = Pack {
                name,
                title,
                source: p.to_string_lossy().into_owned(),
                version: 1,
                entries: passages.entries,
            };
            save(&pack)?;
            let taught = teach_pack(&pack)?;
            out.push(imported(&pack, 1, 0, false, &taught));
        }
    } else if p.is_dir() {
        for (title, dir, depth) in domains(&p) {
            let (files, mut skipped) = domain_files(&dir, depth);
            let name = set_name(&title);
            let mut passages = Passages::new(&name);
            let mut read = 0usize;
            for (abs, rel) in &files {
                if passages.full() {
                    break;
                }
                // A training set's own JSON comes in as it is.
                if rel.to_ascii_lowercase().ends_with(".json") {
                    if let Some(pack) = read_pack(abs) {
                        save(&pack)?;
                        let taught = teach_pack(&pack)?;
                        out.push(imported(&pack, 1, 0, false, &taught));
                        continue;
                    }
                }
                let Ok(bytes) = std::fs::read(abs) else {
                    skipped += 1;
                    continue;
                };
                if bytes.contains(&0) {
                    skipped += 1;
                    continue;
                }
                read += 1;
                passages.file(rel, &String::from_utf8_lossy(&bytes));
            }
            if passages.entries.is_empty() {
                continue;
            }
            let capped = passages.full();
            let pack = Pack {
                name,
                title,
                source: dir.to_string_lossy().into_owned(),
                version: 1,
                entries: passages.entries,
            };
            save(&pack)?;
            let taught = teach_pack(&pack)?;
            out.push(imported(&pack, read, skipped, capped, &taught));
        }
    } else {
        return Err(format!("{} is not a file or folder", p.display()));
    }
    if out.is_empty() {
        return Err(format!(
            "no readable documentation or examples in {}",
            p.display()
        ));
    }
    // Recall by meaning needs the passages' vectors: fill them in the background.
    crate::neuro_meaning::prime(None);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("neuro-packs-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn documents_become_passages_by_section_with_examples_as_patterns() {
        let mut p = Passages::new("cleo");
        p.file(
            "guide.md",
            "# Spawning cars\n\nA car is created with the model loaded first, then placed at a coordinate on the map.\n\nNever spawn a car before its model has finished loading in the streaming system.\n\n```\n0247: request_model #INFERNUS\n038B: load_requested_models\n```\n",
        );
        let kinds: Vec<(&str, &str)> = p
            .entries
            .iter()
            .map(|e| (e.kind.as_str(), e.content.as_str()))
            .collect();
        assert_eq!(kinds[0].0, "insight");
        assert!(
            kinds[0].1.starts_with("Spawning cars: A car is created"),
            "{}",
            kinds[0].1
        );
        assert_eq!(kinds[1].0, "rule");
        assert_eq!(kinds[2].0, "pattern");
        assert!(
            kinds[2]
                .1
                .starts_with("Spawning cars (example):\n```\n0247: request_model"),
            "{}",
            kinds[2].1
        );
        assert_eq!(
            p.entries[0]
                .metadata
                .get("section")
                .and_then(|v| v.as_str()),
            Some("Spawning cars")
        );
        // The same passage again (another file) is not a second entry; ids come from the text.
        let before = p.entries.len();
        p.file("copy.md", "# Spawning cars\n\nA car is created with the model loaded first, then placed at a coordinate on the map.\n");
        assert_eq!(p.entries.len(), before);
        assert!(p.entries[0].id.starts_with("cleo-"));

        let mut code = Passages::new("web");
        code.file("demo/spin.js", "// Spin the logo while the page loads\nfunction spin(el) {\n  el.animate([{ transform: 'rotate(0)' }, { transform: 'rotate(1turn)' }], { duration: 900, iterations: Infinity });\n}\n");
        assert_eq!(code.entries.len(), 1);
        assert_eq!(code.entries[0].kind, "pattern");
        assert!(code.entries[0]
            .content
            .starts_with("Example demo/spin.js:\n// Spin the logo"));
    }

    #[test]
    fn html_documentation_reads_as_text() {
        let t = html_to_text("<h2>Spawning</h2><p>Load &amp; place the car&#33;</p><pre><b>let</b> x = 1;</pre><script>bad()</script><ul><li>one</li></ul>");
        assert!(t.contains("## Spawning"), "{t}");
        assert!(t.contains("Load & place the car!"), "{t}");
        assert!(t.contains("```\nlet x = 1;\n```"), "{t}");
        assert!(t.contains("- one"), "{t}");
        assert!(!t.contains("bad()"), "{t}");
    }

    #[test]
    fn a_folder_gives_one_set_per_subfolder() {
        let root = temp_dir("domains");
        std::fs::create_dir_all(root.join("cleo/examples")).unwrap();
        std::fs::create_dir_all(root.join("luau/node_modules/x")).unwrap();
        std::fs::write(
            root.join("README.md"),
            "# About\n\nThese folders hold the documentation the agent learns from.\n",
        )
        .unwrap();
        std::fs::write(
            root.join("cleo/opcodes.md"),
            "# Opcodes\n\nOpcode 0AB1 calls a SCM function with its parameters in order.\n",
        )
        .unwrap();
        std::fs::write(
            root.join("cleo/examples/car.txt"),
            "0247: request_model #INFERNUS\n",
        )
        .unwrap();
        std::fs::write(root.join("cleo/logo.png"), [137u8, 80, 78, 71]).unwrap();
        std::fs::write(
            root.join("luau/tween.lua"),
            "local TweenService = game:GetService(\"TweenService\")\n",
        )
        .unwrap();
        std::fs::write(
            root.join("luau/node_modules/x/index.js"),
            "module.exports = 1\n",
        )
        .unwrap();
        let found = domains(&root);
        let names: Vec<&str> = found.iter().map(|(n, _, _)| n.as_str()).collect();
        assert_eq!(names[1..], ["cleo", "luau"]);
        // Files next to the subfolders form a set named after the folder (top level only).
        let (top, _) = domain_files(&found[0].1, found[0].2);
        assert_eq!(
            top.iter().map(|(_, r)| r.as_str()).collect::<Vec<_>>(),
            ["README.md"]
        );
        let (cleo, skipped) = domain_files(&found[1].1, found[1].2);
        assert_eq!(
            cleo.iter().map(|(_, r)| r.as_str()).collect::<Vec<_>>(),
            ["examples/car.txt", "opcodes.md"]
        );
        assert_eq!(skipped, 1);
        let (luau, _) = domain_files(&found[2].1, found[2].2);
        assert_eq!(
            luau.iter().map(|(_, r)| r.as_str()).collect::<Vec<_>>(),
            ["tween.lua"]
        );
        assert_eq!(
            set_name("Core"),
            format!("set-{:08x}", crate::neuro_vectors::fnv64(&[b"Core"]) as u32)
        );
        assert_eq!(set_name("Luau Docs"), "luau-docs");
        let _ = std::fs::remove_dir_all(&root);
    }
}
