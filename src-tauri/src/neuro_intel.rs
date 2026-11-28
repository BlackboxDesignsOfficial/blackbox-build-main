//! Code intelligence for the Coding Agent, after VS Code's `list_code_usages`,
//! rename and `semantic_search` tools, built on the neurosymbolic index:
//!
//! - `neuro_usages`: every usage of a symbol, grouped by file, each with its
//!   kind (definition, call, write, import, member, reference) and the symbol
//!   it sits in. TypeScript / JavaScript asks the project's own language
//!   service (tsserver find-all-references); other languages use a lexer that
//!   knows strings and comments, over the files of the same language.
//!   Mentions in strings, comments and other languages (a Tauri command name
//!   in an `invoke("…")` call) are listed apart.
//! - `neuro_rename`: a workspace rename. TS/JS: tsserver's rename locations
//!   (shorthand properties and import specifiers stay right). Elsewhere: the
//!   code lexer. Nothing is written when the new name is invalid or taken,
//!   the target is ambiguous, or a file would stop parsing; strings, comments
//!   and other languages are listed, never changed. Atomic; `dry_run` previews.
//! - `neuro_search`: search by meaning. BM25 over identifiers and concepts,
//!   call-graph neighbours of the best hits and, when the Coding Embed model
//!   is set up, embeddings of every symbol (cached on disk, filled in a little
//!   more on each search), fused by weighted reciprocal rank. Works without
//!   the embedding model.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::neuro_index::{with_fresh_index, with_index, ChunkRef, Sym};
use crate::neuro_verify::{check_syntax, language_for, Lang};

const NO_WORKSPACE: &str = "No workspace folder is known for this session.";
const MAX_SCAN_FILES: usize = 6000;
const MAX_FILE_BYTES: u64 = 1_500_000;
const MAX_OCCURRENCES: usize = 3000;

/* ------------------------------------------------------------------ */
/* Lexer: which bytes are code                                         */
/* ------------------------------------------------------------------ */

pub const CODE: u8 = 0;
pub const COMMENT: u8 = 1;
pub const STRING: u8 = 2;

#[derive(Clone, Copy, Debug)]
enum Mode {
    Code,
    Line,
    Block(u32),
    LuaLong {
        level: usize,
        comment: bool,
    },
    Str {
        quote: u8,
        triple: bool,
        escapes: bool,
        fmt: bool,
    },
    Raw {
        hashes: usize,
    },
    Template,
    Regex {
        class: bool,
    },
}

const REGEX_PREV: &[u8] = b"(,=:[!&|?{};+-*%~^<>";
const REGEX_WORDS: &[&str] = &[
    "return",
    "typeof",
    "case",
    "do",
    "else",
    "in",
    "of",
    "new",
    "delete",
    "void",
    "throw",
    "instanceof",
    "yield",
    "await",
];

fn at(b: &[u8], i: usize) -> u8 {
    b.get(i).copied().unwrap_or(0)
}

pub fn ident_byte(c: u8, lang: Lang) -> bool {
    c.is_ascii_alphanumeric()
        || c == b'_'
        || c >= 0x80
        || (c == b'$' && matches!(lang, Lang::Js | Lang::Markup))
        || (c == b'-' && matches!(lang, Lang::Css | Lang::Scss))
}

