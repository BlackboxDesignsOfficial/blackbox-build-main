//! Where job and task results go after a run (shared by the `--neuro-mcp`
//! server and the app, through files under `{app data}/jobs/`):
//!
//! - `problems.json`: the latest matched problems per workspace and run slot
//!   (a task id, or the command's program). A clean run of the same slot
//!   clears its problems. The Coding Agent's Problems view and the next
//!   VERIFY note read this (`neuro_task_problems`).
//! - `index.json`: recent jobs of every session (id, pid, workspace, status,
//!   log path) so a session can read another one's log or stop it.
//! - Memory: a failed run's first errors are recorded as `failure` entries
//!   (the same sentence again only confirms it), so recall — by words, and by
//!   meaning when the Coding Embed model is on — brings them back when a
//!   similar build breaks later.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::neuro_jobs::{now_ms, Job};
use crate::neuro_matchers::{resolve_path, Problem};

const MAX_PROBLEMS_PER_SLOT: usize = 200;
const MAX_INDEX: usize = 80;
const MAX_MEMORY_PER_RUN: usize = 2;

static FILE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotRecord {
    pub slot: String,
    pub command: String,
    pub job: String,
    pub finished_at: u64,
    pub exit_code: i32,
    /// Problems with workspace-relative `rel` and absolute `path`.
    pub problems: Vec<StoredProblem>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredProblem {
    pub path: String,
    pub rel: String,
    pub line: usize,
    #[serde(default)]
    pub column: Option<usize>,
    pub severity: String,
    #[serde(default)]
    pub code: Option<String>,
    pub message: String,
    pub source: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProblemsFile {
    /// workspace key (lower-cased, forward slashes) → slot → record
    workspaces: BTreeMap<String, BTreeMap<String, SlotRecord>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IndexEntry {
    id: String,
    pid: u32,
    owner_pid: u32,
    root: String,
    command: String,
    label: String,
    log: String,
    started_at: u64,
    #[serde(default)]
    ended_at: Option<u64>,
    #[serde(default)]
    exit_code: Option<i32>,
}

fn jobs_dir() -> PathBuf {
    crate::paths::app_data_root().join("jobs")
}

pub fn workspace_key(root: &Path) -> String {
    root.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Cross-process lock around a read-modify-write: every session's server and
/// the app update these files. Best effort: after the store's wait a busy
/// lock still lets the write through.
fn lock_file(path: &Path) -> Option<crate::store_lock::ExclusiveLock> {
    crate::store_lock::lock_exclusive(path).ok()
}

fn write_json<T: Serialize>(path: &Path, value: &T) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    if let Ok(text) = serde_json::to_string_pretty(value) {
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

/// Which slot a run belongs to: the task, else the command's program.
fn slot_for(job: &Job) -> String {
    if let Some(task) = &job.task {
        return task.clone();
    }
    crate::neuro_output::command_heads(&job.command)
        .into_iter()
        .map(|(head, sub)| {
            // `cargo build`, `npm test`; not `exit 0` or `get-item path`
            let word = sub.starts_with(|c: char| c.is_ascii_alphabetic())
                && sub
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_'));
            if word {
                format!("{head} {sub}")
            } else {
                head
            }
        })
        .next()
        .unwrap_or_else(|| "command".into())
}

/// Programs whose failures are worth carrying into the next turn even when
/// no matcher found a file:line problem (builds, tests, linters, installs).
const BUILD_TOOLS: &[&str] = &[
    "cargo",
    "rustc",
    "tsc",
    "vue-tsc",
    "tsgo",
    "eslint",
    "biome",
    "prettier",
    "vitest",
    "jest",
    "mocha",
    "playwright",
    "pytest",
    "ruff",
    "mypy",
    "go",
    "dotnet",
    "msbuild",
    "make",
    "cmake",
    "ninja",
    "gradle",
    "gradlew",
    "mvn",
    "tauri",
    "vite",
    "webpack",
    "next",
    "nuxt",
    "deno",
    "bun",
    "npm",
    "pnpm",
    "yarn",
    "swift",
    "xcodebuild",
    "zig",
    "gcc",
    "g++",
    "clang",
];

/// A task run, a run with problems and a clean run always count. A failed
/// ad-hoc command without problems (a probe such as `Get-Item missing`, a
/// script the agent is trying out) only counts when it is a build tool: the
/// agent saw its output already, and the next turn should not be nagged.
fn worth_recording(job: &Job, exit_code: i32, stored: &[StoredProblem]) -> bool {
    job.task.is_some()
        || !stored.is_empty()
        || exit_code == 0
        || crate::neuro_output::command_heads(&job.command)
            .iter()
            .any(|(head, _)| BUILD_TOOLS.contains(&head.as_str()))
}

/// Store a finished run's problems and remember its first errors.
pub fn record_run(job: &Job, exit_code: i32, problems: &[Problem]) {
    let stored: Vec<StoredProblem> = problems
        .iter()
        .take(MAX_PROBLEMS_PER_SLOT)
        .map(|p| {
            let (abs, rel) = resolve_path(&p.file, &job.cwd, &job.root);
            StoredProblem {
                path: abs.to_string_lossy().into_owned(),
                rel,
                line: p.line,
                column: p.column,
                severity: p.severity.clone(),
                code: p.code.clone(),
                message: p.message.clone(),
                source: p.source.clone(),
            }
        })
        .collect();
    if !worth_recording(job, exit_code, &stored) {
        return;
    }
    let slot = slot_for(job);
    {
        let _guard = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let file = jobs_dir().join("problems.json");
        let _lock = lock_file(&file);
        let mut data: ProblemsFile = read_json(&file);
        let ws = data.workspaces.entry(workspace_key(&job.root)).or_default();
        // A run without problems clears its slot; one with problems replaces it.
        if stored.is_empty() && exit_code == 0 {
            ws.remove(&slot);
        } else {
            ws.insert(
                slot.clone(),
                SlotRecord {
                    slot: slot.clone(),
                    command: job.command.clone(),
                    job: job.id.clone(),
                    finished_at: now_ms(),
                    exit_code,
                    problems: stored.clone(),
                },
            );
        }
        write_json(&file, &data);
    }
    // Unit tests never write to the shared memory store.
    if exit_code != 0 && !cfg!(test) {
        remember_errors(job, &slot, &stored);
    }
}

/// First distinct errors of a failed run → `failure` memory (normalized so a
/// repeat only confirms the entry).
fn remember_errors(job: &Job, slot: &str, problems: &[StoredProblem]) {
    let project = crate::neuro_memory::project_key(&job.root.to_string_lossy());
    let mut seen: Vec<String> = Vec::new();
    for p in problems.iter().filter(|p| p.severity == "error") {
        if seen.len() >= MAX_MEMORY_PER_RUN {
            break;
        }
        let what = p.code.clone().unwrap_or_else(|| p.source.clone());
        if seen.contains(&what) {
            continue;
        }
        seen.push(what.clone());
        let message: String = p.message.chars().take(240).collect();
        let content = format!("`{slot}` failed with {what} in {}: {message}", p.rel);
        let mut tags = vec!["build".to_string(), p.source.clone()];
        if let Some(ext) = Path::new(&p.rel).extension().and_then(|e| e.to_str()) {
            tags.push(ext.to_lowercase());
        }
        let mut meta = serde_json::Map::new();
        meta.insert("path".into(), json!(p.rel));
        meta.insert("line".into(), json!(p.line));
        meta.insert("check".into(), json!("task"));
        meta.insert("command".into(), json!(job.command));
        let _ = crate::neuro_memory::with_memory(|m| {
            m.add("failure", &content, &tags, Some(meta), project.clone())
        });
    }
}

/// Latest problems for a workspace, every slot.
pub fn problems_for(root: &Path) -> Vec<SlotRecord> {
    let _guard = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let data: ProblemsFile = read_json(&jobs_dir().join("problems.json"));
    data.workspaces
        .get(&workspace_key(root))
        .map(|m| m.values().cloned().collect())
        .unwrap_or_default()
}

/// Forget a workspace's stored problems (all slots, or one).
pub fn clear_problems(root: &Path, slot: Option<&str>) {
    let _guard = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let file = jobs_dir().join("problems.json");
    let _lock = lock_file(&file);
    let mut data: ProblemsFile = read_json(&file);
    if let Some(ws) = data.workspaces.get_mut(&workspace_key(root)) {
        match slot {
            Some(s) => {
                ws.remove(s);
            }
            None => ws.clear(),
        }
    }
    write_json(&file, &data);
}

/// Problems as text for the model (`neuro_task action=problems`).
pub fn problems_text(root: &Path, file: Option<&str>) -> String {
    let slots = problems_for(root);
    if slots.is_empty() {
        return "No problems recorded from tasks or jobs in this workspace (run a build, lint or test task first).".into();
    }
    let filter = file.map(|f| f.replace('\\', "/").to_lowercase());
    let mut out = String::new();
    for rec in slots {
        let list: Vec<&StoredProblem> = rec
            .problems
            .iter()
            .filter(|p| {
                filter.as_ref().is_none_or(|f| {
                    p.rel.to_lowercase().ends_with(f.as_str())
                        || p.path
                            .replace('\\', "/")
                            .to_lowercase()
                            .ends_with(f.as_str())
                })
            })
            .collect();
        if list.is_empty() && filter.is_some() {
            continue;
        }
        out.push_str(&format!(
            "{} (exit {}, job {}, {} problem{}):\n",
            rec.slot,
            rec.exit_code,
            rec.job,
            list.len(),
            if list.len() == 1 { "" } else { "s" }
        ));
        for p in list.iter().take(60) {
            out.push_str(&format!(
                "  {}:{}{} {}{}: {}\n",
                p.rel,
                p.line,
                p.column.map(|c| format!(":{c}")).unwrap_or_default(),
                p.severity,
                p.code.as_ref().map(|c| format!(" {c}")).unwrap_or_default(),
                p.message
            ));
        }
    }
    if out.is_empty() {
        "No recorded problems in that file.".into()
    } else {
        out
    }
}

/* ------------------------------------------------------------------ */
/* Job index (other sessions)                                          */
/* ------------------------------------------------------------------ */

pub fn note_job_index(job: &Job, exit: Option<i32>) {
    let _guard = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let file = jobs_dir().join("index.json");
    let _lock = lock_file(&file);
    let mut list: Vec<IndexEntry> = read_json(&file);
    let entry = IndexEntry {
        id: job.id.clone(),
        pid: job.pid,
        owner_pid: std::process::id(),
        root: workspace_key(&job.root),
        command: job.command.clone(),
        label: job.label.clone(),
        log: job.log.to_string_lossy().into_owned(),
        started_at: job.started_ms,
        ended_at: exit.map(|_| now_ms()),
        exit_code: exit,
    };
    list.retain(|e| e.id != entry.id);
    list.push(entry);
    let excess = list.len().saturating_sub(MAX_INDEX);
    if excess > 0 {
        list.drain(..excess);
    }
    write_json(&file, &list);
}

fn pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        let out = crate::process_util::command("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output();
        out.map(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
            .unwrap_or(false)
    }
    #[cfg(unix)]
    {
        unsafe { libc::kill(pid as i32, 0) == 0 }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        false
    }
}

fn index_entry(id: &str) -> Option<IndexEntry> {
    let _guard = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let list: Vec<IndexEntry> = read_json(&jobs_dir().join("index.json"));
    list.into_iter()
        .find(|e| e.id.eq_ignore_ascii_case(id.trim()))
}

pub fn other_session_jobs(root: &Path) -> Vec<String> {
    let key = workspace_key(root);
    let me = std::process::id();
    let list: Vec<IndexEntry> = {
        let _guard = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        read_json(&jobs_dir().join("index.json"))
    };
    list.into_iter()
        .rev()
        .filter(|e| e.root == key && e.owner_pid != me)
        .take(8)
        .map(|e| {
            let state = match e.exit_code {
                Some(code) => format!("exited {code}"),
                None if pid_alive(e.pid) => "running".into(),
                None => "ended".into(),
            };
            format!("{} · {} · {}", e.id, state, e.label)
        })
        .collect()
}

/// `output` for a job another session started: the tail of its log.
pub fn foreign_job_output(
    id: &str,
    root: Option<&Path>,
    max_chars: usize,
) -> Result<String, String> {
    let e = index_entry(id).ok_or_else(|| format!("No job {id} (see neuro_job action=list)."))?;
    if let Some(r) = root {
        if workspace_key(r) != e.root {
            return Err(format!("Job {id} belongs to another workspace."));
        }
    }
    let text = std::fs::read(&e.log)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let state = match e.exit_code {
        Some(code) => format!("exited {code}"),
        None if pid_alive(e.pid) => "running (another session)".into(),
        None => "ended".into(),
    };
    Ok(format!(
        "Job {} · {} · {}\n{}\nLog: {}\n",
        e.id,
        state,
        e.label,
        crate::neuro_output::for_model(&text, &e.command, max_chars, Some(&e.log)),
        e.log
    ))
}

pub fn stop_foreign_job(id: &str) -> Result<String, String> {
    let e = index_entry(id).ok_or_else(|| format!("No job {id} (see neuro_job action=list)."))?;
    if e.exit_code.is_some() || !pid_alive(e.pid) {
        return Ok(format!("Job {id} is not running."));
    }
    #[cfg(windows)]
    let ok = crate::process_util::kill_process_tree(e.pid);
    #[cfg(unix)]
    let ok = unsafe { libc::kill(-(e.pid as i32), libc::SIGTERM) == 0 };
    #[cfg(not(any(unix, windows)))]
    let ok = false;
    Ok(if ok {
        format!("Stopped job {id} (started by another session).")
    } else {
        format!("Could not stop job {id} (pid {}).", e.pid)
    })
}

/* ------------------------------------------------------------------ */
/* App side                                                            */
/* ------------------------------------------------------------------ */

/// Problems from task / job runs in a workspace, for the Coding Agent's
/// Problems view and VERIFY note.
#[tauri::command]
pub async fn neuro_task_problems(root: String) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let slots = problems_for(Path::new(root.trim()));
        serde_json::to_value(slots).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn neuro_task_problems_clear(root: String, slot: Option<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        clear_problems(Path::new(root.trim()), slot.as_deref());
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}
