//! The syntax scanner's main loop (kept apart from neuro_verify.rs).

use super::*;

pub(super) fn run_scan(sc: &mut Scanner<'_>, stop_at_first: bool) {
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
                                if is_comment {
                                    "Unterminated long comment opened here."
                                } else {
                                    "Unterminated long string opened here."
                                }
                                .into(),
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
                sc.report(
                    "Unterminated block comment opened here.".into(),
                    line,
                    Some(col),
                );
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
                                sc.report(
                                    "Unterminated raw string opened here.".into(),
                                    line,
                                    Some(col),
                                );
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
                sc.report(
                    "Unterminated triple-quoted string opened here.".into(),
                    line,
                    Some(col),
                );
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
                sc.report(
                    "Unterminated template literal opened here.".into(),
                    start_line,
                    Some(start_col),
                );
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
            sc.stack.push(Open {
                ch,
                line,
                col,
                interp: false,
            });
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
                None => sc.report(
                    format!("Unmatched closing \"{ch}\" — there is no opening bracket for it."),
                    line,
                    Some(col),
                ),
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

        prev = Some(if ch == '>' && i > 0 && s[i - 1] == '=' {
            '='
        } else {
            ch
        });
        prev_word.clear();
        sc.i += 1;
    }

    if sc.issue.is_none() {
        if let Some(top) = sc.stack.last() {
            let message = if top.interp {
                "Unterminated ${…} in a template literal opened here.".to_string()
            } else {
                format!(
                    "Unclosed \"{}\" opened here — {} bracket(s) never closed.",
                    top.ch,
                    sc.stack.len()
                )
            };
            let (line, col) = (top.line, top.col);
            sc.report(message, line, Some(col));
        }
    }
}
