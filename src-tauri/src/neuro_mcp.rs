//! The neurosymbolic layer as MCP tools the Grok CLI agent can call itself.
//!
//! `blackbox-build --neuro-mcp` serves newline-delimited JSON-RPC (MCP stdio) instead
//! of opening the window. The app adds this server to every ACP `session/new`,
//! `session/load` and fork alongside the user's extension servers, so the
//! model gets the symbolic half as real tools mid-turn, not just as text:
//!
//!   neuro_recall   BM25 recall over the project's memory (rules, failures, …)
//!   neuro_record   write a rule / failure / pattern back (the loop closes)
//!   neuro_verify   deterministic checks on files it just edited
//!   neuro_forget   drop a wrong or obsolete memory
//!
//! It shares `neurosymbolic-memory.json` with the app (the app passes its data
//! root as BLACKBOX_HOME); the store re-reads the file when the other process
//! has written it.
//!
//! Coding Agent sessions (`BLACKBOX_NEURO_PROFILE=coding`) also get the
//! VS Code-style tools: `neuro_job` (shell jobs), `neuro_task` (build / test /
//! lint tasks with problem matchers), `neuro_usages`, `neuro_rename`,
//! `neuro_search` (code intelligence, with the Coding Embed model when set up)
//! and `neuro_package` (Tauri installers). Tool calls run on their own
//! threads so a long build never blocks a quick lookup; tools that write
//! files run one at a time; `notifications/cancelled` stops waiting (the job
//! itself keeps running until the session ends).

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::neuro_memory::{project_key, with_memory, MemoryHit, SearchOptions, TYPES};
use crate::neuro_verify::{base_name, check_syntax, rule_applies_to, rule_from_entry, rule_violation};

pub const FLAG: &str = "--neuro-mcp";
pub const SERVER_NAME: &str = "blackbox-neuro";
const DEFAULT_PROTOCOL: &str = "2025-06-18";
const MAX_VERIFY_BYTES: u64 = 1_500_000;
const MAX_VERIFY_FILES: usize = 24;

const INSTRUCTIONS: &str = "Blackbox Build neurosymbolic layer for this workspace: optional helper tools (server blackbox-neuro; your client may show them with a prefix such as blackbox-neuro__). Call them directly; never search the web for them, they are not online services. \
The Blackbox Build app already runs recall and planning before every message it sends (ACTIVE RULES and PLAN blocks when relevant) and verifies every file you edit after your turn (a VERIFY block reports breaks next turn). \
So for messages from the app: do not call neuro_plan or neuro_recall, do not call tools just to confirm what a prompt block already says, and never let these tools delay real work. For a new or empty project, just create the files with your own file tools. \
Use neuro_check before a risky edit to existing code (duplicate definitions, parse, rules, types). For a multi-file change that must land together, neuro_apply writes every edit or none, refusing duplicate definitions, repeated edits and breaks; your own edit tools are fine for everything else. Use neuro_locate to find where something lives and neuro_graph for a symbol's callers in a large codebase. neuro_verify parses JSON, checks bracket and string balance with a language-aware lexer and enforces machine-checkable rules; use it mid-turn only if you need to. \
When you learn something a future session would otherwise get wrong, call neuro_record (type rule with forbid/require + files makes it machine-checked; type failure for an approach that broke). neuro_status shows what is connected. \
Without the app's prompt blocks (the CLI used on its own), neuro_plan and neuro_recall are useful at the start of non-trivial work on existing code.";

const CODING_INSTRUCTIONS: &str = " Coding Agent tools: neuro_task runs the project's own build / test / lint tasks and returns file:line problems (run the build or type check before you say a change is done; problems also reach the next VERIFY block). \
neuro_job runs any shell command; use mode=background for dev servers, watchers and long builds, then read output with action=output; it can answer prompts but never send secrets. \
neuro_usages lists every usage of a symbol; neuro_rename renames across the workspace atomically (TypeScript through its language service); neuro_search finds code by meaning. \
neuro_package wraps a web app in Tauri and builds installers (NSIS + MSI on Windows): check, plan, scaffold, build, status. Jobs end with the session.";

const PROFILE_ENV: &str = "BLACKBOX_NEURO_PROFILE";

/// A Coding Agent session's server (the app sets the profile on its entry).
fn coding_profile() -> bool {
    std::env::var(PROFILE_ENV).map(|v| v.trim().eq_ignore_ascii_case("coding")).unwrap_or(false)
}

