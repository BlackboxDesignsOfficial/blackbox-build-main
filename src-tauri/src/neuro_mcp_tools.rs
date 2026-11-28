//! The base tool list the neuro MCP server offers (kept apart from neuro_mcp.rs).

use super::*;

pub(super) fn base_tools() -> Value {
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