fn utf8_len(first: u8) -> usize {
    match first {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

/// Length of a Rust char literal starting at `i` (a `'`), or None for a lifetime / label.
fn rust_char_len(b: &[u8], i: usize, end: usize) -> Option<usize> {
    let c1 = at(b, i + 1);
    if c1 == b'\\' {
        let mut j = i + 2;
        while j < end && j < i + 14 {
            if b[j] == b'\'' {
                return Some(j - i + 1);
            }
            if b[j] == b'\n' {
                return None;
            }
            j += 1;
        }
        return None;
    }
    if c1 == b'\'' || c1 == b'\n' || c1 == 0 {
        return None;
    }
    let len = utf8_len(c1);
    (at(b, i + 1 + len) == b'\'').then_some(len + 2)
}

fn lua_long_open(b: &[u8], i: usize) -> Option<usize> {
    if at(b, i) != b'[' {
        return None;
    }
    let mut j = i + 1;
    while at(b, j) == b'=' {
        j += 1;
    }
    (at(b, j) == b'[').then_some(j - i - 1)
}

fn lua_long_close(b: &[u8], i: usize, level: usize) -> bool {
    at(b, i) == b']' && (1..=level).all(|k| at(b, i + k) == b'=') && at(b, i + level + 1) == b']'
}

/// End (exclusive) of a C++ raw string `R"delim( … )delim"` whose quote is at `i`.
fn cpp_raw_end(b: &[u8], i: usize, end: usize) -> Option<usize> {
    let mut j = i + 1;
    while j < end && j - i <= 17 && b[j] != b'(' {
        if matches!(b[j], b' ' | b')' | b'\\' | b'\n' | b'"') {
            return None;
        }
        j += 1;
    }
    if at(b, j) != b'(' {
        return None;
    }
    let delim = &b[i + 1..j];
    let mut k = j + 1;
    while k < end {
        if b[k] == b')' && b[k + 1..].starts_with(delim) && at(b, k + 1 + delim.len()) == b'"' {
            return Some(k + 2 + delim.len());
        }
        k += 1;
    }
    Some(end)
}

fn is_py_prefix(w: &[u8]) -> bool {
    let lower: Vec<u8> = w.iter().map(|c| c.to_ascii_lowercase()).collect();
    matches!(
        lower.as_slice(),
        b"r" | b"u" | b"b" | b"f" | b"t" | b"br" | b"rb" | b"fr" | b"rf" | b"tr" | b"rt"
    )
}

fn regex_allowed(b: &[u8], prev: u8, word: (usize, usize)) -> bool {
    if prev == b'a' {
        let w = std::str::from_utf8(&b[word.0..word.1]).unwrap_or("");
        return REGEX_WORDS.contains(&w);
    }
    prev == b'\n' || REGEX_PREV.contains(&prev)
}

fn mark(cls: &mut [u8], from: usize, to: usize, class: u8) {
    let to = to.min(cls.len());
    if from < to {
        cls[from..to].fill(class);
    }
}

fn open_quote(
    b: &[u8],
    i: usize,
    quote: u8,
    escapes: bool,
    fmt: bool,
    triple_ok: bool,
) -> (Mode, usize) {
    if triple_ok && at(b, i + 1) == quote && at(b, i + 2) == quote {
        return (
            Mode::Str {
                quote,
                triple: true,
                escapes,
                fmt,
            },
            3,
        );
    }
    (
        Mode::Str {
            quote,
            triple: false,
            escapes,
            fmt,
        },
        1,
    )
}

/// Classify `b[start..end]` as code / comment / string, in place.
fn lex(b: &[u8], start: usize, end: usize, lang: Lang, cls: &mut [u8]) {
    let js = matches!(lang, Lang::Js | Lang::Markup);
    let rust = lang == Lang::Rust;
    let py = lang == Lang::Python;
    let cfam = lang == Lang::C;
    let css = matches!(lang, Lang::Css | Lang::Scss);
    let lua = lang == Lang::Lua;
    let slash_line = js || rust || cfam || lang == Lang::Scss;
    let slash_block = js || rust || cfam || css;
    let mut mode = Mode::Code;
    // Interpolations (`${}` in templates, `{}` in f-strings): the mode to go
    // back to, and the brace depth inside.
    let mut stack: Vec<(Mode, u32)> = Vec::new();
    let mut prev: u8 = b'\n';
    let mut word: (usize, usize) = (0, 0);
    let mut i = start;
    while i < end {
        let c = b[i];
        match mode {
            Mode::Code => {
                if let Some(top) = stack.last_mut() {
                    if c == b'{' {
                        top.1 += 1;
                    } else if c == b'}' {
                        if top.1 == 0 {
                            let back = stack.pop().map(|t| t.0).unwrap_or(Mode::Code);
                            cls[i] = STRING;
                            mode = back;
                            i += 1;
                            continue;
                        }
                        top.1 -= 1;
                    }
                }
                if c == b'/' && slash_line && at(b, i + 1) == b'/' {
                    mode = Mode::Line;
                    continue;
                }
                if c == b'/' && slash_block && at(b, i + 1) == b'*' {
                    mark(cls, i, i + 2, COMMENT);
                    i += 2;
                    mode = Mode::Block(1);
                    continue;
                }
                if c == b'#' && py {
                    mode = Mode::Line;
                    continue;
                }
                if c == b'-' && lua && at(b, i + 1) == b'-' {
                    if let Some(level) = lua_long_open(b, i + 2) {
                        let n = 2 + level + 2;
                        mark(cls, i, i + n, COMMENT);
                        i += n;
                        mode = Mode::LuaLong {
                            level,
                            comment: true,
                        };
                        continue;
                    }
                    mode = Mode::Line;
                    continue;
                }
                if c == b'[' && lua {
                    if let Some(level) = lua_long_open(b, i) {
                        let n = level + 2;
                        mark(cls, i, i + n, STRING);
                        i += n;
                        mode = Mode::LuaLong {
                            level,
                            comment: false,
                        };
                        continue;
                    }
                }
                let starts_word =
                    ident_byte(c, lang) && !(css && c == b'-' && !ident_byte(at(b, i + 1), lang));
                if starts_word {
                    let s = i;
                    while i < end && ident_byte(b[i], lang) {
                        i += 1;
                    }
                    let w = &b[s..i];
                    let q = at(b, i);
                    if py && (q == b'\'' || q == b'"') && is_py_prefix(w) {
                        mark(cls, s, i, STRING);
                        let raw = w.iter().any(|x| x.eq_ignore_ascii_case(&b'r'));
                        let fmt = w.iter().any(|x| {
                            x.eq_ignore_ascii_case(&b'f') || x.eq_ignore_ascii_case(&b't')
                        });
                        let (m, n) = open_quote(b, i, q, !raw, fmt, true);
                        mark(cls, i, i + n, STRING);
                        i += n;
                        mode = m;
                        continue;
                    }
                    if rust && (w == b"r" || w == b"br" || w == b"cr") && (q == b'"' || q == b'#') {
                        let mut k = i;
                        while at(b, k) == b'#' {
                            k += 1;
                        }
                        if at(b, k) == b'"' {
                            mark(cls, s, k + 1, STRING);
                            mode = Mode::Raw { hashes: k - i };
                            i = k + 1;
                            continue;
                        }
                    }
                    if rust && (w == b"b" || w == b"c") && q == b'"' {
                        mark(cls, s, i + 1, STRING);
                        i += 1;
                        mode = Mode::Str {
                            quote: b'"',
                            triple: false,
                            escapes: true,
                            fmt: false,
                        };
                        continue;
                    }
                    if rust && w == b"b" && q == b'\'' {
                        if let Some(len) = rust_char_len(b, i, end) {
                            mark(cls, s, i + len, STRING);
                            i += len;
                            prev = b'\'';
                            continue;
                        }
                    }
                    if cfam && q == b'"' && matches!(w, b"R" | b"u8R" | b"LR" | b"uR" | b"UR") {
                        if let Some(close) = cpp_raw_end(b, i, end) {
                            mark(cls, s, close, STRING);
                            i = close;
                            prev = b'"';
                            continue;
                        }
                    }
                    word = (s, i);
                    prev = b'a';
                    continue;
                }
                if c == b'\'' && rust {
                    if let Some(len) = rust_char_len(b, i, end) {
                        mark(cls, i, i + len, STRING);
                        i += len;
                        prev = b'\'';
                        continue;
                    }
                    i += 1; // a lifetime or loop label
                    prev = b'\'';
                    continue;
                }
                if c == b'"' || c == b'\'' {
                    let verbatim = cfam && c == b'"' && i > start && b[i - 1] == b'@';
                    let (m, n) = open_quote(b, i, c, !verbatim, false, py || cfam);
                    mark(cls, i, i + n, STRING);
                    i += n;
                    mode = m;
                    continue;
                }
                if c == b'`' && js {
                    cls[i] = STRING;
                    i += 1;
                    mode = Mode::Template;
                    continue;
                }
                if c == b'`' && cfam {
                    cls[i] = STRING;
                    i += 1;
                    mode = Mode::Str {
                        quote: b'`',
                        triple: false,
                        escapes: false,
                        fmt: false,
                    };
                    continue;
                }
                if c == b'/' && js && regex_allowed(b, prev, word) {
                    cls[i] = STRING;
                    i += 1;
                    mode = Mode::Regex { class: false };
                    continue;
                }
                if !c.is_ascii_whitespace() {
                    prev = c;
                }
                i += 1;
            }
            Mode::Line => {
                if c == b'\n' {
                    mode = Mode::Code;
                    prev = b'\n';
                    i += 1;
                    continue;
                }
                cls[i] = COMMENT;
                i += 1;
            }
            Mode::Block(depth) => {
                cls[i] = COMMENT;
                if c == b'*' && at(b, i + 1) == b'/' {
                    mark(cls, i, i + 2, COMMENT);
                    i += 2;
                    mode = if depth > 1 {
                        Mode::Block(depth - 1)
                    } else {
                        Mode::Code
                    };
                    continue;
                }
                if rust && c == b'/' && at(b, i + 1) == b'*' {
                    mark(cls, i, i + 2, COMMENT);
                    i += 2;
                    mode = Mode::Block(depth + 1);
                    continue;
                }
                i += 1;
            }
            Mode::LuaLong { level, comment } => {
                let class = if comment { COMMENT } else { STRING };
                if lua_long_close(b, i, level) {
                    let n = level + 2;
                    mark(cls, i, i + n, class);
                    i += n;
                    mode = Mode::Code;
                    continue;
                }
                cls[i] = class;
                i += 1;
            }
            Mode::Str {
                quote,
                triple,
                escapes,
                fmt,
            } => {
                cls[i] = STRING;
                if escapes && c == b'\\' {
                    mark(cls, i, i + 2, STRING);
                    i += 2;
                    continue;
                }
                if fmt && c == b'{' {
                    if at(b, i + 1) == b'{' {
                        mark(cls, i, i + 2, STRING);
                        i += 2;
                        continue;
                    }
                    stack.push((mode, 0));
                    mode = Mode::Code;
                    i += 1;
                    continue;
                }
                if c == quote {
                    if triple {
                        if at(b, i + 1) == quote && at(b, i + 2) == quote {
                            mark(cls, i, i + 3, STRING);
                            i += 3;
                            mode = Mode::Code;
                            prev = quote;
                            continue;
                        }
                        i += 1;
                        continue;
                    }
                    if !escapes && cfam && quote == b'"' && at(b, i + 1) == b'"' {
                        mark(cls, i, i + 2, STRING); // "" inside a C# verbatim string
                        i += 2;
                        continue;
                    }
                    i += 1;
                    mode = Mode::Code;
                    prev = quote;
                    continue;
                }
                let multiline = triple || quote == b'`' || rust || (cfam && !escapes);
                if c == b'\n' && !multiline {
                    // An unterminated one-line string ends at the line end.
                    mode = Mode::Code;
                    prev = b'\n';
                }
                i += 1;
            }
            Mode::Raw { hashes } => {
                cls[i] = STRING;
                if c == b'"' && (1..=hashes).all(|k| at(b, i + k) == b'#') {
                    mark(cls, i, i + 1 + hashes, STRING);
                    i += 1 + hashes;
                    mode = Mode::Code;
                    prev = b'"';
                    continue;
                }
                i += 1;
            }
            Mode::Template => {
                cls[i] = STRING;
                if c == b'\\' {
                    mark(cls, i, i + 2, STRING);
                    i += 2;
                    continue;
                }
                if c == b'`' {
                    i += 1;
                    mode = Mode::Code;
                    prev = b'`';
                    continue;
                }
                if c == b'$' && at(b, i + 1) == b'{' {
                    mark(cls, i, i + 2, STRING);
                    i += 2;
                    stack.push((Mode::Template, 0));
                    mode = Mode::Code;
                    continue;
                }
                i += 1;
            }
            Mode::Regex { class } => {
                cls[i] = STRING;
                if c == b'\\' {
                    mark(cls, i, i + 2, STRING);
                    i += 2;
                    continue;
                }
                if c == b'\n' {
                    mode = Mode::Code; // not a regex after all
                    prev = b'\n';
                    i += 1;
                    continue;
                }
                if class {
                    if c == b']' {
                        mode = Mode::Regex { class: false };
                    }
                    i += 1;
                    continue;
                }
                if c == b'[' {
                    mode = Mode::Regex { class: true };
                    i += 1;
                    continue;
                }
                if c == b'/' {
                    i += 1;
                    while i < end && b[i].is_ascii_alphabetic() {
                        cls[i] = STRING;
                        i += 1;
                    }
                    mode = Mode::Code;
                    prev = b')';
                    continue;
                }
                i += 1;
            }
        }
    }
}

/// HTML / Vue / Svelte: text and markup are not code; `<script>` and
/// `<style>` bodies are lexed as JavaScript / CSS.
fn markup(text: &str, cls: &mut [u8]) {
    let b = text.as_bytes();
    mark(cls, 0, b.len(), STRING);
    let lower = text.to_ascii_lowercase();
    for (tag, lang) in [("script", Lang::Js), ("style", Lang::Css)] {
        let open = format!("<{tag}");
        let close = format!("</{tag}");
        let mut from = 0usize;
        while let Some(found) = lower[from..].find(&open) {
            let tag_start = from + found;
            let after = tag_start + open.len();
            if lower
                .as_bytes()
                .get(after)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'-')
            {
                from = after;
                continue;
            }
            let Some(gt) = lower[tag_start..].find('>') else {
                break;
            };
            let body = tag_start + gt + 1;
            let stop = lower[body..].find(&close).map_or(text.len(), |e| body + e);
            mark(cls, body, stop, CODE);
            lex(b, body, stop, lang, cls);
            from = stop.max(body);
        }
    }
}

/// Per byte of `text`: CODE, COMMENT or STRING.
pub fn classify(text: &str, lang: Lang) -> Vec<u8> {
    let b = text.as_bytes();
    let mut cls = vec![CODE; b.len()];
    match lang {
        Lang::Markup => markup(text, &mut cls),
        Lang::None | Lang::Prose | Lang::Json => mark(&mut cls, 0, b.len(), STRING),
        _ => lex(b, 0, b.len(), lang, &mut cls),
    }
    cls
}

/* ------------------------------------------------------------------ */
/* Occurrences                                                         */
/* ------------------------------------------------------------------ */

#[derive(Clone, Debug)]
struct Occ {
    byte: usize,
    line: usize,
    class: u8,
}

/// Whole-word occurrences of `name` with their line and class.
fn occurrences(text: &str, name: &str, lang: Lang, cls: &[u8]) -> Vec<Occ> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut line = 1usize;
    let mut scanned = 0usize;
    for (pos, _) in text.match_indices(name) {
        if pos > 0 && ident_byte(b[pos - 1], lang) {
            continue;
        }
        let after = pos + name.len();
        if after < b.len() && ident_byte(b[after], lang) {
            continue;
        }
        line += b[scanned..pos].iter().filter(|c| **c == b'\n').count();
        scanned = pos;
        out.push(Occ {
            byte: pos,
            line,
            class: cls.get(pos).copied().unwrap_or(CODE),
        });
        if out.len() >= MAX_OCCURRENCES {
            break;
        }
    }
    out
}

fn line_bounds(text: &str, byte: usize) -> (usize, usize) {
    let start = text[..byte.min(text.len())]
        .rfind('\n')
        .map_or(0, |i| i + 1);
    let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    (start, end)
}

fn line_at(text: &str, byte: usize) -> &str {
    let (s, e) = line_bounds(text, byte);
    text[s..e].trim_end_matches('\r')
}

/// Byte offset where 1-based `line` starts.
fn line_start(text: &str, line: usize) -> Option<usize> {
    if line <= 1 {
        return Some(0);
    }
    let mut n = 1;
    for (i, c) in text.bytes().enumerate() {
        if c == b'\n' {
            n += 1;
            if n == line {
                return Some(i + 1);
            }
        }
    }
    None
}

/// What an occurrence is: (kind, is a member access `x.name` / `x->name`).
fn usage_kind(b: &[u8], byte: usize, len: usize, lang: Lang, line: &str) -> (&'static str, bool) {
    let t = line.trim_start();
    let import = t.starts_with("import ")
        || t.starts_with("export {")
        || t.starts_with("export *")
        || t.starts_with("use ")
        || t.starts_with("pub use ")
        || t.starts_with("pub(crate) use ")
        || (t.starts_with("from ") && t.contains(" import "))
        || t.starts_with("#include")
        || t.starts_with("using ")
        || t.contains("require(");
    let mut k = byte;
    while k > 0 && matches!(b[k - 1], b' ' | b'\t') {
        k -= 1;
    }
    let before = if k > 0 { b[k - 1] } else { b'\n' };
    let before2 = if k > 1 { b[k - 2] } else { b'\n' };
    let member = (before == b'.' && before2 != b'.') || (before == b'>' && before2 == b'-');
    let mut j = byte + len;
    while j < b.len() && matches!(b[j], b' ' | b'\t') {
        j += 1;
    }
    let (a0, a1) = (at(b, j), at(b, j + 1));
    if import {
        return ("import", member);
    }
    if a0 == b'(' || (lang == Lang::Rust && a0 == b'!' && matches!(a1, b'(' | b'[' | b'{')) {
        return ("call", member);
    }
    if (a0 == b'=' && a1 != b'=' && a1 != b'>')
        || (matches!(a0, b'+' | b'-' | b'*' | b'/' | b'|' | b'&' | b'%' | b'^') && a1 == b'=')
    {
        return ("write", member);
    }
    if member {
        return ("member", true);
    }
    ("ref", false)
}