pub fn instructions() -> String {
    if coding_profile() {
        format!("{INSTRUCTIONS}{CODING_INSTRUCTIONS}")
    } else {
        INSTRUCTIONS.to_string()
    }
}

thread_local! {
    static CANCEL: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

/// True when the client cancelled the tool call this thread is serving.
pub fn cancelled() -> bool {
    CANCEL.with(|c| c.borrow().as_ref().is_some_and(|f| f.load(Ordering::Relaxed)))
}

/// Tools that write files (or memory) run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn is_serial(name: &str, args: &Value) -> bool {
    matches!(name, "neuro_apply" | "neuro_rename" | "neuro_record" | "neuro_forget")
        || (name == "neuro_package" && matches!(args.get("action").and_then(Value::as_str), Some("scaffold" | "init" | "icons" | "icon")))
}

fn write_reply(out: &Mutex<std::io::Stdout>, reply: &Value) -> bool {
    let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
    writeln!(o, "{reply}").is_ok() && o.flush().is_ok()
}

pub fn requested() -> bool {
    std::env::args().skip(1).any(|a| a == FLAG)
}

/// The ACP `mcpServers` entry for a session rooted at `cwd`. None when disabled
/// (`BLACKBOX_NEURO_MCP=0`) or the executable path is unknown. A Coding Agent
/// session (`coding`) also gets the job, task, code-intelligence and
/// packaging tools.
pub fn session_entry(cwd: &str, coding: bool) -> Option<Value> {
    if std::env::var("BLACKBOX_NEURO_MCP").map(|v| v.trim() == "0").unwrap_or(false) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let mut env = vec![
        json!({ "name": "BLACKBOX_NEURO_CWD", "value": cwd }),
        json!({ "name": "BLACKBOX_HOME", "value": crate::paths::app_data_root().to_string_lossy() }),
    ];
    if coding {
        env.push(json!({ "name": PROFILE_ENV, "value": "coding" }));
    }
    Some(json!({
        "name": SERVER_NAME,
        "command": exe.to_string_lossy(),
        "args": [FLAG],
        "env": env,
    }))
}

/// Append the neuro server to an ACP `mcpServers` array unless it is already there.
pub fn inject(servers: &mut Value, cwd: &str, coding: bool) {
    let Some(list) = servers.as_array_mut() else { return };
    if list.iter().any(|s| s.get("name").and_then(Value::as_str) == Some(SERVER_NAME)) {
        return;
    }
    if let Some(entry) = session_entry(cwd, coding) {
        list.push(entry);
    }
}

pub fn run() {
    let cwd = std::env::var("BLACKBOX_NEURO_CWD")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok());
    if coding_profile() {
        // Jobs and type checkers must not outlive the session.
        crate::neuro_jobs::contain_children();
    }
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let inflight: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>> = Arc::new(Mutex::new(HashMap::new()));
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let message = match serde_json::from_str::<Value>(line) {
            Ok(Value::Array(batch)) => {
                let replies: Vec<Value> = batch.iter().filter_map(|m| handle(m, cwd.as_deref())).collect();
                if !replies.is_empty() && !write_reply(&out, &Value::Array(replies)) {
                    break;
                }
                continue;
            }
            Ok(message) => message,
            Err(e) => {
                let reply = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("parse error: {e}") },
                });
                if !write_reply(&out, &reply) {
                    break;
                }
                continue;
            }
        };
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        if method == "notifications/cancelled" {
            if let Some(id) = message.pointer("/params/requestId") {
                if let Some(flag) = inflight.lock().unwrap_or_else(|e| e.into_inner()).get(&id.to_string()) {
                    flag.store(true, Ordering::Relaxed);
                }
            }
            continue;
        }
        if method == "tools/call" && message.get("id").is_some() {
            // Each call on its own thread: a build or a wait never blocks a lookup.
            let key = message.get("id").map(Value::to_string).unwrap_or_default();
            let flag = Arc::new(AtomicBool::new(false));
            inflight.lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone(), flag.clone());
            let (out, inflight, cwd) = (out.clone(), inflight.clone(), cwd.clone());
            std::thread::spawn(move || {
                CANCEL.with(|c| *c.borrow_mut() = Some(flag.clone()));
                // A panicking tool still answers, so the client never waits on it.
                let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(&message, cwd.as_deref()))).unwrap_or_else(|_| {
                    Some(json!({
                        "jsonrpc": "2.0",
                        "id": message.get("id").cloned().unwrap_or(Value::Null),
                        "result": { "content": [{ "type": "text", "text": "The tool failed unexpectedly (internal error). Try again, or use another tool." }], "isError": true },
                    }))
                });
                inflight.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
                // A cancelled request gets no response (MCP cancellation).
                if !flag.load(Ordering::Relaxed) {
                    if let Some(reply) = reply {
                        write_reply(&out, &reply);
                    }
                }
            });
            continue;
        }
        if let Some(reply) = handle(&message, cwd.as_deref()) {
            if !write_reply(&out, &reply) {
                break;
            }
        }
    }
    crate::neuro_jobs::stop_all();
}

