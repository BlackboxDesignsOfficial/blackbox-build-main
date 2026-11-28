//! Okapi BM25 plus the symbolic fusion used by the neurosymbolic ranker.
//!
//! Ported from the atom-mcp training (`lib/index/bm25.js`, `tokenizer.js`,
//! `lib/index/store.js` search, `lib/agents/bm25-memory.js`):
//!
//!   score = BM25 · (1 + 0.6 · coverage) + exactNamePart · 2.5 + pathHit · 0.4
//!
//! k1 = 1.2, b = 0.75. Identifiers contribute their whole form and their
//! camelCase / snake_case parts, so `getScreenLineCount` meets "screen line".
//! No embeddings. Ask twice, get the same order.

const K1: f64 = 1.2;
const B: f64 = 0.75;

const STOPWORDS: &[&str] = &[
    "the", "and", "for", "that", "this", "with", "from", "not", "are", "was", "you", "your", "but",
    "has", "have", "had", "his", "her", "its", "they", "them", "then", "than", "were",
];

fn is_stop(word: &str) -> bool {
    STOPWORDS.contains(&word)
}

fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}'
    )
}

/// CamelCase / snake_case / dotted parts, lowercased. No whole-form token.
pub fn split_identifier(raw: &str) -> Vec<String> {
    let mut parts = Vec::new();
    for chunk in raw.split(|c: char| !c.is_ascii_alphanumeric()) {
        if chunk.is_empty() {
            continue;
        }
        let chars: Vec<char> = chunk.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c.is_ascii_digit() {
                let start = i;
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                parts.push(chars[start..i].iter().collect());
                continue;
            }
            if c.is_ascii_uppercase() {
                let start = i;
                i += 1;
                while i < chars.len() && chars[i].is_ascii_uppercase() {
                    i += 1;
                }
                // HTTPServer → "HTTP" + "Server", not "HTTPS" + "erver".
                if i < chars.len() && chars[i].is_ascii_lowercase() && i - start > 1 {
                    i -= 1;
                }
                // One capital before a lowercase letter starts a word ("Server"),
                // it is not an acronym. `i` has already stepped past that capital.
                if i == start + 1 && i < chars.len() && chars[i].is_ascii_lowercase() {
                    i = start;
                } else {
                    parts.push(
                        chars[start..i]
                            .iter()
                            .collect::<String>()
                            .to_ascii_lowercase(),
                    );
                    continue;
                }
            }
            let start = i;
            if chars[i].is_ascii_uppercase() {
                i += 1;
            }
            while i < chars.len() && (chars[i].is_ascii_lowercase() || chars[i].is_ascii_digit()) {
                i += 1;
            }
            if i == start {
                i += 1;
                continue;
            }
            parts.push(
                chars[start..i]
                    .iter()
                    .collect::<String>()
                    .to_ascii_lowercase(),
            );
        }
    }
    parts
}

/// Whole identifiers plus their parts. Drops 1-char latin, stopwords, and blobs over 80 chars.
pub fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if is_cjk(c) {
            tokens.push(c.to_string());
            i += 1;
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            if (2..=80).contains(&raw.len()) {
                tokens.push(raw);
            }
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' || c == '$' {
            let start = i;
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            if raw.len() > 80 {
                continue;
            }
            let whole = raw.to_ascii_lowercase();
            if whole.len() >= 2 && !is_stop(&whole) {
                tokens.push(whole.clone());
            }
            let parts = split_identifier(&raw);
            if parts.len() > 1 {
                for part in parts {
                    if part.len() >= 2 && part != whole && !is_stop(&part) {
                        tokens.push(part);
                    }
                }
            }
            continue;
        }
        i += 1;
    }
    tokens
}

/// Parts only. A glued camelCase word is omitted so "getScreenLineCount"
/// covers prose "get screen line count" without requiring the blob itself.
pub fn tokenize_leaves(text: &str) -> Vec<String> {
    let mut leaves = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if is_cjk(c) {
            leaves.push(c.to_string());
            i += 1;
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            if (2..=80).contains(&raw.len()) {
                leaves.push(raw);
            }
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' || c == '$' {
            let start = i;
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            if raw.len() > 80 {
                continue;
            }
            let parts = split_identifier(&raw);
            if parts.len() > 1 {
                for part in parts {
                    if part.len() >= 2 && !is_stop(&part) {
                        leaves.push(part);
                    }
                }
            } else {
                let whole = raw.to_ascii_lowercase();
                if whole.len() >= 2 && !is_stop(&whole) {
                    leaves.push(whole);
                }
            }
            continue;
        }
        i += 1;
    }
    leaves
}