/// Innermost symbol around `line` (not the one defined on that line).
fn within(syms: &[Sym], line: usize, name: &str) -> Option<String> {
    syms.iter()
        .filter(|s| s.start <= line && s.end >= line && !(s.start == line && s.name == name))
        .max_by_key(|s| s.start)
        .map(|s| s.name.clone())
}

/// Language family for "same language" searches.
fn family(lang: Lang) -> u8 {
    match lang {
        Lang::Js | Lang::Markup => 1,
        Lang::Rust => 2,
        Lang::Python => 3,
        Lang::C => 4,
        Lang::Css | Lang::Scss => 5,
        Lang::Lua => 6,
        _ => 0,
    }
}

fn is_ts_like(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"]
        .iter()
        .any(|e| lower.ends_with(e))
        && !lower.ends_with(".d.ts")
}

/* ------------------------------------------------------------------ */
/* Shared plumbing                                                     */
/* ------------------------------------------------------------------ */

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn u64_arg(args: &Value, key: &str) -> Option<u64> {
    args.get(key).and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
    })
}

fn bool_arg(args: &Value, key: &str) -> bool {
    args.get(key)
        .and_then(|v| {
            v.as_bool()
                .or_else(|| v.as_str().map(|s| s.eq_ignore_ascii_case("true")))
        })
        .unwrap_or(false)
}

fn rel_of(root: &Path, path: &str) -> String {
    let normal = path.replace('\\', "/");
    let root_s = root.to_string_lossy().replace('\\', "/");
    let root_s = root_s.trim_end_matches('/');
    if normal.len() > root_s.len()
        && normal[..root_s.len()].eq_ignore_ascii_case(root_s)
        && normal.as_bytes()[root_s.len()] == b'/'
    {
        return normal[root_s.len() + 1..].to_string();
    }
    normal.trim_start_matches("./").to_string()
}

fn read_text(abs: &Path) -> Option<String> {
    let meta = std::fs::metadata(abs).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    std::fs::read_to_string(abs).ok()
}

fn clip(s: &str, n: usize) -> String {
    let one = s.trim();
    if one.chars().count() <= n {
        one.to_string()
    } else {
        format!("{}…", one.chars().take(n).collect::<String>())
    }
}

/// Definitions of `name` in the index, exact-case ones first (the index is
/// case-insensitive). A CSS rule may be named with its `.` / `#`.
fn definitions_for(i: &crate::neuro_index::WorkspaceIndex, name: &str) -> Vec<(String, Sym)> {
    let mut out = i.definitions(name);
    if !name.starts_with(['.', '#']) {
        for prefix in [".", "#"] {
            out.extend(
                i.definitions(&format!("{prefix}{name}"))
                    .into_iter()
                    .filter(|(p, _)| matches!(language_for(p), Lang::Css | Lang::Scss)),
            );
        }
    }
    let bare = |s: &str| s.trim_start_matches(['.', '#']).to_string();
    let exact: Vec<(String, Sym)> = out
        .iter()
        .filter(|(_, s)| bare(&s.name) == bare(name))
        .cloned()
        .collect();
    if exact.is_empty() {
        out
    } else {
        exact
    }
}

/// Pick the definition to anchor on: a type or function over an `impl` block.
fn primary_def(defs: &[(String, Sym)]) -> Option<&(String, Sym)> {
    defs.iter()
        .find(|(_, s)| s.kind != "impl")
        .or_else(|| defs.first())
}

/// Every occurrence in the workspace, read file by file.
struct Scan {
    /// rel → (text, language)
    files: HashMap<String, (String, Lang)>,
    /// rel → occurrences in code
    code: Vec<(String, Occ)>,
    /// mentions in strings / comments / other languages: (rel, line, class)
    mentions: Vec<(String, usize, u8)>,
}

fn scan(root: &Path, files: &[String], needle: &str, fam: u8) -> Scan {
    let mut out = Scan {
        files: HashMap::new(),
        code: Vec::new(),
        mentions: Vec::new(),
    };
    let probe_other = needle.len() >= 4;
    for rel in files.iter().take(MAX_SCAN_FILES) {
        let lang = language_for(rel);
        let same = fam == 0 || family(lang) == fam;
        if !same && !probe_other {
            continue;
        }
        let Some(text) = read_text(&root.join(rel)) else {
            continue;
        };
        if !text.contains(needle) {
            continue;
        }
        let cls = if same {
            classify(&text, lang)
        } else {
            vec![STRING; text.len()]
        };
        let occs = occurrences(&text, needle, lang, &cls);
        if occs.is_empty() {
            continue;
        }
        for o in occs {
            if same && o.class == CODE {
                out.code.push((rel.clone(), o));
            } else {
                out.mentions
                    .push((rel.clone(), o.line, if same { o.class } else { STRING }));
            }
        }
        out.files.insert(rel.clone(), (text, lang));
        if out.code.len() >= MAX_OCCURRENCES {
            break;
        }
    }
    out
}

fn mentions_line(mentions: &[(String, usize, u8)], max: usize) -> Option<String> {
    if mentions.is_empty() {
        return None;
    }
    let shown: Vec<String> = mentions
        .iter()
        .take(max)
        .map(|(p, l, _)| format!("{p}:{l}"))
        .collect();
    let more = mentions.len().saturating_sub(max);
    Some(format!(
        "Mentioned in strings, comments or other languages ({}): {}{}",
        mentions.len(),
        shown.join(" · "),
        if more > 0 {
            format!(" (+{more} more)")
        } else {
            String::new()
        }
    ))
}

/* ------------------------------------------------------------------ */
/* neuro_usages                                                        */
/* ------------------------------------------------------------------ */

struct Usage {
    rel: String,
    line: usize,
    kind: &'static str,
    text: String,
}

/// Position of `needle` on 1-based `line` of `text` (first code occurrence).
fn position_on_line(text: &str, line: usize, needle: &str, lang: Lang) -> Option<usize> {
    let start = line_start(text, line)?;
    let end = text[start..].find('\n').map_or(text.len(), |e| start + e);
    let cls = classify(text, lang);
    let b = text.as_bytes();
    let mut from = start;
    while let Some(found) = text[from..end].find(needle) {
        let pos = from + found;
        let after = pos + needle.len();
        let bounded = (pos == 0 || !ident_byte(b[pos - 1], lang))
            && (after >= b.len() || !ident_byte(b[after], lang));
        if bounded && cls.get(pos) == Some(&CODE) {
            return Some(pos);
        }
        from = pos + needle.len();
    }
    None
}

fn ts_usages(
    root: &Path,
    anchor_rel: &str,
    line: usize,
    needle: &str,
) -> Result<Vec<Usage>, String> {
    let abs = root.join(anchor_rel);
    let text = read_text(&abs).ok_or_else(|| format!("{anchor_rel} could not be read"))?;
    let lang = language_for(anchor_rel);
    let pos = position_on_line(&text, line, needle, lang)
        .ok_or_else(|| format!("`{needle}` is not on line {line} of {anchor_rel}"))?;
    let (ls, _) = line_bounds(&text, pos);
    let offset = crate::neuro_tsserver::byte_to_utf16_offset(&text[ls..], pos - ls);
    let (_, refs) = crate::neuro_tsserver::references(&abs, line, offset)?;
    let mut out = Vec::new();
    for r in refs {
        let rel = rel_of(root, &r.file);
        let line_text = r.line_text.trim_end_matches('\r').to_string();
        let kind = if r.is_definition {
            "def"
        } else if r.is_write {
            "write"
        } else {
            let lb = line_text.as_bytes();
            let col = crate::neuro_tsserver::utf16_offset_to_byte(&line_text, r.offset);
            usage_kind(lb, col, needle.len(), Lang::Js, &line_text).0
        };
        out.push(Usage {
            rel,
            line: r.line,
            kind,
            text: line_text,
        });
    }
    Ok(out)
}

pub fn usages_schema() -> Value {
    json!({
        "name": "neuro_usages",
        "title": "Find usages",
        "description": "Every usage of a symbol across the workspace, grouped by file: definition, calls, writes, imports, member accesses and references, each with the function or class it sits in. TypeScript/JavaScript uses the project's own language service (exact, follows imports and aliases); other languages use a lexer that skips strings and comments. Mentions in strings, comments and other languages (e.g. a command name in an invoke(\"…\") call) are listed separately. Use it before changing a signature, deleting or renaming something.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "The symbol (function, class, type, variable, method, CSS class)." },
                "path": { "type": "string", "description": "A file where it is defined or used, when the name is ambiguous." },
                "line": { "type": "integer", "minimum": 1, "description": "With path: the line of that occurrence." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 400, "description": "Max usages listed (default 120)." }
            },
            "required": ["name"]
        },
        "annotations": { "readOnlyHint": true }
    })
}