/// One JSON-RPC message. Notifications (no id) get no reply.
pub fn handle(message: &Value, cwd: Option<&Path>) -> Option<Value> {
    let id = message.get("id")?.clone();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or(DEFAULT_PROTOCOL),
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": SERVER_NAME, "title": "Blackbox Build neurosymbolic layer", "version": env!("CARGO_PKG_VERSION") },
            "instructions": instructions(),
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "resources/list" => Ok(json!({ "resources": [] })),
        "prompts/list" => Ok(json!({ "prompts": [] })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let _serial = is_serial(name, &args).then(|| SERIAL.lock().unwrap_or_else(|e| e.into_inner()));
            if name == "neuro_snapshot" {
                return Some(json!({ "jsonrpc": "2.0", "id": id, "result": crate::neuro_snapshot::call(&args, cwd) }));
            }
            let (text, is_error) = match call_tool(name, &args, cwd) {
                Ok(text) => (text, false),
                Err(text) => (text, true),
            };
            Ok(json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }))
        }
        _ => Err(json!({ "code": -32601, "message": format!("method not found: {method}") })),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
    })
}

fn tools() -> Value {
    let mut list = base_tools();
    if coding_profile() {
        if let Some(a) = list.as_array_mut() {
            a.extend([
                crate::neuro_tasks::tool_schema(),
                crate::neuro_jobs::tool_schema(),
                crate::neuro_intel::usages_schema(),
                crate::neuro_intel::rename_schema(),
                crate::neuro_intel::search_schema(),
                crate::neuro_package::tool_schema(),
            ]);
        }
    }
    list
}