/// Every leaf of `query` occurs in the identifier parts of `name` or `path`.
pub fn covers_identifiers(name: &str, path: &str, query: &str) -> bool {
    let leaves = tokenize_leaves(query);
    if leaves.is_empty() {
        return false;
    }
    let mut doc = tokenize(name);
    doc.extend(tokenize(path));
    leaves.iter().all(|leaf| doc.iter().any(|t| t == leaf))
}

struct Doc {
    length: u32,
}

/// Incremental Okapi index. Document ids are dense indexes into the caller's list.
pub struct Bm25Index {
    docs: Vec<Doc>,
    postings: std::collections::HashMap<String, std::collections::HashMap<usize, u32>>,
    total_length: u32,
}

impl Bm25Index {
    pub fn new() -> Self {
        Self {
            docs: Vec::new(),
            postings: std::collections::HashMap::new(),
            total_length: 0,
        }
    }

    pub fn add(&mut self, id: usize, tokens: &[String]) {
        if id != self.docs.len() {
            // Callers add in order. A gap would desync coverage.
            while self.docs.len() < id {
                self.docs.push(Doc { length: 0 });
            }
        }
        if id < self.docs.len() {
            return;
        }
        let mut tf: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
        for token in tokens {
            *tf.entry(token.as_str()).or_insert(0) += 1;
        }
        let mut length = 0u32;
        for (term, count) in &tf {
            length += count;
            self.postings
                .entry((*term).to_string())
                .or_default()
                .insert(id, *count);
        }
        self.total_length += length;
        self.docs.push(Doc { length });
    }

    fn idf(&self, term: &str) -> f64 {
        let df = self.postings.get(term).map(|p| p.len()).unwrap_or(0) as f64;
        let n = self.docs.len() as f64;
        (1.0 + (n - df + 0.5) / (df + 0.5)).ln()
    }

    pub fn coverage(&self, id: usize, terms: &[String]) -> f64 {
        let mut unique = std::collections::HashSet::new();
        for term in terms {
            unique.insert(term.as_str());
        }
        if unique.is_empty() {
            return 0.0;
        }
        let unique_len = unique.len() as f64;
        let mut hits = 0usize;
        for term in unique {
            if self.postings.get(term).is_some_and(|p| p.contains_key(&id)) {
                hits += 1;
            }
        }
        hits as f64 / unique_len
    }

    /// True when `term` occurs in document `id`.
    pub fn contains(&self, id: usize, term: &str) -> bool {
        self.postings.get(term).is_some_and(|p| p.contains_key(&id))
    }

    /// Raw BM25 per document id. Missing ids scored 0 by the caller.
    pub fn search(&self, terms: &[String]) -> Vec<(usize, f64)> {
        let avgdl = if self.docs.is_empty() {
            1.0
        } else {
            f64::from(self.total_length) / self.docs.len() as f64
        };
        let avgdl = if avgdl == 0.0 { 1.0 } else { avgdl };
        let mut counted: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
        for term in terms {
            *counted.entry(term.as_str()).or_insert(0) += 1;
        }
        let mut scores: std::collections::HashMap<usize, f64> = std::collections::HashMap::new();
        for (term, query_count) in counted {
            let Some(posting) = self.postings.get(term) else {
                continue;
            };
            let idf = self.idf(term);
            if idf <= 0.0 {
                continue;
            }
            let qf = f64::from(query_count.min(3));
            for (id, tf) in posting {
                let Some(doc) = self.docs.get(*id) else {
                    continue;
                };
                let tf = f64::from(*tf);
                let norm =
                    tf * (K1 + 1.0) / (tf + K1 * (1.0 - B + B * f64::from(doc.length) / avgdl));
                *scores.entry(*id).or_insert(0.0) += idf * norm * qf;
            }
        }
        let mut out: Vec<(usize, f64)> = scores.into_iter().collect();
        out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        out
    }
}

impl Default for Bm25Index {
    fn default() -> Self {
        Self::new()
    }
}

/// One already-retrieved row. Ranking never reads the filesystem.
pub struct HybridDoc<'a> {
    pub name: &'a str,
    pub path: &'a str,
    pub body: &'a str,
}