pub fn usages(args: &Value, root: Option<&Path>) -> Result<String, String> {
    let root = root.filter(|p| p.is_dir()).ok_or(NO_WORKSPACE)?;
    let name = str_arg(args, "name").ok_or("name is required")?.to_string();
    let limit = u64_arg(args, "limit").unwrap_or(120).clamp(1, 400) as usize;
    let given_path = str_arg(args, "path").map(|p| rel_of(root, p));
    let given_line = u64_arg(args, "line").map(|n| n as usize);

    let (defs, files) = with_fresh_index(root, |i| (definitions_for(i, &name), i.file_paths()));
    let anchor = match (&given_path, primary_def(&defs)) {
        (Some(p), _) => Some((
            p.clone(),
            given_line.or_else(|| defs.iter().find(|(dp, _)| dp == p).map(|(_, s)| s.start)),
        )),
        (None, Some((p, s))) => Some((p.clone(), Some(s.start))),
        (None, None) => None,
    };
    let anchor_lang = anchor
        .as_ref()
        .map(|(p, _)| language_for(p))
        .unwrap_or(Lang::None);
    let css = matches!(anchor_lang, Lang::Css | Lang::Scss);
    let needle = if css {
        name.trim_start_matches(['.', '#']).to_string()
    } else {
        name.trim_start_matches('.').to_string()
    };
    if needle.is_empty() {
        return Err("name is empty".into());
    }

    let mut engine = "lexical: code only, same-language files".to_string();
    let mut list: Vec<Usage> = Vec::new();
    let mut note = String::new();
    let mut mentions: Vec<(String, usize, u8)> = Vec::new();

    if let Some((rel, Some(line))) = anchor.as_ref().filter(|(p, _)| is_ts_like(p)) {
        match ts_usages(root, rel, *line, &needle) {
            Ok(found) if !found.is_empty() => {
                list = found;
                engine = "TypeScript language service".into();
            }
            Ok(_) => {}
            Err(e) => note = format!("(language service unavailable: {e}; lexical search used)\n"),
        }
    }
    let fam = family(anchor_lang);
    let scanned = scan(root, &files, &needle, fam);
    if list.is_empty() {
        for (rel, o) in &scanned.code {
            let Some((text, lang)) = scanned.files.get(rel) else {
                continue;
            };
            let line_text = line_at(text, o.byte).to_string();
            let is_def = defs.iter().any(|(p, s)| p == rel && s.start == o.line);
            let kind = if is_def {
                "def"
            } else {
                usage_kind(text.as_bytes(), o.byte, needle.len(), *lang, &line_text).0
            };
            list.push(Usage {
                rel: rel.clone(),
                line: o.line,
                kind,
                text: line_text,
            });
        }
    }
    // Mentions the language service does not report (strings, comments, other languages).
    let reported: HashSet<(String, usize)> = list.iter().map(|u| (u.rel.clone(), u.line)).collect();
    mentions.extend(
        scanned
            .mentions
            .into_iter()
            .filter(|(p, l, _)| !reported.contains(&(p.clone(), *l))),
    );

    if list.is_empty() {
        let mut out = format!("No usages of `{name}` in code in {}.", root.display());
        if let Some(m) = mentions_line(&mentions, 12) {
            out.push('\n');
            out.push_str(&m);
        }
        return Ok(out);
    }

    // Enclosing symbols for the files that have usages.
    let mut used_files: Vec<String> = list.iter().map(|u| u.rel.clone()).collect();
    used_files.sort();
    used_files.dedup();
    let outlines: HashMap<String, Vec<Sym>> = with_index(root, |i| {
        used_files
            .iter()
            .filter_map(|f| i.outline_of(f).map(|o| (f.clone(), o)))
            .collect()
    });

    list.sort_by(|a, b| a.rel.cmp(&b.rel).then(a.line.cmp(&b.line)));
    list.dedup_by(|a, b| a.rel == b.rel && a.line == b.line && a.kind == b.kind);
    let total = list.len();
    let mut out = format!(
        "`{name}` — {total} usage(s) in {} file(s) · {engine}\n{note}",
        used_files.len()
    );
    if let Some((p, s)) = primary_def(&defs) {
        out.push_str(&format!(
            "definition: {p}:{}-{} ({} {})\n",
            s.start, s.end, s.kind, s.name
        ));
        if defs.len() > 1 {
            let others: Vec<String> = defs
                .iter()
                .skip(1)
                .take(5)
                .map(|(p, s)| format!("{p}:{}", s.start))
                .collect();
            out.push_str(&format!("also defined: {}\n", others.join(" · ")));
        }
    }
    let mut shown = 0usize;
    let mut current = String::new();
    let mut in_file = 0usize;
    for u in &list {
        if shown >= limit {
            break;
        }
        if u.rel != current {
            current = u.rel.clone();
            in_file = 0;
            let n = list.iter().filter(|x| x.rel == u.rel).count();
            out.push_str(&format!("{} ({n})\n", u.rel));
        }
        in_file += 1;
        if in_file > 15 {
            if in_file == 16 {
                out.push_str("  …\n");
            }
            continue;
        }
        let ctx = outlines
            .get(&u.rel)
            .and_then(|syms| within(syms, u.line, &needle))
            .map(|w| format!("{w} · "))
            .unwrap_or_default();
        out.push_str(&format!(
            "  {:>5} {:<6} {ctx}{}\n",
            u.line,
            u.kind,
            clip(&u.text, 140)
        ));
        shown += 1;
    }
    if shown < total {
        out.push_str(&format!("… {} more (raise limit)\n", total - shown));
    }
    if let Some(m) = mentions_line(&mentions, 10) {
        out.push_str(&m);
        out.push('\n');
    }
    Ok(out.trim_end().to_string())
}

/* ------------------------------------------------------------------ */
/* neuro_rename                                                        */
/* ------------------------------------------------------------------ */

const KEYWORDS_JS: &[&str] = &[
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "new",
    "null",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
    "let",
    "static",
    "implements",
    "interface",
    "package",
    "private",
    "protected",
    "public",
    "await",
    "async",
    "of",
    "type",
    "as",
];
const KEYWORDS_RUST: &[&str] = &[
    "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn", "for",
    "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
    "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where",
    "while", "async", "await", "dyn", "abstract", "become", "box", "do", "final", "macro",
    "override", "priv", "typeof", "unsized", "virtual", "yield", "try", "gen",
];
const KEYWORDS_PY: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];
const KEYWORDS_C: &[&str] = &[
    "auto",
    "break",
    "case",
    "char",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extern",
    "float",
    "for",
    "goto",
    "if",
    "int",
    "long",
    "register",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "struct",
    "switch",
    "typedef",
    "union",
    "unsigned",
    "void",
    "volatile",
    "while",
    "class",
    "namespace",
    "new",
    "delete",
    "public",
    "private",
    "protected",
    "virtual",
    "this",
    "template",
    "typename",
    "using",
    "bool",
    "true",
    "false",
    "func",
    "package",
    "import",
    "var",
    "interface",
    "string",
    "object",
    "base",
    "fun",
    "val",
];
const KEYWORDS_LUA: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto", "if", "in",
    "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while", "continue",
    "export", "type",
];

fn validate_name(new: &str, lang: Lang) -> Result<(), String> {
    let b = new.as_bytes();
    let first_ok = b.first().is_some_and(|c| {
        c.is_ascii_alphabetic()
            || *c == b'_'
            || *c >= 0x80
            || (*c == b'$' && matches!(lang, Lang::Js | Lang::Markup))
            || (*c == b'-' && matches!(lang, Lang::Css | Lang::Scss))
    });
    if !first_ok || !b.iter().all(|c| ident_byte(*c, lang)) {
        return Err(format!("`{new}` is not a valid identifier here."));
    }
    let reserved = match lang {
        Lang::Js | Lang::Markup => KEYWORDS_JS,
        Lang::Rust => KEYWORDS_RUST,
        Lang::Python => KEYWORDS_PY,
        Lang::C => KEYWORDS_C,
        Lang::Lua => KEYWORDS_LUA,
        _ => &[],
    };
    if reserved.contains(&new) {
        return Err(format!("`{new}` is a reserved word."));
    }
    Ok(())
}

struct Replace {
    byte: usize,
    len: usize,
    with: String,
}

struct FileEdit {
    rel: String,
    abs: PathBuf,
    before: String,
    after: String,
    count: usize,
    lines: Vec<usize>,
}

fn apply_replacements(text: &str, mut reps: Vec<Replace>) -> (String, usize, Vec<usize>) {
    reps.sort_by_key(|r| std::cmp::Reverse(r.byte));
    let mut out = text.to_string();
    let mut last_start = usize::MAX;
    let mut count = 0;
    let mut lines = Vec::new();
    for r in reps {
        if r.byte + r.len > last_start || r.byte + r.len > out.len() {
            continue; // overlapping or stale
        }
        out.replace_range(r.byte..r.byte + r.len, &r.with);
        last_start = r.byte;
        count += 1;
        lines.push(text[..r.byte].matches('\n').count() + 1);
    }
    lines.sort_unstable();
    lines.dedup();
    (out, count, lines)
}

pub fn rename_schema() -> Value {
    json!({
        "name": "neuro_rename",
        "title": "Rename a symbol across the workspace",
        "description": "Rename a function, class, type, variable, method or CSS class everywhere it is used, as one atomic change. TypeScript/JavaScript uses the project's own language service (exact; shorthand properties and import specifiers stay correct); other languages rename code occurrences in same-language files, never strings or comments. Nothing is written if the new name is invalid or already defined, the target is ambiguous (pass path, and line), or a file would stop parsing; mentions in strings, comments and other languages are listed for you to review. dry_run:true previews. Afterwards run the build or type check (neuro_task).",
        "inputSchema": {
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "Current name." },
                "new_name": { "type": "string", "description": "New name." },
                "path": { "type": "string", "description": "File where the symbol is defined or used (needed when the name is defined in several places)." },
                "line": { "type": "integer", "minimum": 1, "description": "With path: line of that occurrence." },
                "scope": { "type": "string", "enum": ["workspace", "file"], "description": "workspace (default) or only the file in path (locals)." },
                "dry_run": { "type": "boolean", "description": "Preview the edits without writing." },
                "force": { "type": "boolean", "description": "Override the name-taken, ambiguity and parse guards." }
            },
            "required": ["name", "new_name"]
        }
    })
}