fn base_tools() -> Value {
    json!([
        {
            "name": "neuro_recall",
            "title": "Recall project memory",
            "description": "Recall what this project has taught earlier sessions: rules (must / must not), failures (approaches that broke), lessons, solutions, patterns, insights. Ranked by Okapi BM25 over identifier-split terms, weighted rule > failure > lesson > solution > pattern > insight, boosted by tags, this project, and how often an entry was confirmed. Call before changing unfamiliar code or when the task resembles earlier work; pass the task plus the file and symbol names involved.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "The task, plus file paths and symbol names involved." },
                    "types": { "type": "array", "items": { "type": "string", "enum": TYPES }, "description": "Restrict to these kinds. Default: all." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 20, "description": "Max entries (default 8)." }
                },
                "required": ["query"]
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "neuro_record",
            "title": "Record a lesson",
            "description": "Save one sentence future sessions should know. type=rule for something that must or must not hold; add forbid (regex that must not appear) or require (regex that must appear) plus files (glob) to make neuro_verify enforce it. type=failure for an approach that was tried and broke. Recording the same sentence again confirms it instead of duplicating it. Only record what a future session would otherwise get wrong.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "type": { "type": "string", "enum": TYPES },
                    "content": { "type": "string", "description": "One plain sentence." },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "forbid": { "type": "string", "description": "Rules only: regex (or /regex/flags) that must NOT appear in matching files." },
                    "require": { "type": "string", "description": "Rules only: regex that MUST appear in matching files." },
                    "files": { "type": "string", "description": "Rules only: glob the rule applies to, e.g. *.rs or src/**/*.{ts,tsx}." }
                },
                "required": ["type", "content"]
            }
        },
        {
            "name": "neuro_verify",
            "title": "Verify edited files",
            "description": "Deterministic checks on files after you edit them, without re-reading them: JSON is parsed; JS/TS/TSX, Rust, Python, C-family, CSS/SCSS, Lua and HTML <script> blocks get a language-aware bracket/string/comment balance check; every machine-checkable project rule that applies is enforced. Returns pass/fail per file with the line to look at. Call it on the files you changed before ending your turn and fix what it reports. Omit paths to check every source file changed in this workspace in the last 30 minutes (since_minutes widens that).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "paths": { "type": "array", "items": { "type": "string" }, "description": "Files to check, absolute or relative to the workspace. Omit to check recently changed files." },
                    "since_minutes": { "type": "integer", "minimum": 1, "maximum": 1440, "description": "With no paths: how far back to look for changed files (default 30)." }
                }
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "neuro_forget",
            "title": "Forget a memory",
            "description": "Delete one memory entry by id (ids are shown by neuro_recall) when it is wrong or obsolete.",
            "inputSchema": {
                "type": "object",
                "properties": { "id": { "type": "string" } },
                "required": ["id"]
            },
            "annotations": { "destructiveHint": true }
        },
        {
            "name": "neuro_status",
            "title": "Neurosymbolic status",
            "description": "Show that the Blackbox Build neurosymbolic layer is connected: the workspace it checks, how much memory this project has (by kind), how many rules are machine-checked, and what each neuro_* tool does. Cheap; call it when unsure what is available.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "neuro_plan",
            "title": "Plan a change (propose → critique)",
            "description": "Symbolic micro agents over the whole workspace index: finds where the task lands (ranked symbols with line ranges), proposes 2-3 approaches (fix in place, extend, add new, refactor, reuse a recorded solution, repair a broken file) and critiques each against call sites, duplicate definitions anywhere in the project, symbol size, parse health of the candidate files and failures on record. Returns the recommended approach with exact file:line targets. Call it at the start of any non-trivial coding task.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "task": { "type": "string", "description": "What you are about to do, in plain words plus any names you know." },
                    "paths": { "type": "array", "items": { "type": "string" }, "description": "Files you already know are involved (always considered)." }
                },
                "required": ["task"]
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "neuro_locate",
            "title": "Locate code",
            "description": "Find where something lives in this workspace without grepping or opening files: ranked symbols (functions, types, components, CSS rules) with exact line ranges. Matches identifier parts, stems and code synonyms (delete~remove, cfg~config, btn~button).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Names or a description of what you are looking for." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 30, "description": "Max results (default 10)." }
                },
                "required": ["query"]
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "neuro_check",
            "title": "Check a change before writing it",
            "description": "The five checks on a file, or on code you are about to put in it: parse (as the change would leave the file), types (the project's own TypeScript, with types:true), duplication (definitions the change would add a second copy of, and blocks already in the file), constraints (one per line: a bare identifier must appear; 'must not: x'; 'must match: /re/'; 'max lines: 80') and memory rules. Use it before a risky edit; refused checks name the line.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file, relative to the workspace." },
                    "code": { "type": "string", "description": "Proposed code. Omit to check the file as it is." },
                    "start_line": { "type": "integer", "minimum": 1, "description": "With end_line: the 1-based lines the code replaces. Omit to append." },
                    "end_line": { "type": "integer", "minimum": 1 },
                    "constraints": { "type": "string", "description": "Optional conditions, one per line." },
                    "types": { "type": "boolean", "description": "Also run the TypeScript checker (slower the first time)." }
                },
                "required": ["path"]
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "neuro_graph",
            "title": "Call graph",
            "description": "Who calls a function across the workspace (file:line with the enclosing symbol) and, given its file, what it calls that is defined in the project. Use it before changing a signature or deleting a symbol.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "The function / method name." },
                    "path": { "type": "string", "description": "Its file, to also list what it calls." }
                },
                "required": ["name"]
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "neuro_snapshot",
            "title": "Snapshot an HTML page",
            "description": "Render a page from the workspace exactly as the app's HTML5 live preview does (Chromium) and return it as an image. Use this to look at a page you built or changed instead of any other preview or screenshot tool. The workspace folder is served over local HTTP, so relative CSS, JS, ES modules, fetch and images all load.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The page, relative to the workspace (default index.html)." },
                    "width": { "type": "integer", "description": "Viewport width in px (default 1280)." },
                    "height": { "type": "integer", "description": "Viewport height in px (default 800)." }
                }
            }
        },
        {
            "name": "neuro_apply",
            "title": "Apply edits atomically, with guards",
            "description": "Apply one or many edits across files as ONE atomic change: every edit lands or none does, of any size. Each edit is one of {path, find, text} (replace the one exact occurrence of find), {path, start_line, end_line, text} (replace those 1-based lines of the file as it is now), {path, text, create:true} (new file, folders included) or {path, text, append:true}. Before writing, it refuses, naming the lines, an edit that would define a function/class twice, write a block already in the file, repeat an edit that already landed, or leave a file that no longer parses. force:true overrides the guards. Paths are relative to the workspace.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "edits": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string" },
                                "find": { "type": "string", "description": "Exact text to replace (must occur once)." },
                                "start_line": { "type": "integer", "minimum": 1 },
                                "end_line": { "type": "integer", "minimum": 1 },
                                "text": { "type": "string", "description": "The new text (any length)." },
                                "create": { "type": "boolean" },
                                "append": { "type": "boolean" }
                            },
                            "required": ["path", "text"]
                        }
                    },
                    "force": { "type": "boolean", "description": "Override the guards." }
                },
                "required": ["edits"]
            }
        }
    ])
}