fn name_parts(name: &str) -> std::collections::HashSet<String> {
    split_identifier(name)
        .into_iter()
        .filter(|p| p.len() >= 2 && !is_stop(p))
        .collect()
}

/// Fused score per doc, same order as `docs`.
pub fn hybrid_scores(query: &str, docs: &[HybridDoc<'_>]) -> Vec<f64> {
    let terms = tokenize(query);
    if terms.is_empty() || docs.is_empty() {
        return vec![0.0; docs.len()];
    }
    let mut index = Bm25Index::new();
    let mut parts = Vec::with_capacity(docs.len());
    for (i, doc) in docs.iter().enumerate() {
        let mut tokens = tokenize(doc.name);
        tokens.extend(tokenize(doc.path));
        tokens.extend(tokenize(doc.body));
        index.add(i, &tokens);
        parts.push(name_parts(doc.name));
    }
    let raw = index.search(&terms);
    let mut bm25 = vec![0.0; docs.len()];
    for (id, score) in raw {
        if let Some(slot) = bm25.get_mut(id) {
            *slot = score;
        }
    }
    let unique: Vec<&str> = {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for term in &terms {
            if seen.insert(term.as_str()) {
                out.push(term.as_str());
            }
        }
        out
    };
    docs.iter()
        .enumerate()
        .map(|(i, doc)| {
            let coverage = index.coverage(i, &terms);
            let symbol = unique
                .iter()
                .filter(|term| parts[i].contains(**term))
                .count() as f64;
            let path_l = doc.path.to_ascii_lowercase();
            let path_hits = unique.iter().filter(|term| path_l.contains(**term)).count() as f64;
            bm25[i] * (1.0 + 0.6 * coverage) + symbol * 2.5 + path_hits * 0.4
        })
        .collect()
}

/// Content matches first, then fused score, then path. Stable when scores tie.
pub fn hybrid_order(query: &str, docs: &[HybridDoc<'_>], content_match: &[bool]) -> Vec<usize> {
    let scores = hybrid_scores(query, docs);
    let mut order: Vec<usize> = (0..docs.len()).collect();
    order.sort_by(|&i, &j| {
        let ci = content_match.get(i).copied().unwrap_or(false);
        let cj = content_match.get(j).copied().unwrap_or(false);
        cj.cmp(&ci)
            .then_with(|| scores[j].total_cmp(&scores[i]))
            .then_with(|| {
                docs[i]
                    .path
                    .to_ascii_lowercase()
                    .cmp(&docs[j].path.to_ascii_lowercase())
            })
            .then(i.cmp(&j))
    });
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_camel_and_acronym() {
        assert_eq!(
            split_identifier("getScreenLineCount"),
            vec!["get", "screen", "line", "count"]
        );
        assert_eq!(split_identifier("HTTPServer"), vec!["http", "server"]);
        assert_eq!(split_identifier("TextEditor"), vec!["text", "editor"]);
    }

    #[test]
    fn leaves_cover_prose_and_snake() {
        assert!(covers_identifiers(
            "get_screen_line_count.rs",
            "src/get_screen_line_count.rs",
            "getScreenLineCount"
        ));
        assert!(covers_identifiers(
            "TextEditor.tsx",
            "src/TextEditor.tsx",
            "text editor"
        ));
        assert!(!covers_identifiers(
            "Button.tsx",
            "src/Button.tsx",
            "text editor"
        ));
    }

    #[test]
    fn rare_term_outranks_a_long_common_doc() {
        let docs = [
            HybridDoc {
                name: "zzz.rs",
                path: "a/zzz.rs",
                body: "alpha alpha alpha alpha alpha",
            },
            HybridDoc {
                name: "aaa.rs",
                path: "b/aaa.rs",
                body: "alpha rareterm rareterm",
            },
        ];
        let scores = hybrid_scores("rareterm", &docs);
        assert!(scores[1] > scores[0], "{scores:?}");
        let order = hybrid_order("rareterm", &docs, &[true, true]);
        assert_eq!(order[0], 1);
    }

    #[test]
    fn content_match_still_beats_a_stronger_name() {
        let docs = [
            HybridDoc {
                name: "rareterm.rs",
                path: "rareterm.rs",
                body: "",
            },
            HybridDoc {
                name: "other.rs",
                path: "z/other.rs",
                body: "mentions rareterm once",
            },
        ];
        let order = hybrid_order("rareterm", &docs, &[false, true]);
        assert_eq!(order[0], 1);
    }
}