pub fn rename(args: &Value, root: Option<&Path>) -> Result<String, String> {
    let root = root.filter(|p| p.is_dir()).ok_or(NO_WORKSPACE)?;
    let old = str_arg(args, "name")
        .or_else(|| str_arg(args, "old_name"))
        .ok_or("name is required")?
        .to_string();
    let new = str_arg(args, "new_name")
        .ok_or("new_name is required")?
        .to_string();
    let dry = bool_arg(args, "dry_run");
    let force = bool_arg(args, "force");
    let file_scope = str_arg(args, "scope").is_some_and(|s| s.eq_ignore_ascii_case("file"));
    let given_path = str_arg(args, "path").map(|p| rel_of(root, p));
    let given_line = u64_arg(args, "line").map(|n| n as usize);
    if file_scope && given_path.is_none() {
        return Err("scope=file needs path.".into());
    }

    let (defs, files, taken) = with_fresh_index(root, |i| {
        (
            definitions_for(i, &old),
            i.file_paths(),
            definitions_for(i, &new),
        )
    });
    let anchor_rel = match (&given_path, primary_def(&defs)) {
        (Some(p), _) => p.clone(),
        (None, Some((p, _))) => p.clone(),
        (None, None) => {
            return Err(format!(
                "No definition of `{old}` is in the workspace index. Pass path (and line) of an occurrence to rename it."
            ))
        }
    };
    let lang = language_for(&anchor_rel);
    let css = matches!(lang, Lang::Css | Lang::Scss);
    let old_needle = if css {
        old.trim_start_matches(['.', '#']).to_string()
    } else {
        old.clone()
    };
    let new_name = if css {
        new.trim_start_matches(['.', '#']).to_string()
    } else {
        new.clone()
    };
    if old_needle == new_name {
        return Err("new_name is the same as name.".into());
    }
    validate_name(&new_name, lang)?;

    let def_files: HashSet<&String> = defs
        .iter()
        .filter(|(_, s)| s.kind != "impl")
        .map(|(p, _)| p)
        .collect();
    if given_path.is_none() && def_files.len() > 1 && !force {
        let list: Vec<String> = defs
            .iter()
            .take(8)
            .map(|(p, s)| format!("{p}:{} ({})", s.start, s.kind))
            .collect();
        return Err(format!(
            "`{old}` is defined in {} files: {}. Pass path (and line) of the one to rename, or force:true to rename every one.",
            def_files.len(),
            list.join(" · ")
        ));
    }
    let fam = family(lang);
    let clash: Vec<String> = taken
        .iter()
        .filter(|(p, s)| {
            s.name.trim_start_matches(['.', '#']) == new_name
                && (fam == 0 || family(language_for(p)) == fam)
        })
        .map(|(p, s)| format!("{p}:{}", s.start))
        .collect();
    if !clash.is_empty() && !force {
        return Err(format!(
            "`{new_name}` is already defined at {}; renaming would make two definitions clash. Pick another name, or force:true.",
            clash.into_iter().take(5).collect::<Vec<_>>().join(" · ")
        ));
    }

    // Collect replacements per file.
    let mut per_file: HashMap<String, Vec<Replace>> = HashMap::new();
    let mut engine = "lexical: code only, same-language files".to_string();
    let mut notes: Vec<String> = Vec::new();
    let mut skipped_members: Vec<String> = Vec::new();
    let mut texts: HashMap<String, String> = HashMap::new();

    let anchor_line = given_line.or_else(|| {
        defs.iter()
            .find(|(p, s)| *p == anchor_rel && s.kind != "impl")
            .map(|(_, s)| s.start)
    });
    let mut used_ts = false;
    if let (true, Some(line)) = (is_ts_like(&anchor_rel), anchor_line) {
        match ts_rename(root, &anchor_rel, line, &old_needle, &new_name) {
            Ok((locs, read)) => {
                for (rel, rep) in locs {
                    per_file.entry(rel).or_default().push(rep);
                }
                texts.extend(read);
                engine = "TypeScript language service".into();
                used_ts = true;
            }
            Err(e) if e.starts_with("REFUSE:") => {
                return Err(e.trim_start_matches("REFUSE:").trim().to_string())
            }
            Err(e) => notes.push(format!(
                "language service unavailable ({e}); lexical rename used"
            )),
        }
    }
    // Without a language service, one name defined several times (methods of
    // different classes) cannot be told apart: renaming all of them must be asked for.
    let same_name_defs = defs.iter().filter(|(_, s)| s.kind != "impl").count();
    if !used_ts && same_name_defs > 1 && !file_scope && !force {
        let list: Vec<String> = defs
            .iter()
            .filter(|(_, s)| s.kind != "impl")
            .take(8)
            .map(|(p, s)| format!("{p}:{} ({})", s.start, s.kind))
            .collect();
        return Err(format!(
            "`{old}` is defined {same_name_defs} times ({}). Without a language service a workspace rename would change every one of them. Use scope=file with path for one file, or force:true to rename them all.",
            list.join(" · ")
        ));
    }

    let scanned = scan(root, &files, &old_needle, fam);
    if !used_ts {
        // Without a language service a member access (`x.name`) is only renamed
        // when the target is itself a member (a method / field).
        let def_kind = defs
            .iter()
            .find(|(p, _)| *p == anchor_rel)
            .map(|(_, s)| s.kind)
            .unwrap_or("member");
        let members_ok = !matches!(lang, Lang::Js | Lang::Markup | Lang::C)
            || matches!(def_kind, "method" | "member");
        for (rel, o) in &scanned.code {
            if file_scope && Some(rel) != given_path.as_ref() {
                continue;
            }
            let Some((text, l)) = scanned.files.get(rel) else {
                continue;
            };
            let line_text = line_at(text, o.byte).to_string();
            let (_, member) = usage_kind(text.as_bytes(), o.byte, old_needle.len(), *l, &line_text);
            if member && !members_ok {
                skipped_members.push(format!("{rel}:{}", o.line));
                continue;
            }
            per_file.entry(rel.clone()).or_default().push(Replace {
                byte: o.byte,
                len: old_needle.len(),
                with: new_name.clone(),
            });
            texts.entry(rel.clone()).or_insert_with(|| text.clone());
        }
    } else if file_scope {
        let keep = given_path.clone().unwrap_or_default();
        per_file.retain(|rel, _| *rel == keep);
        notes.push(
            "scope=file: other files that use it were left as they are; the build will flag them."
                .into(),
        );
    }
    let reported: HashSet<(String, usize)> = per_file
        .iter()
        .flat_map(|(rel, reps)| {
            let text = texts.get(rel).cloned().unwrap_or_default();
            reps.iter()
                .map(move |r| {
                    (
                        rel.clone(),
                        text[..r.byte.min(text.len())].matches('\n').count() + 1,
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let mentions: Vec<(String, usize, u8)> = scanned
        .mentions
        .into_iter()
        .filter(|(p, l, _)| !reported.contains(&(p.clone(), *l)))
        .collect();

    if per_file.values().all(|v| v.is_empty()) {
        return Err(format!("Found no code occurrences of `{old}` to rename."));
    }

    // Plan, then guard.
    let mut plans: Vec<FileEdit> = Vec::new();
    for (rel, reps) in per_file {
        let abs = crate::neuro_apply::confine(root, &rel)?;
        let Some(before) = texts.remove(&rel).or_else(|| read_text(&abs)) else {
            return Err(format!("{rel} could not be read; nothing was renamed."));
        };
        let (after, count, lines) = apply_replacements(&before, reps);
        if count > 0 && after != before {
            plans.push(FileEdit {
                rel,
                abs,
                before,
                after,
                count,
                lines,
            });
        }
    }
    plans.sort_by(|a, b| a.rel.cmp(&b.rel));
    if !force {
        let mut refusals = Vec::new();
        for p in &plans {
            let after = check_syntax(&p.rel, &p.after);
            if !after.ok && check_syntax(&p.rel, &p.before).ok {
                let issue = after
                    .issue
                    .map(|i| {
                        format!(
                            "{}{}",
                            i.message,
                            i.line.map(|l| format!(" (line {l})")).unwrap_or_default()
                        )
                    })
                    .unwrap_or_default();
                refusals.push(format!("{} would no longer parse: {issue}", p.rel));
            }
        }
        if !refusals.is_empty() {
            return Err(format!(
                "Nothing was renamed.\n{}\nforce:true overrides.",
                refusals.join("\n")
            ));
        }
    }
    let total: usize = plans.iter().map(|p| p.count).sum();

    let mut out = String::new();
    if dry {
        out.push_str(&format!("Would rename `{old}` → `{new_name}`: {total} occurrence(s) in {} file(s) · {engine}. Nothing written.\n", plans.len()));
        let mut shown = 0;
        for p in &plans {
            for l in &p.lines {
                if shown >= 40 {
                    break;
                }
                let s = line_start(&p.after, *l).unwrap_or(0);
                out.push_str(&format!(
                    "  {}:{l}  {}\n",
                    p.rel,
                    clip(line_at(&p.after, s), 140)
                ));
                shown += 1;
            }
        }
        if shown >= 40 {
            out.push_str("  …\n");
        }
    } else {
        let mut done: Vec<&FileEdit> = Vec::new();
        for p in &plans {
            if let Err(e) = crate::neuro_apply::write_atomic(&p.abs, &p.after) {
                for w in &done {
                    let _ = crate::neuro_apply::write_atomic(&w.abs, &w.before);
                }
                return Err(format!("Write failed, every file restored: {e}"));
            }
            done.push(p);
        }
        out.push_str(&format!("Renamed `{old}` → `{new_name}`: {total} occurrence(s) in {} file(s) · {engine}, atomically.\n", plans.len()));
        for p in plans.iter().take(30) {
            let verdict = check_syntax(&p.rel, &p.after);
            out.push_str(&format!(
                "  {}: {} (lines {}){}\n",
                p.rel,
                p.count,
                p.lines
                    .iter()
                    .take(8)
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
                if verdict.ok {
                    String::new()
                } else {
                    " — does not parse".into()
                }
            ));
        }
        if plans.len() > 30 {
            out.push_str(&format!("  … {} more file(s)\n", plans.len() - 30));
        }
    }
    if !skipped_members.is_empty() {
        out.push_str(&format!(
            "Left {} member access(es) (x.{old}) that may belong to other objects: {}\n",
            skipped_members.len(),
            skipped_members
                .iter()
                .take(8)
                .cloned()
                .collect::<Vec<_>>()
                .join(" · ")
        ));
    }
    if let Some(m) = mentions_line(&mentions, 10) {
        out.push_str(&format!(
            "{m} — not changed; update them if they mean this symbol.\n"
        ));
    }
    for n in notes {
        out.push_str(&format!("Note: {n}\n"));
    }
    if !dry {
        out.push_str("Next: run the build or type check (neuro_task action=run group=build).");
    }
    Ok(out.trim_end().to_string())
}

/// tsserver rename locations as replacements (rel → replace), plus the text
/// of every file involved. Errors starting with `REFUSE:` stop the rename.
type TsEdits = (Vec<(String, Replace)>, HashMap<String, String>);

fn ts_rename(
    root: &Path,
    anchor_rel: &str,
    line: usize,
    needle: &str,
    new_name: &str,
) -> Result<TsEdits, String> {
    let abs = root.join(anchor_rel);
    let text = read_text(&abs).ok_or_else(|| format!("{anchor_rel} could not be read"))?;
    let lang = language_for(anchor_rel);
    let pos = position_on_line(&text, line, needle, lang)
        .ok_or_else(|| format!("`{needle}` is not on line {line} of {anchor_rel}"))?;
    let (ls, _) = line_bounds(&text, pos);
    let offset = crate::neuro_tsserver::byte_to_utf16_offset(&text[ls..], pos - ls);
    let info = crate::neuro_tsserver::rename_locations(&abs, line, offset)?;
    if !info.can_rename {
        return Err(format!(
            "REFUSE: The language service cannot rename this: {}",
            info.error.unwrap_or_else(|| "not renamable".into())
        ));
    }
    let mut cache: HashMap<String, String> = HashMap::new();
    let mut out = Vec::new();
    for loc in info.locations {
        let rel = rel_of(root, &loc.file);
        let abs_loc = crate::neuro_apply::confine(root, &rel)
            .map_err(|_| format!("REFUSE: `{needle}` is also declared outside the workspace ({}); renaming it would break that code.", loc.file))?;
        if rel.contains("node_modules/") {
            return Err(format!("REFUSE: `{needle}` is declared in a dependency ({rel}); it cannot be renamed here."));
        }
        let text = match cache.get(&rel) {
            Some(t) => t.clone(),
            None => {
                let t = read_text(&abs_loc)
                    .ok_or_else(|| format!("REFUSE: {rel} could not be read"))?;
                cache.insert(rel.clone(), t.clone());
                t
            }
        };
        let Some(ls) = line_start(&text, loc.line) else {
            continue;
        };
        let le = text[ls..].find('\n').map_or(text.len(), |e| ls + e);
        let line_str = &text[ls..le];
        let s = ls + crate::neuro_tsserver::utf16_offset_to_byte(line_str, loc.offset);
        let e = if loc.end_line == loc.line {
            ls + crate::neuro_tsserver::utf16_offset_to_byte(line_str, loc.end_offset)
        } else {
            s + needle.len()
        };
        if e <= s || e > text.len() {
            continue;
        }
        let span = &text[s..e];
        // A quoted property name comes back with its quotes.
        let (s, e) = if span == needle {
            (s, e)
        } else if let Some(k) = span.find(needle) {
            (s + k, s + k + needle.len())
        } else {
            continue;
        };
        out.push((
            rel,
            Replace {
                byte: s,
                len: e - s,
                with: format!("{}{new_name}{}", loc.prefix, loc.suffix),
            },
        ));
    }
    if out.is_empty() {
        return Err("the language service returned no locations".into());
    }
    Ok((out, cache))
}

/* ------------------------------------------------------------------ */
/* neuro_search                                                        */
/* ------------------------------------------------------------------ */

const EMBED_BATCH: usize = 16;
const EMBED_NEW_PER_SEARCH: usize = 256;
const EMBED_TIME_BUDGET: Duration = Duration::from_secs(25);
const MAX_EMBED_CHUNKS: usize = 12_000;
const CHUNK_LINES: usize = 60;
const CHUNK_CHARS: usize = 1500;
const RRF_K: f64 = 60.0;

fn chunk_key(model_key: &str, c: &ChunkRef) -> u64 {
    crate::neuro_vectors::fnv64(&[
        model_key.as_bytes(),
        c.path.as_bytes(),
        c.name.as_deref().unwrap_or("").as_bytes(),
        &(c.start as u64).to_le_bytes(),
        &(c.end as u64).to_le_bytes(),
        &c.stamp.to_le_bytes(),
    ])
}

fn chunk_text(c: &ChunkRef, text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let from = c.start.saturating_sub(1).min(lines.len());
    let to = if c.end == 0 {
        (from + CHUNK_LINES).min(lines.len())
    } else {
        c.end.min(from + CHUNK_LINES).min(lines.len())
    };
    let body = lines[from..to].join("\n");
    let body: String = body.chars().take(CHUNK_CHARS).collect();
    match &c.name {
        Some(n) => format!("{}\n{} {n}\n{body}", c.path, c.kind),
        None => format!("{}\n{body}", c.path),
    }
}

/// Embed the missing chunks among `want` (in order), within the per-search budget.
fn fill_vectors(
    root: &Path,
    cfg: &crate::neuro_embed::CodingEmbedConfig,
    model_key: &str,
    chunks: &[ChunkRef],
    want: &[usize],
) -> Result<usize, String> {
    fill_vectors_within(root, cfg, model_key, chunks, want, SEARCH_FILL)
}

/// How much one fill embeds: at most `max_new` vectors, within `budget`, `batch` texts per call.
#[derive(Clone, Copy)]
struct FillLimits {
    max_new: usize,
    budget: Duration,
    batch: usize,
    /// A background fill: it waits while a send is being packed.
    background: bool,
}

const SEARCH_FILL: FillLimits = FillLimits {
    max_new: EMBED_NEW_PER_SEARCH,
    budget: EMBED_TIME_BUDGET,
    batch: EMBED_BATCH,
    background: false,
};
/// Small batches while the code fills in the background: a local server answers one
/// call at a time, so a request's own embedding never waits long behind the fill.
const BACKGROUND_FILL: FillLimits = FillLimits {
    max_new: EMBED_NEW_PER_SEARCH,
    budget: Duration::from_secs(60),
    batch: 8,
    background: true,
};

/// Embed up to `max_new` missing chunks among `want` (in order) within `budget`.
fn fill_vectors_within(
    root: &Path,
    cfg: &crate::neuro_embed::CodingEmbedConfig,
    model_key: &str,
    chunks: &[ChunkRef],
    want: &[usize],
    limits: FillLimits,
) -> Result<usize, String> {
    let missing: Vec<usize> = crate::neuro_vectors::with_store(model_key, |store| {
        want.iter()
            .copied()
            .filter(|i| store.get(chunk_key(model_key, &chunks[*i])).is_none())
            .take(limits.max_new)
            .collect()
    });
    if missing.is_empty() {
        return Ok(0);
    }
    let started = Instant::now();
    let mut texts_cache: HashMap<String, Option<String>> = HashMap::new();
    let mut made = 0usize;
    for batch in missing.chunks(limits.batch.max(1)) {
        if limits.background {
            crate::neuro_embed::yield_to_sends();
        }
        if started.elapsed() > limits.budget {
            break;
        }
        let mut keys = Vec::new();
        let mut texts = Vec::new();
        for i in batch {
            let c = &chunks[*i];
            let file = texts_cache
                .entry(c.path.clone())
                .or_insert_with(|| read_text(&root.join(&c.path)))
                .clone();
            let Some(text) = file else { continue };
            keys.push(chunk_key(model_key, c));
            texts.push(chunk_text(c, &text));
        }
        if texts.is_empty() {
            continue;
        }
        let vecs = crate::neuro_embed::embed_blocking(cfg, texts)?;
        let items: Vec<(u64, Vec<f32>)> = keys.into_iter().zip(vecs).collect();
        made += items.len();
        crate::neuro_vectors::with_store(model_key, |store| store.put_many(items));
    }
    Ok(made)
}

pub fn search_schema() -> Value {
    json!({
        "name": "neuro_search",
        "title": "Search code by meaning",
        "description": "Find the code that does something, described in plain words (\"where are sessions resumed after a crash\"), across the whole workspace. Fuses three signals: words (BM25 over identifiers, with synonyms and stems), the call graph around the best hits, and meaning (the embedding model's vectors of every function and class, when one is set up in Settings → Account → Embed model). Returns ranked file:line ranges with the signature and why each matched. Use neuro_locate when you know the names, neuro_usages for every use of one symbol.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "What the code does, in plain words, plus any names you know." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 30, "description": "Max results (default 10)." },
                "paths": { "type": "array", "items": { "type": "string" }, "description": "Files to always consider." }
            },
            "required": ["query"]
        },
        "annotations": { "readOnlyHint": true }
    })
}

pub fn search(args: &Value, root: Option<&Path>) -> Result<String, String> {
    let root = root.filter(|p| p.is_dir()).ok_or(NO_WORKSPACE)?;
    let query = str_arg(args, "query")
        .ok_or("query is required")?
        .to_string();
    let limit = u64_arg(args, "limit").unwrap_or(10).clamp(1, 30) as usize;
    let prefer: Vec<String> = args
        .get("paths")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(|p| rel_of(root, p))
                .collect()
        })
        .unwrap_or_default();

    // Words and graph, from one look at the index.
    let (hits, chunks, graph) = with_index(root, |i| {
        let (hits, _) = i.locate(&query, 60, &prefer);
        let chunks = i.chunks();
        let mut graph: Vec<(String, String, String)> = Vec::new(); // (path, name, why)
        for h in hits.iter().filter(|h| h.name.is_some()).take(3) {
            let name = h.name.clone().unwrap_or_default();
            for c in i.callers(&name, 12) {
                if let Some(w) = c.within {
                    graph.push((c.path, w, format!("calls {name}")));
                }
            }
            for c in i.callees(&h.path, &name, 12) {
                graph.push((c.path, c.name, format!("called by {name}")));
            }
        }
        (hits, chunks, graph)
    });
    if chunks.is_empty() {
        return Ok(format!(
            "The workspace index of {} is empty (no source files).",
            root.display()
        ));
    }
    let mut by_name: HashMap<(String, String), Vec<usize>> = HashMap::new();
    let mut by_start: HashMap<(String, usize), usize> = HashMap::new();
    let mut first_of_file: HashMap<String, usize> = HashMap::new();
    for (idx, c) in chunks.iter().enumerate() {
        if let Some(n) = &c.name {
            by_name
                .entry((c.path.clone(), n.clone()))
                .or_default()
                .push(idx);
        }
        by_start.entry((c.path.clone(), c.start)).or_insert(idx);
        first_of_file.entry(c.path.clone()).or_insert(idx);
    }

    let mut words: Vec<usize> = Vec::new();
    let mut matched_terms: HashMap<usize, Vec<String>> = HashMap::new();
    for h in &hits {
        let idx = match &h.name {
            Some(_) => by_start.get(&(h.path.clone(), h.start)).copied(),
            None => first_of_file.get(&h.path).copied(),
        };
        if let Some(idx) = idx {
            if !words.contains(&idx) {
                words.push(idx);
                matched_terms.insert(idx, h.matched.clone());
            }
        }
    }
    let mut graph_list: Vec<usize> = Vec::new();
    let mut graph_why: HashMap<usize, String> = HashMap::new();
    for (path, name, why) in &graph {
        if let Some(list) = by_name.get(&(path.clone(), name.clone())) {
            for idx in list {
                if !graph_list.contains(idx) {
                    graph_list.push(*idx);
                    graph_why.insert(*idx, why.clone());
                }
            }
        }
    }

    // Meaning (optional).
    let mut meaning: Vec<(usize, f32)> = Vec::new();
    let meaning_note = match crate::neuro_embed::active_config() {
        None => "Search by meaning is off (no embedding model set up in Settings → Account → Embed model).".to_string(),
        Some(cfg) => {
            let model_key = format!("{}|{}", cfg.base_url.trim_end_matches('/'), cfg.model);
            let eligible = chunks.len().min(MAX_EMBED_CHUNKS);
            let mut want: Vec<usize> = words.iter().chain(graph_list.iter()).copied().collect();
            let wanted: HashSet<usize> = want.iter().copied().collect();
            want.extend((0..eligible).filter(|i| !wanted.contains(i)));
            let filled = fill_vectors(root, &cfg, &model_key, &chunks, &want);
            let query_vec = match &filled {
                Ok(_) => crate::neuro_embed::embed_blocking(&cfg, vec![query.clone()])
                    .ok()
                    .and_then(|v| v.into_iter().next())
                    .and_then(|v| crate::neuro_vectors::quantize(&v)),
                Err(_) => None,
            };
            match (filled, query_vec) {
                (Err(e), _) => format!("Search by meaning unavailable: {}", clip(&e, 160)),
                (Ok(_), None) => "Search by meaning unavailable: the embedding model returned nothing for the query.".to_string(),
                (Ok(_), Some(qv)) => {
                    let (scored, have) = crate::neuro_vectors::with_store(&model_key, |store| {
                        let mut scored: Vec<(usize, f32)> = Vec::new();
                        let mut have = 0usize;
                        for (idx, c) in chunks.iter().enumerate().take(eligible) {
                            if let Some(v) = store.get(chunk_key(&model_key, c)) {
                                have += 1;
                                scored.push((idx, crate::neuro_vectors::similarity(&qv, v)));
                            }
                        }
                        (scored, have)
                    });
                    meaning = scored;
                    meaning.sort_by(|a, b| b.1.total_cmp(&a.1));
                    meaning.truncate(50);
                    format!(
                        "meaning: {} ({have} of {eligible} symbols embedded{})",
                        cfg.model,
                        if have < eligible { "; more on each search" } else { "" }
                    )
                }
            }
        }
    };

    // Weighted reciprocal-rank fusion.
    let mut score: HashMap<usize, f64> = HashMap::new();
    for (rank, idx) in words.iter().enumerate() {
        *score.entry(*idx).or_insert(0.0) += 1.0 / (RRF_K + rank as f64 + 1.0);
    }
    for (rank, (idx, _)) in meaning.iter().enumerate() {
        *score.entry(*idx).or_insert(0.0) += 1.0 / (RRF_K + rank as f64 + 1.0);
    }
    for (rank, idx) in graph_list.iter().enumerate() {
        *score.entry(*idx).or_insert(0.0) += 0.5 / (RRF_K + rank as f64 + 1.0);
    }
    let mut ranked: Vec<(usize, f64)> = score.into_iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    ranked.truncate(limit);
    if ranked.is_empty() {
        let mut out = format!("Nothing in {} matches that.", root.display());
        if !meaning_note.is_empty() {
            out.push_str(&format!(" {meaning_note}"));
        }
        return Ok(out);
    }

    let sims: HashMap<usize, f32> = meaning.iter().copied().collect();
    let mut signals = vec!["words"];
    if !graph_list.is_empty() {
        signals.push("call graph");
    }
    if !meaning.is_empty() {
        signals.push("meaning");
    }
    let mut out = format!(
        "{} result(s) for \"{}\" · {}\n",
        ranked.len(),
        clip(&query, 80),
        signals.join(" + ")
    );
    let mut file_cache: HashMap<String, Option<String>> = HashMap::new();
    for (n, (idx, _)) in ranked.iter().enumerate() {
        let c = &chunks[*idx];
        let mut why: Vec<String> = Vec::new();
        if let Some(t) = matched_terms.get(idx).filter(|t| !t.is_empty()) {
            why.push(format!(
                "words: {}",
                t.iter().take(4).cloned().collect::<Vec<_>>().join(", ")
            ));
        } else if words.contains(idx) {
            why.push("words".into());
        }
        if let Some(s) = sims.get(idx) {
            why.push(format!("meaning {s:.2}"));
        }
        if let Some(g) = graph_why.get(idx) {
            why.push(g.clone());
        }
        let text = file_cache
            .entry(c.path.clone())
            .or_insert_with(|| read_text(&root.join(&c.path)))
            .clone();
        let signature = text
            .as_deref()
            .and_then(|t| {
                t.lines()
                    .skip(c.start.saturating_sub(1))
                    .find(|l| !l.trim().is_empty())
                    .map(|l| clip(l, 140))
            })
            .unwrap_or_default();
        let range = if c.end == 0 {
            format!("{}", c.start)
        } else {
            format!("{}-{}", c.start, c.end)
        };
        let what = c
            .name
            .as_deref()
            .map(|nm| format!(" {} {nm}", c.kind))
            .unwrap_or_else(|| " (file)".into());
        out.push_str(&format!(
            "{}. {}:{range}{what} — {}\n",
            n + 1,
            c.path,
            why.join(" · ")
        ));
        if !signature.is_empty() {
            out.push_str(&format!("   {signature}\n"));
        }
    }
    if !meaning_note.is_empty() {
        out.push_str(&meaning_note);
    }
    Ok(out.trim_end().to_string())
}

/* ------------------------------------------------------------------ */
/* Semantic grounding (the plan's meaning stage)                       */
/* ------------------------------------------------------------------ */

/// Code a part of the request means, found by the embedding model.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Grounded {
    pub path: String,
    pub name: Option<String>,
    pub kind: String,
    pub start: usize,
    pub end: usize,
    /// Cosine similarity to the request part.
    pub similarity: f32,
    /// How far it stands out from the rest of the code for this part (standard deviations).
    pub z: f32,
    /// How strongly it is meant, 0.5 at the bar a chance match does not reach, 1 a
    /// standard deviation above it: the planners' meaning match.
    pub strength: f32,
}

