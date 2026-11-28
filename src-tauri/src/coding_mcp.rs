//! Coding MCP: stdio MCP servers for Coding Agent sessions only (Settings >
//! Account > Coding MCP). A Coding Agent session gets exactly these plus the
//! app's neuro tools; the main chat's MCP servers (e.g. atom-mcp) are not
//! offered to it, and these are never offered to the main chat.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvPair {
    pub name: String,
    pub value: String,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodingMcpServer {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: Vec<EnvPair>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn file() -> PathBuf {
    crate::paths::app_data_root().join("coding-mcp.json")
}

pub fn load() -> Vec<CodingMcpServer> {
    std::fs::read_to_string(file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

#[tauri::command]
pub fn coding_mcp_get() -> Vec<CodingMcpServer> {
    load()
}

#[tauri::command]
pub fn coding_mcp_set(servers: Vec<CodingMcpServer>) -> Result<(), String> {
    let mut seen = HashSet::new();
    for s in &servers {
        let name = s.name.trim();
        if name.is_empty() || s.command.trim().is_empty() {
            return Err("every server needs a name and a command".into());
        }
        if name == "neuro" {
            return Err("\"neuro\" is reserved for the app's own tools".into());
        }
        if !seen.insert(name.to_lowercase()) {
            return Err(format!("two servers are named {name}"));
        }
    }
    let path = file();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(&servers).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| e.to_string())
}

/// The ACP `mcpServers` entries for a Coding Agent session (enabled servers only).
pub fn session_servers() -> Value {
    Value::Array(
        load()
            .into_iter()
            .filter(|s| s.enabled)
            .map(|s| {
                json!({
                    "name": s.name.trim(),
                    "command": s.command.trim(),
                    "args": s.args,
                    "env": s.env.iter().map(|e| json!({ "name": e.name, "value": e.value })).collect::<Vec<_>>(),
                })
            })
            .collect(),
    )
}

fn sessions() -> &'static Mutex<HashSet<String>> {
    static S: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashSet::new()))
}

fn armed() -> &'static Mutex<HashMap<String, Instant>> {
    static A: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    A.get_or_init(|| Mutex::new(HashMap::new()))
}

fn norm(cwd: &str) -> String {
    cwd.trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

/// The Coding Agent marks its session (and arms its folder for the next open) before connecting.
#[tauri::command]
pub fn coding_session_register(session_id: String, cwd: String) {
    if !session_id.trim().is_empty() {
        sessions()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(session_id.trim().to_string());
    }
    if !cwd.trim().is_empty() {
        armed()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(norm(&cwd), Instant::now());
    }
}

/// Is the session being opened a Coding Agent session?
pub fn is_coding(resume_session_id: Option<&str>, cwd: &str) -> bool {
    if let Some(id) = resume_session_id.map(str::trim).filter(|s| !s.is_empty()) {
        if sessions()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(id)
        {
            return true;
        }
    }
    let mut a = armed().lock().unwrap_or_else(|e| e.into_inner());
    match a.remove(&norm(cwd)) {
        Some(at) => at.elapsed() < Duration::from_secs(90),
        None => false,
    }
}