fn project_of(cwd: Option<&Path>) -> Option<String> {
    cwd.and_then(|p| project_key(&p.to_string_lossy()))
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn str_list(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

pub fn call_tool(name: &str, args: &Value, cwd: Option<&Path>) -> Result<String, String> {
    let coding = coding_profile();
    match name {
        "neuro_job" if coding => crate::neuro_jobs::call(args, cwd),
        "neuro_task" if coding => crate::neuro_tasks::call(args, cwd),
        "neuro_usages" if coding => crate::neuro_intel::usages(args, cwd),
        "neuro_rename" if coding => crate::neuro_intel::rename(args, cwd),
        "neuro_search" if coding => crate::neuro_intel::search(args, cwd),
        "neuro_package" if coding => crate::neuro_package::call(args, cwd),
        "neuro_recall" => recall(args, cwd),
        "neuro_record" => record(args, cwd),
        "neuro_verify" => verify(args, cwd),
        "neuro_status" => Ok(status(cwd)),
        "neuro_plan" => {
            let task = str_arg(args, "task").ok_or("task is required")?.to_string();
            let root = cwd.filter(|p| p.is_dir()).ok_or("No workspace folder is known for this session.")?;
            let prefer = str_list(args, "paths");
            Ok(crate::neuro_agents::plan(crate::neuro_agents::PlanInput { root, task: &task, prefer: &prefer })
                .unwrap_or_else(|| format!(
                    "No strong match for this task in {}. Nothing to plan; use neuro_locate with the names you expect, or proceed.",
                    root.display()
                )))
        }
        "neuro_locate" => {
            let query = str_arg(args, "query").ok_or("query is required")?.to_string();
            let root = cwd.filter(|p| p.is_dir()).ok_or("No workspace folder is known for this session.")?;
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(10).clamp(1, 30) as usize;
            Ok(crate::neuro_agents::locate_text(root, &query, limit))
        }
        "neuro_check" => {
            let path = str_arg(args, "path").ok_or("path is required")?.to_string();
            let root = cwd.filter(|p| p.is_dir()).ok_or("No workspace folder is known for this session.")?;
            let replace = args
                .get("start_line")
                .and_then(Value::as_u64)
                .zip(args.get("end_line").and_then(Value::as_u64))
                .map(|(a, b)| (a as usize, b as usize));
            let report = crate::neuro_workspace::check_in(
                root,
                &path,
                args.get("code").and_then(Value::as_str),
                replace,
                args.get("constraints").and_then(Value::as_str).unwrap_or(""),
                args.get("types").and_then(Value::as_bool).unwrap_or(false),
            );
            Ok(crate::neuro_checks::report_text(&path, &report))
        }
        "neuro_graph" => {
            let name = str_arg(args, "name").ok_or("name is required")?.to_string();
            let root = cwd.filter(|p| p.is_dir()).ok_or("No workspace folder is known for this session.")?;
            let path = str_arg(args, "path").map(|p| p.replace('\\', "/"));
            let (defs, callers, callees) = crate::neuro_index::with_index(root, |i| {
                (i.definitions(&name), i.callers(&name, 40), path.as_deref().map(|p| i.callees(p, &name, 30)).unwrap_or_default())
            });
            let mut out = Vec::new();
            for (p, s) in defs.iter().take(5) {
                out.push(format!("defined: {p}:{}-{} {} {}", s.start, s.end, s.kind, s.name));
            }
            out.push(format!("{} call site(s){}", callers.len(), if callers.len() >= 40 { " (first 40)" } else { "" }));
            for c in &callers {
                out.push(format!("  {}:{}{}  {}", c.path, c.line, c.within.as_deref().map(|w| format!(" in {w}")).unwrap_or_default(), c.text));
            }
            if !callees.is_empty() {
                out.push(format!("calls {} workspace function(s):", callees.len()));
                for c in &callees {
                    out.push(format!("  {} ({}:{})", c.name, c.path, c.line));
                }
            }
            Ok(out.join("\n"))
        }
        "neuro_apply" => crate::neuro_apply::apply(args, cwd),
        "neuro_forget" => {
            let id = str_arg(args, "id").ok_or("id is required")?.to_string();
            let removed = with_memory(|m| m.remove(&id))?;
            Ok(if removed { format!("Forgot {id}.") } else { format!("No memory with id {id}.") })
        }
        other => Err(format!("Unknown tool {other}.")),
    }
}

fn recall(args: &Value, cwd: Option<&Path>) -> Result<String, String> {
    let query = str_arg(args, "query").ok_or("query is required")?.to_string();
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(8).clamp(1, 20) as usize;
    let path = cwd.map(|p| p.to_string_lossy().into_owned());
    let types = str_list(args, "types");
    let opts = SearchOptions {
        types: types.clone(),
        project: project_of(cwd),
        min_score: None,
        min_matched: 2,
        mark_used: true,
        include_core: true,
        similar: path.as_deref().map(crate::neuro_profile::similarities_for_path).unwrap_or_default(),
    };
    let mut hits = with_memory(|m| m.search(&query, limit, &opts));
    // With an embedding model, what memory holds by meaning joins the word matches.
    let by_meaning: Vec<MemoryHit> = crate::neuro_meaning::search(&query, path.as_deref(), limit, crate::neuro_meaning::MIN_SIMILARITY)
        .map(|r| r.hits)
        .unwrap_or_default()
        .into_iter()
        .filter(|h| types.is_empty() || types.contains(&h.entry.kind))
        .filter(|h| !hits.iter().any(|w| w.entry.id == h.entry.id))
        .take(limit.saturating_sub(hits.len()).max(3))
        .map(|h| MemoryHit {
            why: std::iter::once(format!("by meaning ({:.0}% similar)", h.similarity * 100.0)).chain(h.why).collect(),
            entry: h.entry,
            score: f64::from(h.score),
            coverage: 0.0,
            matched: Vec::new(),
        })
        .collect();
    hits.extend(by_meaning);
    if hits.is_empty() {
        return Ok("No recorded memory matches this. Proceed, and use neuro_record if you learn something a later session should know.".into());
    }
    let mut out = vec![format!("{} memory entr{} (best first):", hits.len(), if hits.len() == 1 { "y" } else { "ies" })];
    for hit in hits {
        let core = hit.entry.metadata.get("source").and_then(Value::as_str) == Some("core");
        let mut line = format!("[{}{}] {}", hit.entry.kind, if core { " · core" } else { "" }, hit.entry.content);
        if let Some(files) = hit.entry.metadata.get("files").and_then(Value::as_str) {
            line.push_str(&format!(" (files: {files})"));
        }
        let why = hit.why.iter().filter(|w| !w.is_empty()).cloned().collect::<Vec<_>>().join(", ");
        line.push_str(&format!("  — id {}, score {}{}", hit.entry.id, hit.score, if why.is_empty() { String::new() } else { format!(", {why}") }));
        out.push(line);
    }
    Ok(out.join("\n"))
}

fn record(args: &Value, cwd: Option<&Path>) -> Result<String, String> {
    let kind = str_arg(args, "type").ok_or("type is required")?.to_lowercase();
    let content = str_arg(args, "content").ok_or("content is required")?.to_string();
    let tags = str_list(args, "tags");
    let mut meta = serde_json::Map::new();
    if kind == "rule" {
        if let Some(p) = str_arg(args, "forbid") {
            crate::neuro_verify::to_regex(p).ok_or_else(|| format!("forbid is not a usable regex: {p}"))?;
            meta.insert("pattern".into(), json!(p));
            meta.insert("polarity".into(), json!("absent"));
        } else if let Some(p) = str_arg(args, "require") {
            crate::neuro_verify::to_regex(p).ok_or_else(|| format!("require is not a usable regex: {p}"))?;
            meta.insert("pattern".into(), json!(p));
            meta.insert("polarity".into(), json!("present"));
        }
        if let Some(files) = str_arg(args, "files") {
            meta.insert("files".into(), json!(files));
        }
    }
    meta.insert("source".into(), json!("mcp"));
    let project = project_of(cwd);
    let entry = with_memory(|m| m.add(&kind, &content, &tags, Some(meta), project))?;
    Ok(if entry.confirmations > 1 {
        format!("Confirmed existing {} {} ({}×).", entry.kind, entry.id, entry.confirmations)
    } else {
        format!(
            "Recorded {} {}{}.",
            entry.kind,
            entry.id,
            if entry.metadata.contains_key("pattern") { " — neuro_verify will enforce it" } else { "" }
        )
    })
}

fn resolve(path: &str, cwd: Option<&Path>) -> PathBuf {
    let p = PathBuf::from(path);
    if p.is_absolute() {
        return p;
    }
    match cwd {
        Some(root) => root.join(path.trim_start_matches("./")),
        None => p,
    }
}

fn shown(path: &Path, cwd: Option<&Path>) -> String {
    let normal = path.to_string_lossy().replace('\\', "/");
    if let Some(root) = cwd {
        let root = root.to_string_lossy().replace('\\', "/");
        let root = root.trim_end_matches('/');
        if normal.to_lowercase().starts_with(&format!("{}/", root.to_lowercase())) {
            return normal[root.len() + 1..].to_string();
        }
    }
    normal
}

fn verify(args: &Value, cwd: Option<&Path>) -> Result<String, String> {
    let mut paths = str_list(args, "paths");
    let mut note = String::new();
    if paths.is_empty() {
        let minutes = args.get("since_minutes").and_then(Value::as_u64).unwrap_or(30).clamp(1, 1440);
        let Some(root) = cwd else {
            return Err("No paths given and no workspace is known. Pass the files you edited.".into());
        };
        paths = recent_source_files(root, minutes)
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if paths.is_empty() {
            return Ok(format!(
                "verify: no paths given, and no source files changed in the last {minutes} minute(s) under {}. Nothing to check; pass the files you edited, or a larger since_minutes.",
                root.display()
            ));
        }
        note = format!(" (no paths given: the {} source file(s) changed in the last {minutes} min)", paths.len());
    }
    let rules: Vec<_> = with_memory(|m| m.all(&["rule".to_string()], None))
        .iter()
        .filter_map(rule_from_entry)
        .collect();
    let mut lines = Vec::new();
    let mut clean = 0usize;
    let mut checked = 0usize;
    for raw in paths.iter().take(MAX_VERIFY_FILES) {
        let full = resolve(raw, cwd);
        let label = shown(&full, cwd);
        let meta = match std::fs::metadata(&full) {
            Ok(m) if m.is_file() => m,
            _ => {
                lines.push(format!("? {label} — not found"));
                continue;
            }
        };
        if meta.len() > MAX_VERIFY_BYTES {
            lines.push(format!("? {label} — larger than 1.5 MB, not checked"));
            continue;
        }
        let text = match std::fs::read_to_string(&full) {
            Ok(t) => t,
            Err(_) => {
                lines.push(format!("? {label} — not UTF-8 text, not checked"));
                continue;
            }
        };
        checked += 1;
        let mut problems = Vec::new();
        let verdict = check_syntax(&label, &text);
        if let (false, Some(issue)) = (verdict.ok, &verdict.issue) {
            let at = issue.line.map(|l| format!(":{l}")).unwrap_or_default();
            problems.push(format!("✗ {label}{at} — {}", issue.message));
        }
        // Scoped rules apply by glob; unscoped ones only where memory recalls them for this file.
        let stem = base_name(&label).rsplit_once('.').map(|(s, _)| s).unwrap_or(base_name(&label)).to_string();
        let recalled: Vec<String> = if rules.iter().any(|r| r.files.is_none()) {
            let opts = SearchOptions { types: vec!["rule".into()], project: project_of(cwd), min_score: None, min_matched: 2, mark_used: false, include_core: false, similar: Default::default() };
            with_memory(|m| m.search(&format!("{label} {stem}"), 12, &opts)).into_iter().map(|h| h.entry.id).collect()
        } else {
            Vec::new()
        };
        for rule in &rules {
            let applies = match &rule.files {
                Some(_) => rule_applies_to(rule, &label),
                None => recalled.contains(&rule.id),
            };
            if !applies {
                continue;
            }
            if let Some((line, message)) = rule_violation(rule, &text) {
                let at = line.map(|l| format!(":{l}")).unwrap_or_default();
                problems.push(format!("✗ {label}{at} — breaks rule \"{}\": {message}", rule.content));
            }
        }
        if problems.is_empty() {
            clean += 1;
            lines.push(format!("✓ {label} — {}", verdict.checked));
        } else {
            lines.extend(problems);
        }
    }
    let head = if checked > 0 && clean == checked {
        format!("verify: all {checked} file(s) clean{note}.")
    } else {
        format!("verify: {clean} of {checked} file(s) clean{note}. Fix the ✗ lines (read only around the reported line), then verify again.")
    };
    Ok(std::iter::once(head).chain(lines).collect::<Vec<_>>().join("\n"))
}


/// `neuro_status`: what is connected, for this workspace.
fn status(cwd: Option<&Path>) -> String {
    let stats = with_memory(|m| m.stats());
    let checked_rules = with_memory(|m| m.all(&["rule".to_string()], None))
        .iter()
        .filter_map(rule_from_entry)
        .count();
    let mut kinds: Vec<String> = TYPES
        .iter()
        .map(|t| format!("{} {}", stats.by_type.get(*t).copied().unwrap_or(0), t))
        .collect();
    kinds.retain(|k| !k.starts_with("0 "));
    let workspace = cwd
        .map(|p| format!("{} (project \"{}\")", p.display(), project_of(Some(p)).unwrap_or_default()))
        .unwrap_or_else(|| "unknown".into());
    [
        "Blackbox Build neurosymbolic layer: connected (MCP server blackbox-neuro).".to_string(),
        format!("Workspace: {workspace}"),
        match cwd.filter(|p| p.is_dir()) {
            Some(root) => {
                let (files, symbols) = crate::neuro_index::with_index(root, |i| (i.file_count(), i.symbol_count()));
                format!("Workspace index: {files} source file(s), {symbols} symbol(s); neuro_plan and neuro_locate search it.")
            }
            None => "Workspace index: no workspace folder.".to_string(),
        },
        format!("Built-in training set: {} lessons, recalled as core.", crate::neuro_core_pack::PACK.len()),
        format!(
            "Memory: {} entr{}{}; {checked_rules} rule(s) machine-checked by neuro_verify.",
            stats.total,
            if stats.total == 1 { "y" } else { "ies" },
            if kinds.is_empty() { String::new() } else { format!(" ({})", kinds.join(", ")) }
        ),
        "Tools: neuro_plan (propose → critique with file:line targets), neuro_locate (where code lives), \
         neuro_recall (ranked memory + core pack), neuro_record (save a rule/failure/pattern), \
         neuro_verify (deterministic checks; no paths = files changed in the last 30 min), \
         neuro_forget (drop a memory by id), neuro_status (this)."
            .to_string(),
    ]
    .join("\n")
        + &coding_status(cwd)
}

/// The Coding Agent's extra tools, for `neuro_status`.
fn coding_status(cwd: Option<&Path>) -> String {
    if !coding_profile() {
        return String::new();
    }
    let mut lines = vec![
        "Coding tools: neuro_task (build/test/lint with file:line problems), neuro_job (shell + background jobs), \
         neuro_usages, neuro_rename, neuro_search (code intelligence), neuro_package (Tauri installers)."
            .to_string(),
        crate::neuro_intel::embed_status(),
    ];
    if let Some(root) = cwd.filter(|p| p.is_dir()) {
        let jobs = crate::neuro_jobs::jobs_in(root);
        let running = jobs.iter().filter(|j| j.running()).count();
        if !jobs.is_empty() {
            lines.push(format!("Jobs this session: {} ({running} running).", jobs.len()));
        }
        let slots = crate::neuro_problems::problems_for(root);
        let errors: usize = slots.iter().map(|s| s.problems.iter().filter(|p| p.severity == "error").count()).sum();
        if !slots.is_empty() {
            lines.push(format!("Recorded problems: {errors} error(s) from {} task/job run(s) (neuro_task action=problems).", slots.len()));
        }
    }
    format!("\n{}", lines.join("\n"))
}

const SKIP_DIRS: &[&str] = &[
    "node_modules", "target", "dist", "build", "out", "coverage", "vendor", "__pycache__", "bin", "obj",
];
const MAX_WALK_DIRS: usize = 4000;
const MAX_WALK_DEPTH: usize = 8;

/// Source files under `root` modified in the last `minutes`, newest first.
/// Only languages neuro_verify can check; build output, dependencies and
/// hidden folders are skipped, and the walk is capped.
fn recent_source_files(root: &Path, minutes: u64) -> Vec<PathBuf> {
    use crate::neuro_verify::{language_for, Lang};
    let cutoff = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(minutes * 60))
        .unwrap_or(std::time::UNIX_EPOCH);
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    let mut visited = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        visited += 1;
        if visited > MAX_WALK_DIRS {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                if depth < MAX_WALK_DEPTH && !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_str()) {
                    stack.push((entry.path(), depth + 1));
                }
                continue;
            }
            if !kind.is_file() || matches!(language_for(&name), Lang::None | Lang::Prose) {
                continue;
            }
            if let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
                if modified >= cutoff {
                    found.push((modified, entry.path()));
                }
            }
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().take(MAX_VERIFY_FILES).map(|(_, p)| p).collect()
}