/// The request grounded in the workspace's code by meaning.
#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Grounding {
    /// False when no embedding model is set up (Coding Embed).
    pub on: bool,
    /// One list per request part, in the order given, best first.
    pub parts: Vec<Vec<Grounded>>,
    /// Symbols with a vector for this model, of all symbols.
    pub embedded: usize,
    pub total: usize,
}

/// A symbol is grounded when its similarity stands out from the code's other
/// symbols for that part: at least this many standard deviations above their
/// mean (relative, so it holds across models whose cosine scales differ), and
/// above what the best of that many unrelated symbols reaches by chance.
const GROUND_MIN_Z: f32 = 2.0;
/// Fewer embedded symbols than this cannot tell a real match from chance.
const GROUND_MIN_SYMBOLS: usize = 8;

/// The z a symbol must reach to stand out among `n`: the best of `n` unrelated
/// symbols stays below it about four times in five (extreme-value bound for
/// normally spread similarities), so a large workspace needs a clearer match.
fn standout_z(n: usize) -> f32 {
    if n < GROUND_MIN_SYMBOLS {
        return f32::INFINITY;
    }
    let ln = (n as f32).ln();
    let s = (2.0 * ln).sqrt();
    let typical_best = s - (ln.ln() + (4.0 * std::f32::consts::PI).ln()) / (2.0 * s);
    (typical_best + 1.5 / s).max(GROUND_MIN_Z)
}

