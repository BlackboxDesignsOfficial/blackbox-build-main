//! Light semantic layer for the symbolic search: stemming plus a thesaurus of
//! code vocabulary, so "deleting the cfg button" reaches "remove config btn".
//!
//! Queries are expanded into *concepts*: each original term keeps its own
//! identity, with its stem and synonyms as variants. Coverage and the
//! "matched" gate count concepts, not variants, so one idea phrased three
//! ways is still one match, and expansion cannot inflate a weak hit.

use std::collections::HashMap;
use std::sync::OnceLock;

const STEM_EXCEPTIONS: &[&str] = &[
    "string",
    "thing",
    "during",
    "nothing",
    "something",
    "anything",
    "everything",
    "spring",
    "bring",
    "ping",
    "ring",
    "swing",
    "sing",
    "king",
    "morning",
    "evening",
    "ceiling",
    "wing",
    "status",
    "class",
    "process",
    "analysis",
    "axis",
    "alias",
    "canvas",
    "focus",
    "radius",
    "bus",
    "plus",
    "minus",
    "bonus",
    "series",
    "species",
    "address",
    "access",
    "success",
    "embed",
    "speed",
    "need",
    "feed",
    "seed",
];

/// Conservative English/identifier stemmer: plurals, -ing, -ed. Leaves short,
/// non-alphabetic and known-irregular words alone.
pub fn stem(term: &str) -> String {
    let w = term;
    if w.len() <= 3 || !w.bytes().all(|b| b.is_ascii_lowercase()) || STEM_EXCEPTIONS.contains(&w) {
        return w.to_string();
    }
    let cut = |suffix: usize| &w[..w.len() - suffix];
    if w.ends_with("ies") && w.len() > 4 {
        return format!("{}y", cut(3));
    }
    if w.ends_with("sses") {
        return cut(2).to_string();
    }
    if w.ends_with("ing") && w.len() > 5 {
        return undouble(cut(3));
    }
    if w.ends_with("ed") && w.len() > 4 && !w.ends_with("eed") {
        return undouble(cut(2));
    }
    if w.ends_with('s') && !w.ends_with("ss") && !w.ends_with("us") && !w.ends_with("is") {
        return cut(1).to_string();
    }
    w.to_string()
}

fn undouble(s: &str) -> String {
    let b = s.as_bytes();
    if b.len() >= 4
        && b[b.len() - 1] == b[b.len() - 2]
        && !matches!(b[b.len() - 1], b'l' | b's' | b'z')
    {
        s[..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

/// Words that mean the same thing in code and in requests about code.
const GROUPS: &[&[&str]] = &[
    &[
        "remove", "delete", "drop", "erase", "clear", "destroy", "unlink",
    ],
    &["add", "insert", "append", "create", "push", "new"],
    &["fix", "repair", "bug", "broken", "fault", "defect"],
    &["error", "err", "exception", "panic", "failure", "fail"],
    &[
        "config",
        "configuration",
        "setting",
        "option",
        "preference",
        "pref",
        "cfg",
        "conf",
    ],
    &["button", "btn"],
    &["message", "msg"],
    &["function", "fn", "func", "method", "handler", "callback"],
    &["string", "str", "text"],
    &["number", "num", "int", "integer", "count"],
    &["image", "img", "picture", "icon", "logo", "png"],
    &["directory", "dir", "folder"],
    &["file", "doc", "document"],
    &["window", "win", "pane", "panel"],
    &["sidebar", "nav", "navigation", "rail", "aside"],
    &["color", "colour", "theme", "skin", "palette", "accent"],
    &["sound", "audio", "sfx", "chime", "wav"],
    &["start", "boot", "launch", "startup", "bootstrap"],
    &["init", "initialize", "initialise", "setup"],
    &["close", "exit", "quit", "shutdown"],
    &["load", "read", "fetch", "get", "open"],
    &["save", "write", "store", "persist"],
    &["user", "account", "profile"],
    &["request", "req"],
    &["response", "res", "reply"],
    &["auth", "authentication", "login", "signin", "credential"],
    &["database", "db", "sql"],
    &["parameter", "param", "arg", "argument"],
    &["test", "spec", "assert"],
    &["check", "verify", "validate", "validation"],
    &["render", "draw", "paint", "display", "show"],
    &["hide", "collapse", "conceal"],
    &["toggle", "switch", "flip"],
    &["select", "choose", "pick", "selection"],
    &["search", "find", "lookup", "query", "locate"],
    &["memory", "mem", "cache"],
    &["timeout", "delay", "wait", "sleep"],
    &["async", "await", "promise", "future"],
    &["send", "submit", "post", "dispatch"],
    &["prompt", "composer", "input"],
    &["background", "wallpaper", "backdrop"],
    &["blur", "frost", "filter"],
    &["glow", "shadow", "neon", "light"],
    &["model", "llm"],
    &["session", "chat", "conversation", "thread"],
    &["command", "cmd", "invoke"],
    &["event", "listener", "emit"],
    &["style", "css", "stylesheet"],
    &["component", "widget", "view"],
    &["rename", "move"],
    &["size", "width", "height", "dimension"],
    &["log", "trace", "debug"],
];

fn thesaurus() -> &'static HashMap<String, usize> {
    static MAP: OnceLock<HashMap<String, usize>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut map = HashMap::new();
        for (i, group) in GROUPS.iter().enumerate() {
            for word in group.iter() {
                map.entry(word.to_string()).or_insert(i);
                map.entry(stem(word)).or_insert(i);
            }
        }
        map
    })
}

/// One idea from the query, with every way the code might spell it.
#[derive(Clone, Debug)]
pub struct Concept {
    pub term: String,
    pub variants: Vec<String>,
}

pub fn concepts(terms: &[String]) -> Vec<Concept> {
    let mut out: Vec<Concept> = Vec::new();
    for term in terms {
        if out.iter().any(|c| &c.term == term) {
            continue;
        }
        let mut variants = vec![term.clone()];
        let s = stem(term);
        if s != *term {
            variants.push(s.clone());
        }
        let group = thesaurus()
            .get(term)
            .or_else(|| thesaurus().get(&s))
            .copied();
        if let Some(g) = group {
            for word in GROUPS[g] {
                for v in [word.to_string(), stem(word)] {
                    if !variants.contains(&v) {
                        variants.push(v);
                    }
                }
            }
        }
        out.push(Concept {
            term: term.clone(),
            variants,
        });
    }
    out
}

/// Every variant of every concept, deduplicated: the terms to search with.
pub fn flat_terms(concepts: &[Concept]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in concepts {
        for v in &c.variants {
            if !out.contains(v) {
                out.push(v.clone());
            }
        }
    }
    out
}

/// Document side: each token plus its stem, so stems on both sides meet.
pub fn with_stems(tokens: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(tokens.len() + tokens.len() / 3);
    for t in tokens {
        let s = stem(&t);
        let differs = s != t;
        out.push(t);
        if differs {
            out.push(s);
        }
    }
    out
}
