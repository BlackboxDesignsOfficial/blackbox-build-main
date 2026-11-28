//! Deterministic file checks for the neurosymbolic MCP server (`neuro_verify`).
//!
//! Rust port of `src/lib/neuroVerify.ts`, so the model's mid-turn check and the
//! app's turn-end check agree. JSON is really parsed; code gets a lexer-aware
//! bracket scan that skips strings, comments, template literals (with `${}`
//! nesting), JS regex literals, Rust lifetimes / char literals / raw strings,
//! Python triple quotes and Lua long brackets. Rules from symbolic memory that
//! carry a `pattern` are enforced with `regex`.

use regex::{Regex, RegexBuilder};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Js,
    Rust,
    Python,
    C,
    Css,
    Scss,
    Lua,
    Json,
    Markup,
    Prose,
    None,
}

pub fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub fn language_for(path: &str) -> Lang {
    let base = base_name(path).to_ascii_lowercase();
    let Some(dot) = base.rfind('.') else {
        return Lang::None;
    };
    if dot == 0 {
        return Lang::None;
    }
    match &base[dot + 1..] {
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" => Lang::Js,
        "rs" => Lang::Rust,
        "py" | "pyw" | "pyi" | "gd" => Lang::Python,
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" | "cs" | "java" | "kt" | "kts"
        | "go" | "swift" | "dart" | "scala" | "glsl" | "hlsl" => Lang::C,
        "css" => Lang::Css,
        "scss" | "less" => Lang::Scss,
        "lua" | "luau" => Lang::Lua,
        "json" | "jsonc" | "json5" => Lang::Json,
        "html" | "htm" | "xhtml" | "vue" | "svelte" => Lang::Markup,
        "md" | "mdx" | "txt" | "rst" | "adoc" | "log" | "csv" | "tsv" => Lang::Prose,
        _ => Lang::None,
    }
}

struct Profile {
    line: &'static [&'static str],
    block: &'static [(&'static str, &'static str)],
    nest_block: bool,
    quotes: &'static str,
    multi_quotes: &'static str,
    triple: bool,
    template: bool,
    regex: bool,
    rust: bool,
    lua_long: bool,
    line_comment_needs_gap: bool,
}

const C_BLOCK: &[(&str, &str)] = &[("/*", "*/")];