/// Missing symbol vectors embedded while a request waits, when no background
/// fill is running (the words' candidates first; the rest fill in the background).
const GROUND_FILL: FillLimits = FillLimits {
    max_new: 8,
    budget: Duration::from_millis(1500),
    batch: 8,
    background: false,
};

static FILLING: std::sync::LazyLock<std::sync::Mutex<HashSet<PathBuf>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(HashSet::new()));

/// Embed every symbol of a workspace in the background, one run per folder at a time.
pub fn fill_in_background(root: &Path) {
    if crate::neuro_embed::active_config().is_none() {
        return;
    }
    let root = root.to_path_buf();
    if !FILLING
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(root.clone())
    {
        return;
    }
    let worker_root = root.clone();
    let spawned = std::thread::Builder::new()
        .name("code-vectors".into())
        .spawn(move || {
            if let Some(cfg) =
                crate::neuro_embed::active_config().filter(crate::neuro_embed::ensure_server)
            {
                let mk = crate::neuro_meaning::model_key(&cfg);
                let chunks = with_index(&worker_root, |i| i.chunks());
                let want: Vec<usize> = (0..chunks.len().min(MAX_EMBED_CHUNKS)).collect();
                while let Ok(made) =
                    fill_vectors_within(&worker_root, &cfg, &mk, &chunks, &want, BACKGROUND_FILL)
                {
                    if made == 0 {
                        break;
                    }
                }
            }
            FILLING
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&worker_root);
        });
    if spawned.is_err() {
        FILLING
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&root);
    }
}

/// The symbols that stand out for one request part (pure: vectors in, ranking out).
fn rank_grounded(
    chunks: &[ChunkRef],
    vecs: &[Option<&crate::neuro_vectors::QVec>],
    query: &crate::neuro_vectors::QVec,
    limit: usize,
) -> Vec<Grounded> {
    let sims: Vec<(usize, f32)> = vecs
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|v| (i, crate::neuro_vectors::similarity(query, v))))
        .collect();
    let bar = standout_z(sims.len());
    if !bar.is_finite() {
        return Vec::new();
    }
    let n = sims.len() as f32;
    let mean = sims.iter().map(|(_, s)| *s).sum::<f32>() / n;
    let sd = (sims.iter().map(|(_, s)| (*s - mean).powi(2)).sum::<f32>() / n)
        .sqrt()
        .max(1e-4);
    let mut ranked: Vec<(usize, f32, f32)> = sims
        .into_iter()
        .map(|(i, s)| (i, s, (s - mean) / sd))
        .filter(|(_, _, z)| *z >= bar)
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked.truncate(limit);
    ranked
        .into_iter()
        .map(|(i, s, z)| {
            let c = &chunks[i];
            Grounded {
                path: c.path.clone(),
                name: c.name.clone(),
                kind: c.kind.to_string(),
                start: c.start,
                end: c.end,
                similarity: (s * 100.0).round() / 100.0,
                z: (z * 10.0).round() / 10.0,
                strength: ((0.5 + (z - bar) / 2.0).clamp(0.0, 1.0) * 100.0).round() / 100.0,
            }
        })
        .collect()
}

