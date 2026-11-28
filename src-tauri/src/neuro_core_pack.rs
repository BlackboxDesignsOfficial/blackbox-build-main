//! Built-in knowledge pack: lessons every session starts with.
//!
//! Recalled alongside project memory (ranked slightly below it, labelled
//! "core"), never stored, never evicted. Project memory teaches what *this*
//! codebase learned; the pack teaches what agents keep relearning everywhere.

use crate::neuro_memory::MemoryEntry;

/// (kind, content, tags)
pub const PACK: &[(&str, &str, &[&str])] = &[
    // ── Agent discipline ───────────────────────────────────────────────
    ("rule", "Read only the line ranges you need: use neuro_locate or the CONTEXT PACK skeleton to find them instead of opening whole files.", &["read", "context", "tokens", "file"]),
    ("rule", "After editing any file, run neuro_verify on it before ending the turn; a break found now costs one edit, found later it costs a turn.", &["verify", "edit", "check"]),
    ("rule", "Change existing code in place before adding a parallel version: locate the symbol first so you do not write a duplicate of something that exists.", &["duplicate", "add", "new", "locate"]),
    ("rule", "Keep a function's signature stable when it has callers; if it must change, update every call site in the same turn.", &["signature", "refactor", "callers", "rename"]),
    ("rule", "Before deleting or renaming a symbol, find every reference to it and update them in the same change.", &["delete", "rename", "references"]),
    ("lesson", "Replace edits usually fail on whitespace: copy the exact text from the file, indentation included, when you match old text.", &["edit", "replace", "whitespace", "indent"]),
    ("pattern", "Bug fixes: locate the failing path first, change the smallest unit that explains the symptom, then verify and run the relevant test.", &["bug", "fix", "debug"]),
    ("rule", "When a test fails after your change, read the assertion first: fix the code if the test describes intended behaviour, update the test only when the change is intended.", &["test", "fail", "assert"]),
    ("lesson", "Generated or minified files (lockfiles, dist, *.min.js, target) are not worth reading; skip them when exploring.", &["explore", "lockfile", "dist", "generated"]),
    ("lesson", "Line numbers from editors and tools are 1-based; array and string indices are 0-based. Off-by-one bugs live at that border.", &["line", "index", "offset"]),
    ("rule", "Do not swallow errors silently: return them to the caller or log them with enough context to act on.", &["error", "catch", "log"]),
    ("rule", "Every promise is awaited or explicitly voided with a catch; an unhandled rejection hides the failure.", &["async", "promise", "await"]),
    ("rule", "Never log, print or commit secrets, tokens or API keys; read them from the environment or the OS keychain.", &["secret", "token", "key", "security"]),
    ("pattern", "Escape user text before putting it in a regular expression; an unescaped ( [ . + or * changes what it matches.", &["regex", "escape"]),
    ("rule", "Avoid O(n^2) loops over large lists in hot or render paths; build a Map or Set index first.", &["performance", "loop", "map"]),
    ("lesson", "With no git history, back up files before a risky multi-file rewrite so the change can be undone.", &["backup", "git", "rewrite"]),
    // ── Rust / Tauri ───────────────────────────────────────────────────
    ("rule", "Tauri commands that touch the filesystem, processes or network should be async and run blocking work in spawn_blocking so the UI never stalls.", &["tauri", "command", "async", "rust", "blocking"]),
    ("rule", "Never unwrap() on user input or IO inside a Tauri command; return Result<_, String> with a message the user can act on.", &["rust", "unwrap", "tauri", "error"]),
    ("pattern", "A new Tauri command must be registered in the generate_handler! list (command_registry.rs in this app) or invoke() fails with 'command not found'.", &["tauri", "command", "register", "invoke"]),
    ("lesson", "Tauri 2 camel-cases command arguments: Rust min_score arrives from invoke() as minScore.", &["tauri", "invoke", "argument", "camelcase"]),
    ("rule", "Join paths with Path/PathBuf, never by concatenating '/' or '\\'; quote paths with spaces in shell commands.", &["path", "windows", "shell"]),
    ("lesson", "Holding a Mutex guard across an .await or a long call blocks every other user of it; take what you need and drop the guard.", &["rust", "mutex", "lock", "await"]),
    // ── TypeScript / React / CSS ───────────────────────────────────────
    ("rule", "React hooks run unconditionally at the top level of a component, never inside a condition, loop or early return.", &["react", "hook", "component"]),
    ("rule", "Every value a useEffect or useCallback reads belongs in its dependency array, or is read through a ref.", &["react", "useeffect", "dependency", "hook"]),
    ("lesson", "React state updates are asynchronous: read the new value in the updater function or an effect, not on the line after setState.", &["react", "state", "setstate"]),
    ("rule", "Avoid any in TypeScript: narrow unknown with type guards so tsc catches the mistake.", &["typescript", "any", "type"]),
    ("pattern", "Theme colours come from CSS variables (--accent, --bg-*, --text-*): use the variable, not a hex literal, so every skin follows.", &["css", "theme", "color", "variable"]),
    ("rule", "Keep CSS specificity low (classes, not IDs or long chains) so themes and skins can override styles.", &["css", "specificity", "style"]),
    ("rule", "JSON allows no comments or trailing commas; tsconfig-style JSONC is the exception, package.json is not.", &["json", "comma", "comment"]),
    // ── Scripts and the user's conventions ─────────────────────────────
    ("pattern", "On Windows run Python with the py launcher (py script.py), and check stdlib-only scripts with py -m py_compile before running them.", &["python", "windows", "py", "compile"]),
    ("pattern", "Check JavaScript files with node --check before shipping them.", &["javascript", "node", "check", "syntax"]),
    ("rule", "Userscripts: no backtick template literals; build strings with + so every userscript engine parses them.", &["userscript", "template", "backtick", "string"]),
    ("rule", "Lua/Luau: prefer locals over globals and nil-check table fields before indexing nested values.", &["lua", "luau", "nil", "local"]),
];

/// The pack as memory entries (ids `core_<n>`, metadata.source = "core").
pub fn entries() -> Vec<MemoryEntry> {
    PACK.iter()
        .enumerate()
        .map(|(i, (kind, content, tags))| {
            let mut metadata = serde_json::Map::new();
            metadata.insert("source".into(), serde_json::Value::String("core".into()));
            MemoryEntry {
                id: format!("core_{i}"),
                kind: (*kind).to_string(),
                content: (*content).to_string(),
                tags: tags.iter().map(|t| (*t).to_string()).collect(),
                metadata,
                created_at: 0,
                last_used_at: None,
                project: None,
                confirmations: 1,
                uses: 0,
            }
        })
        .collect()
}