fn profile(lang: Lang) -> Option<Profile> {
    let base = Profile {
        line: &[],
        block: &[],
        nest_block: false,
        quotes: "",
        multi_quotes: "",
        triple: false,
        template: false,
        regex: false,
        rust: false,
        lua_long: false,
        line_comment_needs_gap: false,
    };
    Some(match lang {
        Lang::Js | Lang::Markup => Profile { line: &["//"], block: C_BLOCK, quotes: "'\"", template: true, regex: true, ..base },
        Lang::Rust => Profile { line: &["//"], block: C_BLOCK, nest_block: true, multi_quotes: "\"", rust: true, ..base },
        Lang::Python => Profile { line: &["#"], quotes: "'\"", triple: true, ..base },
        Lang::C => Profile { line: &["//"], block: C_BLOCK, quotes: "'\"", multi_quotes: "`", triple: true, ..base },
        Lang::Css => Profile { block: C_BLOCK, quotes: "'\"", ..base },
        Lang::Scss => Profile { line: &["//"], block: C_BLOCK, quotes: "'\"", line_comment_needs_gap: true, ..base },
        Lang::Lua => Profile { line: &["--"], quotes: "'\"", lua_long: true, ..base },
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct Verdict {
    pub ok: bool,
    pub checked: String,
    pub issue: Option<Issue>,
}

const REGEX_PREV: &str = "(,=:[!&|?{};+-*%~^";
const REGEX_WORDS: &[&str] = &[
    "return", "typeof", "case", "do", "else", "in", "of", "new", "delete", "void", "throw",
    "instanceof", "yield", "await",
];

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

fn starts(s: &[char], i: usize, pat: &str) -> bool {
    for (k, c) in (i..).zip(pat.chars()) {
        if s.get(k) != Some(&c) {
            return false;
        }
    }
    true
}

fn find(s: &[char], from: usize, pat: &str) -> Option<usize> {
    let first = pat.chars().next()?;
    let mut k = from;
    while k < s.len() {
        if s[k] == first && starts(s, k, pat) {
            return Some(k);
        }
        k += 1;
    }
    None
}

/// Length of a Rust char literal at `i` (`'x'`, `'\n'`, `'\x7f'`, `'\u{1F600}'`), or None (a lifetime).
fn rust_char_len(s: &[char], i: usize) -> Option<usize> {
    let c1 = *s.get(i + 1)?;
    if c1 == '\\' {
        let c2 = *s.get(i + 2)?;
        if c2 == 'x'
            && s.get(i + 3).is_some_and(|c| c.is_ascii_hexdigit())
            && s.get(i + 4).is_some_and(|c| c.is_ascii_hexdigit())
            && s.get(i + 5) == Some(&'\'')
        {
            return Some(6);
        }
        if c2 == 'u' && s.get(i + 3) == Some(&'{') {
            let mut k = i + 4;
            let mut n = 0;
            while k < s.len() && s[k].is_ascii_hexdigit() && n < 6 {
                k += 1;
                n += 1;
            }
            if n >= 1 && s.get(k) == Some(&'}') && s.get(k + 1) == Some(&'\'') {
                return Some(k + 2 - i);
            }
        }
        if c2 != '\n' && s.get(i + 3) == Some(&'\'') {
            return Some(4);
        }
        return None;
    }
    if c1 == '\'' || c1 == '\n' {
        return None;
    }
    if s.get(i + 2) == Some(&'\'') {
        return Some(3);
    }
    None
}

struct Open {
    ch: char,
    line: usize,
    col: usize,
    interp: bool,
}

struct Scanner<'a> {
    s: &'a [char],
    p: &'a Profile,
    i: usize,
    line: usize,
    line_start: usize,
    offset: usize,
    stack: Vec<Open>,
    issue: Option<Issue>,
    open_at_end: &'static str,
    delta: [i64; 3],
}

#[derive(PartialEq)]
enum TemplateEnd {
    Closed,
    Interp,
    Eof,
}

impl<'a> Scanner<'a> {
    fn col(&self, at: usize) -> usize {
        at.saturating_sub(self.line_start) + 1
    }

    fn jump(&mut self, j: usize) {
        let end = j.min(self.s.len());
        let mut k = self.i;
        while k < end {
            if self.s[k] == '\n' {
                self.line += 1;
                self.line_start = k + 1;
            }
            k += 1;
        }
        if end > self.i {
            self.i = end;
        }
    }

    fn report(&mut self, message: String, line: usize, col: Option<usize>) {
        if self.issue.is_none() {
            self.issue = Some(Issue { line: Some(line + self.offset), column: col, message });
        }
    }

    fn template_body(&mut self) -> TemplateEnd {
        let mut j = self.i;
        while j < self.s.len() {
            let c = self.s[j];
            if c == '\\' {
                j += 2;
                continue;
            }
            if c == '`' {
                self.jump(j + 1);
                return TemplateEnd::Closed;
            }
            if c == '$' && self.s.get(j + 1) == Some(&'{') {
                self.jump(j);
                let col = self.col(j);
                self.stack.push(Open { ch: '{', line: self.line, col, interp: true });
                self.delta[2] += 1;
                self.jump(j + 2);
                return TemplateEnd::Interp;
            }
            j += 1;
        }
        let n = self.s.len();
        self.jump(n);
        TemplateEnd::Eof
    }
}

fn bracket_index(c: char) -> usize {
    match c {
        '(' | ')' => 0,
        '[' | ']' => 1,
        _ => 2,
    }
}

fn opener_for(c: char) -> char {
    match c {
        ')' => '(',
        ']' => '[',
        _ => '{',
    }
}

fn scan<'a>(s: &'a [char], p: &'a Profile, offset: usize, stop_at_first: bool) -> Scanner<'a> {
    let mut sc = Scanner {
        s,
        p,
        i: 0,
        line: 1,
        line_start: 0,
        offset,
        stack: Vec::new(),
        issue: None,
        open_at_end: "",
        delta: [0; 3],
    };
    run_scan(&mut sc, stop_at_first);
    sc
}

fn run_scan(sc: &mut Scanner<'_>, stop_at_first: bool) {
    let s = sc.s;
    let p = sc.p;
    let n = s.len();
    let mut prev: Option<char> = None;
    let mut prev_word = String::new();

    while sc.i < n {
        if sc.issue.is_some() && stop_at_first {
            break;
        }
        let i = sc.i;
        let ch = s[i];

        if ch == '\n' {
            sc.line += 1;
            sc.line_start = i + 1;
            sc.i += 1;
            continue;
        }
        if ch == ' ' || ch == '\t' || ch == '\r' {
            sc.i += 1;
            continue;
        }

        if p.lua_long {
            let is_comment = starts(s, i, "--[");
            let at = if is_comment { i + 2 } else { i };
            if s.get(at) == Some(&'[') {
                let mut k = at + 1;
                let mut level = 0;
                while s.get(k) == Some(&'=') {
                    level += 1;
                    k += 1;
                }
                if s.get(k) == Some(&'[') {
                    let close = format!("]{}]", "=".repeat(level));
                    match find(s, k + 1, &close) {
                        None => {
                            let col = sc.col(i);
                            let line = sc.line;
                            sc.report(
                                if is_comment { "Unterminated long comment opened here." } else { "Unterminated long string opened here." }.into(),
                                line,
                                Some(col),
                            );
                            if sc.open_at_end.is_empty() {
                                sc.open_at_end = if is_comment { "comment" } else { "string" };
                            }
                            sc.jump(n);
                        }
                        Some(end) => {
                            sc.jump(end + close.chars().count());
                            if !is_comment {
                                prev = Some(']');
                                prev_word.clear();
                            }
                        }
                    }
                    continue;
                }
            }
        }

        if let Some(tok) = p.line.iter().find(|tok| starts(s, i, tok)) {
            let _ = tok;
            let gap_ok = !p.line_comment_needs_gap
                || i == 0
                || matches!(s[i - 1], ' ' | '\t' | '\r' | '\n' | ';' | '{' | '}');
            if gap_ok {
                let mut k = i;
                while k < n && s[k] != '\n' {
                    k += 1;
                }
                sc.i = k;
                continue;
            }
        }

        if let Some((open, close)) = p.block.iter().find(|(open, _)| starts(s, i, open)) {
            let mut depth = 1;
            let mut j = i + open.chars().count();
            while j < n && depth > 0 {
                if p.nest_block && starts(s, j, open) {
                    depth += 1;
                    j += open.chars().count();
                    continue;
                }
                if starts(s, j, close) {
                    depth -= 1;
                    j += close.chars().count();
                    continue;
                }
                j += 1;
            }
            if depth > 0 {
                let col = sc.col(i);
                let line = sc.line;
                sc.report("Unterminated block comment opened here.".into(), line, Some(col));
                if sc.open_at_end.is_empty() {
                    sc.open_at_end = "comment";
                }
            }
            sc.jump(j);
            continue;
        }

        if p.rust {
            if (ch == 'r' || ch == 'b') && !(i > 0 && is_ident(s[i - 1])) {
                let mut k = i;
                if s[k] == 'b' {
                    k += 1;
                }
                if s.get(k) == Some(&'r') {
                    k += 1;
                    let mut hashes = 0;
                    while s.get(k) == Some(&'#') {
                        hashes += 1;
                        k += 1;
                    }
                    if s.get(k) == Some(&'"') {
                        let close = format!("\"{}", "#".repeat(hashes));
                        match find(s, k + 1, &close) {
                            None => {
                                let col = sc.col(i);
                                let line = sc.line;
                                sc.report("Unterminated raw string opened here.".into(), line, Some(col));
                                if sc.open_at_end.is_empty() {
                                    sc.open_at_end = "string";
                                }
                                sc.jump(n);
                            }
                            Some(end) => sc.jump(end + close.chars().count()),
                        }
                        prev = Some('"');
                        prev_word.clear();
                        continue;
                    }
                }
            }
            if ch == '\'' {
                if let Some(len) = rust_char_len(s, i) {
                    sc.jump(i + len);
                    prev = Some('\'');
                    prev_word.clear();
                } else {
                    sc.i += 1; // a lifetime or a loop label
                }
                continue;
            }
        }

        if p.triple && (starts(s, i, "\"\"\"") || starts(s, i, "'''")) {
            let q: String = s[i..i + 3].iter().collect();
            let mut j = i + 3;
            while j < n {
                if s[j] == '\\' {
                    j += 2;
                    continue;
                }
                if starts(s, j, &q) {
                    break;
                }
                j += 1;
            }
            if j >= n {
                let col = sc.col(i);
                let line = sc.line;
                sc.report("Unterminated triple-quoted string opened here.".into(), line, Some(col));
                if sc.open_at_end.is_empty() {
                    sc.open_at_end = "string";
                }
                sc.jump(n);
                continue;
            }
            sc.jump(j + 3);
            prev = q.chars().next();
            prev_word.clear();
            continue;
        }

        if p.template && ch == '`' {
            let start_line = sc.line;
            let start_col = sc.col(i);
            sc.jump(i + 1);
            if sc.template_body() == TemplateEnd::Eof {
                sc.report("Unterminated template literal opened here.".into(), start_line, Some(start_col));
                if sc.open_at_end.is_empty() {
                    sc.open_at_end = "template";
                }
            }
            prev = Some('`');
            prev_word.clear();
            continue;
        }

        if p.multi_quotes.contains(ch) {
            let mut j = i + 1;
            while j < n {
                if s[j] == '\\' && ch != '`' {
                    j += 2;
                    continue;
                }
                if s[j] == ch {
                    break;
                }
                j += 1;
            }
            if j >= n {
                let col = sc.col(i);
                let line = sc.line;
                sc.report("Unterminated string opened here.".into(), line, Some(col));
                if sc.open_at_end.is_empty() {
                    sc.open_at_end = "string";
                }
                sc.jump(n);
                continue;
            }
            sc.jump(j + 1);
            prev = Some(ch);
            prev_word.clear();
            continue;
        }

        if p.quotes.contains(ch) {
            let mut j = i + 1;
            let mut closed = false;
            while j < n {
                let c = s[j];
                if c == '\\' {
                    j += 2;
                    continue;
                }
                if c == '\n' {
                    break;
                }
                if c == ch {
                    closed = true;
                    break;
                }
                j += 1;
            }
            if closed {
                sc.jump(j + 1);
                prev = Some(ch);
                prev_word.clear();
            } else {
                sc.i += 1; // an apostrophe in JSX text, not a string
            }
            continue;
        }

        if p.regex && ch == '/' {
            let allowed = prev.is_none()
                || (prev_word.is_empty() && prev.is_some_and(|c| REGEX_PREV.contains(c)))
                || REGEX_WORDS.contains(&prev_word.as_str());
            if allowed {
                let mut j = i + 1;
                let mut in_class = false;
                let mut ok = false;
                while j < n {
                    let c = s[j];
                    if c == '\n' {
                        break;
                    }
                    if c == '\\' {
                        j += 2;
                        continue;
                    }
                    if c == '[' {
                        in_class = true;
                    } else if c == ']' {
                        in_class = false;
                    } else if c == '/' && !in_class {
                        ok = true;
                        break;
                    }
                    j += 1;
                }
                if ok {
                    j += 1;
                    while j < n && s[j].is_ascii_alphabetic() {
                        j += 1;
                    }
                    sc.jump(j);
                    prev = Some('a');
                    prev_word.clear();
                    continue;
                }
            }
            prev = Some('/');
            prev_word.clear();
            sc.i += 1;
            continue;
        }

        if is_ident(ch) {
            let mut j = i + 1;
            while j < n && is_ident(s[j]) {
                j += 1;
            }
            prev_word = s[i..j].iter().collect();
            prev = Some(s[j - 1]);
            sc.i = j;
            continue;
        }

        if matches!(ch, '(' | '[' | '{') {
            let col = sc.col(i);
            let line = sc.line;
            sc.stack.push(Open { ch, line, col, interp: false });
            sc.delta[bracket_index(ch)] += 1;
            prev = Some(ch);
            prev_word.clear();
            sc.i += 1;
            continue;
        }

        if matches!(ch, ')' | ']' | '}') {
            sc.delta[bracket_index(ch)] -= 1;
            let col = sc.col(i);
            let line = sc.line;
            match sc.stack.pop() {
                None => sc.report(format!("Unmatched closing \"{ch}\" — there is no opening bracket for it."), line, Some(col)),
                Some(top) if top.ch != opener_for(ch) => {
                    let opened = top.line + sc.offset;
                    sc.report(
                        format!("Mismatched bracket: \"{}\" opened on line {opened} is closed by \"{ch}\".", top.ch),
                        line,
                        Some(col),
                    );
                }
                Some(top) if top.interp => {
                    sc.i += 1;
                    let start_line = sc.line;
                    if sc.template_body() == TemplateEnd::Eof {
                        sc.report("Unterminated template literal.".into(), start_line, None);
                        if sc.open_at_end.is_empty() {
                            sc.open_at_end = "template";
                        }
                    }
                    prev = Some('`');
                    prev_word.clear();
                    continue;
                }
                Some(_) => {}
            }
            prev = Some(ch);
            prev_word.clear();
            sc.i += 1;
            continue;
        }

        prev = Some(if ch == '>' && i > 0 && s[i - 1] == '=' { '=' } else { ch });
        prev_word.clear();
        sc.i += 1;
    }

    if sc.issue.is_none() {
        if let Some(top) = sc.stack.last() {
            let message = if top.interp {
                "Unterminated ${…} in a template literal opened here.".to_string()
            } else {
                format!("Unclosed \"{}\" opened here — {} bracket(s) never closed.", top.ch, sc.stack.len())
            };
            let (line, col) = (top.line, top.col);
            sc.report(message, line, Some(col));
        }
    }
}

/// Scan and keep only the verdict.
fn scan_issue(text: &str, p: &Profile, offset: usize) -> Option<Issue> {
    let chars: Vec<char> = text.chars().collect();
    scan(&chars, p, offset, true).issue
}

/// Net bracket shape of a fragment, for blaming an edit (same as the TS `bracketShape`).
/// Kept in step with the TS port; the app's turn-end attribution uses that copy.
#[allow(dead_code)]
pub fn bracket_shape(fragment: &str, path: &str) -> String {
    let lang = language_for(path);
    let Some(p) = profile(if lang == Lang::Markup { Lang::Js } else { lang }) else {
        return String::new();
    };
    let chars: Vec<char> = fragment.chars().collect();
    let sc = scan(&chars, &p, 0, false);
    format!("{},{},{},{}", sc.delta[0], sc.delta[1], sc.delta[2], sc.open_at_end)
}

/* ------------------------------------------------------------------ */
/* JSON and markup                                                     */
/* ------------------------------------------------------------------ */

pub fn strip_jsonc(text: &str) -> String {
    let s: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < s.len() {
        let ch = s[i];
        if ch == '"' {
            let mut j = i + 1;
            while j < s.len() && s[j] != '"' {
                j += if s[j] == '\\' { 2 } else { 1 };
            }
            let end = (j + 1).min(s.len());
            out.extend(&s[i..end]);
            i = end;
            continue;
        }
        if ch == '/' && s.get(i + 1) == Some(&'/') {
            while i < s.len() && s[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && s.get(i + 1) == Some(&'*') {
            i = find(&s, i + 2, "*/").map(|k| k + 2).unwrap_or(s.len());
            continue;
        }
        out.push(ch);
        i += 1;
    }
    let trailing = Regex::new(r",(\s*[}\]])").expect("static regex");
    trailing.replace_all(&out, "$1").into_owned()
}

fn check_json(text: &str) -> Option<Issue> {
    let body = text.trim_start_matches('\u{feff}');
    match serde_json::from_str::<serde_json::Value>(body) {
        Ok(_) => None,
        Err(e) => {
            if serde_json::from_str::<serde_json::Value>(&strip_jsonc(body)).is_ok() {
                return None;
            }
            Some(Issue { line: Some(e.line()), column: Some(e.column()), message: e.to_string() })
        }
    }
}

const JS_TYPES: &[&str] = &[
    "module", "text/javascript", "application/javascript", "text/babel", "text/jsx", "ts", "typescript",
];

fn script_blocks(text: &str) -> Vec<(String, usize)> {
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("<script") {
        let start = from + rel;
        let after = start + "<script".len();
        let Some(next) = lower[after..].chars().next() else { break };
        if !(next.is_whitespace() || next == '>') {
            from = after;
            continue;
        }
        let Some(gt_rel) = lower[after..].find('>') else { break };
        let gt = after + gt_rel;
        let attrs = &lower[after..gt];
        let Some(close_rel) = lower[gt + 1..].find("</script") else { break };
        let close = gt + 1 + close_rel;
        from = close + "</script".len();
        if let Some(t) = attrs.find("type") {
            let rest = attrs[t + 4..].trim_start();
            if let Some(rest) = rest.strip_prefix('=') {
                let value: String = rest
                    .trim_start()
                    .trim_start_matches(['"', '\''])
                    .chars()
                    .take_while(|c| !matches!(c, '"' | '\'' | ' ' | '>'))
                    .collect();
                if !value.is_empty() && !JS_TYPES.contains(&value.as_str()) {
                    continue;
                }
            }
        }
        let body = &text[gt + 1..close];
        if body.trim().is_empty() {
            continue;
        }
        let offset = text[..gt + 1].matches('\n').count();
        out.push((body.to_string(), offset));
    }
    out
}

pub fn check_syntax(path: &str, text: &str) -> Verdict {
    let lang = language_for(path);
    match lang {
        Lang::Json => {
            let issue = check_json(text);
            Verdict { ok: issue.is_none(), checked: "json".into(), issue }
        }
        Lang::Markup => {
            let blocks = script_blocks(text);
            let js = profile(Lang::Js).expect("js profile");
            for (body, offset) in &blocks {
                if let Some(issue) = scan_issue(body, &js, *offset) {
                    return Verdict { ok: false, checked: format!("script blocks ({})", blocks.len()), issue: Some(issue) };
                }
            }
            let checked = if blocks.is_empty() { "nothing parseable".to_string() } else { format!("script blocks ({})", blocks.len()) };
            Verdict { ok: true, checked, issue: None }
        }
        Lang::Prose => Verdict { ok: true, checked: "prose (not parsed)".into(), issue: None },
        _ => match profile(lang) {
            None => Verdict { ok: true, checked: "not checked".into(), issue: None },
            Some(p) => {
                let issue = scan_issue(text, &p, 0);
                Verdict { ok: issue.is_none(), checked: "bracket balance".into(), issue }
            }
        },
    }
}

/* ------------------------------------------------------------------ */
/* Enforceable rules                                                   */
/* ------------------------------------------------------------------ */

#[derive(Clone, Debug)]
pub struct Rule {
    pub id: String,
    pub content: String,
    pub pattern: String,
    pub present: bool,
    pub files: Option<String>,
}

pub fn rule_from_entry(entry: &crate::neuro_memory::MemoryEntry) -> Option<Rule> {
    if entry.kind != "rule" {
        return None;
    }
    let pattern = entry.metadata.get("pattern")?.as_str()?.trim().to_string();
    if pattern.is_empty() || to_regex(&pattern).is_none() {
        return None;
    }
    let polarity = entry
        .metadata
        .get("polarity")
        .and_then(|v| v.as_str())
        .unwrap_or("absent")
        .to_ascii_lowercase();
    let files = entry
        .metadata
        .get("files")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some(Rule {
        id: entry.id.clone(),
        content: entry.content.clone(),
        pattern,
        present: matches!(polarity.as_str(), "present" | "must" | "require"),
        files,
    })
}

/// `/body/flags` as written; anything else case-insensitive.
pub fn to_regex(value: &str) -> Option<Regex> {
    let v = value.trim();
    if v.len() >= 2 && v.starts_with('/') {
        if let Some(end) = v.rfind('/') {
            if end > 0 {
                let flags = &v[end + 1..];
                if flags.chars().all(|c| "gimsuy".contains(c)) {
                    return RegexBuilder::new(&v[1..end])
                        .case_insensitive(flags.contains('i'))
                        .multi_line(flags.contains('m'))
                        .dot_matches_new_line(flags.contains('s'))
                        .build()
                        .ok();
                }
            }
        }
    }
    RegexBuilder::new(v).case_insensitive(true).build().ok()
}

pub fn glob_to_regex(glob: &str) -> Option<Regex> {
    let g: Vec<char> = glob.trim().replace('\\', "/").chars().collect();
    let mut body = String::new();
    let mut i = 0;
    while i < g.len() {
        if starts(&g, i, "**/") {
            body.push_str("(?:.*/)?");
            i += 3;
            continue;
        }
        if starts(&g, i, "**") {
            body.push_str(".*");
            i += 2;
            continue;
        }
        let ch = g[i];
        match ch {
            '*' => body.push_str("[^/]*"),
            '?' => body.push_str("[^/]"),
            '{' => {
                if let Some(end) = g[i..].iter().position(|c| *c == '}') {
                    let inner: String = g[i + 1..i + end].iter().collect();
                    let options: Vec<String> = inner.split(',').map(|o| regex::escape(o.trim())).collect();
                    body.push_str(&format!("(?:{})", options.join("|")));
                    i += end + 1;
                    continue;
                }
                body.push_str("\\{");
            }
            _ => body.push_str(&regex::escape(&ch.to_string())),
        }
        i += 1;
    }
    let has_slash = g.contains(&'/');
    let full = if has_slash { format!("(?:^|/){body}$") } else { format!("^{body}$") };
    RegexBuilder::new(&full).case_insensitive(true).build().ok()
}

pub fn rule_applies_to(rule: &Rule, path: &str) -> bool {
    let Some(files) = &rule.files else { return true };
    let Some(re) = glob_to_regex(files) else { return false };
    let normal = path.replace('\\', "/");
    if files.contains('/') {
        re.is_match(&normal)
    } else {
        re.is_match(base_name(&normal))
    }
}

/// `Some((line, message))` when the rule is broken in `text`.
pub fn rule_violation(rule: &Rule, text: &str) -> Option<(Option<usize>, String)> {
    let re = to_regex(&rule.pattern)?;
    match re.find(text) {
        Some(m) if !rule.present => {
            let line = text[..m.start()].matches('\n').count() + 1;
            Some((Some(line), format!("forbidden pattern /{}/ found", rule.pattern.trim_matches('/'))))
        }
        None if rule.present => Some((None, format!("required pattern /{}/ is missing", rule.pattern.trim_matches('/')))),
        _ => None,
    }
}