/// Ground the parts of a request in the workspace's code by meaning: for each
/// part, the symbols whose vectors stand out for it, whatever words they use.
/// The parts are embedded (and cached), a few missing symbol vectors now (what
/// the words found first), the rest in the background. Blocking.
pub fn ground(root: &Path, parts: &[String], limit: usize) -> Result<Grounding, String> {
    let Some(cfg) = crate::neuro_embed::active_config() else {
        return Ok(Grounding::default());
    };
    let parts: Vec<String> = parts
        .iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return Ok(Grounding {
            on: true,
            ..Grounding::default()
        });
    }
    let mk = crate::neuro_meaning::model_key(&cfg);
    let queries = crate::neuro_meaning::query_vectors(&cfg, &mk, &parts)?;
    let (chunks, lexical) = with_index(root, |i| {
        let (hits, _) = i.locate(&parts[0], 30, &[]);
        (i.chunks(), hits)
    });
    if chunks.is_empty() {
        return Ok(Grounding {
            on: true,
            ..Grounding::default()
        });
    }
    let eligible = chunks.len().min(MAX_EMBED_CHUNKS);
    let mut by_start: HashMap<(&str, usize), usize> = HashMap::new();
    for (i, c) in chunks.iter().enumerate().take(eligible) {
        by_start.entry((c.path.as_str(), c.start)).or_insert(i);
    }
    let mut want: Vec<usize> = lexical
        .iter()
        .filter_map(|h| by_start.get(&(h.path.as_str(), h.start)).copied())
        .collect();
    let first: HashSet<usize> = want.iter().copied().collect();
    want.extend((0..eligible).filter(|i| !first.contains(i)));
    // A background fill already embeds everything: the request does not wait for it.
    let filling = FILLING
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains(root);
    if !filling {
        let _ = fill_vectors_within(root, &cfg, &mk, &chunks, &want, GROUND_FILL);
    }
    fill_in_background(root);
    let (grounded, embedded) = crate::neuro_vectors::with_store(&mk, |store| {
        let vecs: Vec<Option<&crate::neuro_vectors::QVec>> = chunks
            .iter()
            .take(eligible)
            .map(|c| store.get(chunk_key(&mk, c)))
            .collect();
        let embedded = vecs.iter().filter(|v| v.is_some()).count();
        let grounded: Vec<Vec<Grounded>> = queries
            .iter()
            .map(|q| rank_grounded(&chunks, &vecs, q, limit))
            .collect();
        (grounded, embedded)
    });
    Ok(Grounding {
        on: true,
        parts: grounded,
        embedded,
        total: eligible,
    })
}

/// For `neuro_status`.
pub fn embed_status() -> String {
    match crate::neuro_embed::active_config() {
        Some(cfg) => format!(
            "Meaning: on ({} at {}). Plans ground each request, and each of its parts, in the code by meaning; neuro_search and neuro_recall rank by meaning too.",
            cfg.model, cfg.base_url
        ),
        None => "Meaning: off (no embedding model in Settings → Account → Embed model); plans, neuro_search and neuro_recall match by words and the call graph.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grounding_keeps_the_symbols_that_stand_out_for_a_part() {
        let chunk = |name: &str| ChunkRef {
            path: "src/menu.ts".into(),
            name: Some(name.into()),
            kind: "function",
            start: 1,
            end: 9,
            stamp: 0,
        };
        let names = [
            "closeMenu",
            "openMenu",
            "formatDate",
            "clamp",
            "renderFooter",
            "parseCsv",
            "saveScore",
            "loadScore",
        ];
        let chunks: Vec<ChunkRef> = names.iter().copied().map(chunk).collect();
        let unit = |x: f32, y: f32| crate::neuro_vectors::quantize(&[x, y, 0.05]).unwrap();
        let vecs_owned = [
            unit(0.99, 0.1),
            unit(0.7, 0.7),
            unit(0.1, 0.99),
            unit(0.15, 0.98),
            unit(0.12, 0.99),
            unit(0.1, 0.97),
            unit(0.2, 0.95),
            unit(0.18, 0.96),
        ];
        let vecs: Vec<Option<&crate::neuro_vectors::QVec>> = vecs_owned.iter().map(Some).collect();
        let query = unit(1.0, 0.0);
        let out = rank_grounded(&chunks, &vecs, &query, 5);
        assert_eq!(
            out.iter()
                .map(|g| g.name.as_deref().unwrap())
                .collect::<Vec<_>>(),
            vec!["closeMenu"]
        );
        assert!(out[0].z >= GROUND_MIN_Z && out[0].similarity > 0.9 && out[0].strength >= 0.5);
        // Too few vectors to tell what stands out: nothing is grounded.
        assert!(rank_grounded(&chunks[..2], &vecs[..2], &query, 5).is_empty());
        // A large workspace needs a clearer match than a small one.
        assert!(standout_z(12_000) > standout_z(1_000) && standout_z(1_000) > standout_z(50));
        assert!(
            (standout_z(1_000) - 3.5).abs() < 0.1,
            "{}",
            standout_z(1_000)
        );
        assert!(standout_z(7).is_infinite());
    }

    fn classes(text: &str, lang: Lang) -> String {
        classify(text, lang)
            .iter()
            .map(|c| match *c {
                CODE => 'c',
                COMMENT => '#',
                _ => 's',
            })
            .collect()
    }

    fn code_hits(text: &str, name: &str, lang: Lang) -> Vec<usize> {
        let cls = classify(text, lang);
        occurrences(text, name, lang, &cls)
            .into_iter()
            .filter(|o| o.class == CODE)
            .map(|o| o.line)
            .collect()
    }

    #[test]
    fn js_strings_comments_templates_and_regex() {
        let src = "const a = foo(); // foo\nconst s = 'foo' + `x ${foo} y`;\n/* foo */ let r = /foo/g; bar(foo)\n";
        assert_eq!(code_hits(src, "foo", Lang::Js), vec![1, 2, 3]);
        let cls = classes("x = `a${b}c`", Lang::Js);
        assert_eq!(cls, "ccccsssscsss");
    }

    #[test]
    fn rust_lifetimes_chars_raw_strings_nested_comments() {
        let src = "fn f<'a>(x: &'a str) -> char { 'x' }\nlet s = r#\"name \"q\" name\"#; /* a /* name */ name */ name();\n";
        let hits = code_hits(src, "name", Lang::Rust);
        assert_eq!(hits, vec![2]);
        let cls = classify(src, Lang::Rust);
        let call = src.rfind("name()").unwrap();
        assert_eq!(cls[call], CODE);
    }

    #[test]
    fn python_fstrings_and_triple_quotes() {
        let src = "def go(x):\n    \"\"\"go docs\"\"\"\n    return f\"{go(x)} go\"  # go\n";
        assert_eq!(code_hits(src, "go", Lang::Python), vec![1, 3]);
    }

    #[test]
    fn markup_only_scripts_are_code() {
        let src = "<p>Don't call go here</p>\n<script>\nfunction go() {}\ngo();\n</script>\n";
        assert_eq!(code_hits(src, "go", Lang::Markup), vec![3, 4]);
    }

    #[test]
    fn lua_long_strings_and_comments() {
        let src = "--[[ run ]] local x = [==[ run ]==] run()\n-- run\n";
        assert_eq!(code_hits(src, "run", Lang::Lua), vec![1]);
    }

    #[test]
    fn css_names_keep_dashes() {
        let src = ".btn { color: red }\n.btn-primary { }\n/* .btn */\n";
        assert_eq!(code_hits(src, "btn", Lang::Css), vec![1]);
    }

    #[test]
    fn kinds_are_recognised() {
        let line = "  total = compute(x) + obj.compute + compute";
        let b = line.as_bytes();
        let first = line.find("compute").unwrap();
        assert_eq!(usage_kind(b, first, 7, Lang::Js, line).0, "call");
        let member = line.find("obj.compute").unwrap() + 4;
        assert_eq!(usage_kind(b, member, 7, Lang::Js, line), ("member", true));
        let w = line.find("total").unwrap();
        assert_eq!(usage_kind(b, w, 5, Lang::Js, line).0, "write");
        let imp = "import { compute } from './m'";
        assert_eq!(usage_kind(imp.as_bytes(), 9, 7, Lang::Js, imp).0, "import");
    }

    #[test]
    fn names_are_validated() {
        assert!(validate_name("newName", Lang::Js).is_ok());
        assert!(validate_name("$x", Lang::Js).is_ok());
        assert!(validate_name("class", Lang::Js).is_err());
        assert!(validate_name("9x", Lang::Rust).is_err());
        assert!(validate_name("fn", Lang::Rust).is_err());
        assert!(validate_name("btn-main", Lang::Css).is_ok());
    }

    #[test]
    fn replacements_apply_back_to_front() {
        let text = "a foo b foo\nfoo";
        let reps = vec![
            Replace {
                byte: 2,
                len: 3,
                with: "bar".into(),
            },
            Replace {
                byte: 8,
                len: 3,
                with: "bar".into(),
            },
            Replace {
                byte: 12,
                len: 3,
                with: "bar".into(),
            },
        ];
        let (out, n, lines) = apply_replacements(text, reps);
        assert_eq!(out, "a bar b bar\nbar");
        assert_eq!(n, 3);
        assert_eq!(lines, vec![1, 2]);
    }

    #[test]
    fn lexical_rename_end_to_end() {
        let root = std::env::temp_dir().join(format!("bb-intel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "pub fn load_items() -> u32 { 1 }\n// load_items is cached\npub fn run() -> u32 { load_items() + 1 }\n").unwrap();
        std::fs::write(
            root.join("src/main.rs"),
            "fn main() { let n = crate::load_items(); println!(\"load_items {n}\"); }\n",
        )
        .unwrap();
        let args = json!({ "name": "load_items", "new_name": "fetch_items" });
        let preview = rename(
            &json!({ "name": "load_items", "new_name": "fetch_items", "dry_run": true }),
            Some(&root),
        )
        .unwrap();
        assert!(preview.contains("Would rename"), "{preview}");
        let out = rename(&args, Some(&root)).unwrap();
        assert!(out.contains("3 occurrence(s) in 2 file(s)"), "{out}");
        let lib = std::fs::read_to_string(root.join("src/lib.rs")).unwrap();
        assert!(
            lib.contains("pub fn fetch_items()") && lib.contains("fetch_items() + 1"),
            "{lib}"
        );
        assert!(lib.contains("// load_items is cached"), "{lib}");
        let main = std::fs::read_to_string(root.join("src/main.rs")).unwrap();
        assert!(
            main.contains("crate::fetch_items()") && main.contains("\"load_items {n}\""),
            "{main}"
        );
        let refused = rename(
            &json!({ "name": "fetch_items", "new_name": "run" }),
            Some(&root),
        )
        .unwrap_err();
        assert!(refused.contains("already defined"), "{refused}");
        let used = usages(&json!({ "name": "fetch_items" }), Some(&root)).unwrap();
        assert!(used.contains("3 usage(s) in 2 file(s)"), "{used}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
