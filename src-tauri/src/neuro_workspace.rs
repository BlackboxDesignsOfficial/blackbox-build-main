//! Neurosymbolic Workspace: the app's own section over the symbolic engine.
//!
//! Thin async commands over the index, agents, five checks, type checker,
//! memory and knowledge packs. Every read is confined to the project root.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::neuro_checks::{run_checks, CheckInput, CheckReport};
use crate::neuro_index::{fuzzy_score, with_index};
use crate::neuro_memory::{project_key, with_memory};
use crate::neuro_packs::{PackEntry, PackSummary, TeachResult};

const READ_WINDOW: usize = 3000;

async fn blocking<R: Send + 'static>(
    f: impl FnOnce() -> Result<R, String> + Send + 'static,
) -> Result<R, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("workspace task failed: {e}"))?
}

fn root_of(project: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(project.trim());
    if p.is_dir() {
        Ok(p)
    } else {
        Err("Open a project folder to use the workspace.".into())
    }
}

/// `rel` inside `root`, refusing anything that resolves outside it.
fn resolve_in(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let candidate = if Path::new(rel).is_absolute() {
        PathBuf::from(rel)
    } else {
        root.join(rel)
    };
    let base = root.canonicalize().map_err(|e| e.to_string())?;
    let full = candidate
        .canonicalize()
        .map_err(|_| format!("{rel} not found"))?;
    if !full.starts_with(&base) {
        return Err(format!("{rel} is outside the project"));
    }
    Ok(full)
}

fn rel_of(root: &Path, full: &Path) -> String {
    let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    full.strip_prefix(&base)
        .unwrap_or(full)
        .to_string_lossy()
        .replace('\\', "/")
}

#[tauri::command]
pub async fn neuro_ws_overview(project: String) -> Result<Value, String> {
    blocking(move || {
        // Without a project open: what memory and the training sets hold.
        let root = if project.trim().is_empty() {
            None
        } else {
            Some(root_of(&project)?)
        };
        let (files, symbols) = root.as_ref().map_or((0, 0), |r| {
            with_index(r, |i| (i.file_count(), i.symbol_count()))
        });
        let stats = with_memory(|m| m.stats());
        let enforced = with_memory(|m| m.all(&["rule".to_string()], None))
            .iter()
            .filter_map(crate::neuro_verify::rule_from_entry)
            .count();
        let packs = crate::neuro_packs::list();
        let types = root
            .as_ref()
            .is_some_and(|r| crate::neuro_tsserver::find_tsserver(&r.join("index.ts")).is_some());
        let shown = root.as_ref().map(|r| r.to_string_lossy().into_owned());
        Ok(json!({
            "root": shown,
            "project": shown.as_deref().and_then(project_key),
            "files": files,
            "symbols": symbols,
            "memory": { "total": stats.total, "byType": stats.by_type, "file": stats.file },
            "enforcedRules": enforced,
            "packs": packs.len(),
            "packEntries": packs.iter().map(|p| p.entries).sum::<usize>(),
            "typeChecker": types,
        }))
    })
    .await
}

#[tauri::command]
pub async fn neuro_ws_find_files(
    project: String,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<Value>, String> {
    blocking(move || {
        let root = root_of(&project)?;
        let max = limit.unwrap_or(40).clamp(1, 200);
        let paths = with_index(&root, |i| i.file_paths());
        let mut scored: Vec<(f64, String, Vec<usize>)> = paths
            .into_iter()
            .filter_map(|p| fuzzy_score(&query, &p).map(|(s, pos)| (s, p, pos)))
            .collect();
        if query.trim().is_empty() {
            scored.sort_by(|a, b| a.1.cmp(&b.1));
        } else {
            scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.len().cmp(&b.1.len())));
        }
        Ok(scored
            .into_iter()
            .take(max)
            .map(|(score, path, positions)| json!({ "path": path, "score": (score * 100.0).round() / 100.0, "positions": positions }))
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn neuro_ws_outline(project: String, path: String) -> Result<Vec<Value>, String> {
    blocking(move || {
        let root = root_of(&project)?;
        let full = resolve_in(&root, &path)?;
        let rel = rel_of(&root, &full);
        let syms = with_index(&root, |i| i.outline_of(&rel)).unwrap_or_else(|| {
            std::fs::read_to_string(&full)
                .map(|t| crate::neuro_index::outline(&rel, &t))
                .unwrap_or_default()
        });
        Ok(syms
            .into_iter()
            .map(|s| json!({ "name": s.name, "kind": s.kind, "start": s.start, "end": s.end }))
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn neuro_ws_read(
    project: String,
    path: String,
    start: Option<usize>,
    end: Option<usize>,
) -> Result<Value, String> {
    blocking(move || {
        let root = root_of(&project)?;
        let full = resolve_in(&root, &path)?;
        let text = std::fs::read_to_string(&full).map_err(|e| format!("read {path}: {e}"))?;
        let lines: Vec<&str> = text.lines().collect();
        let total = lines.len();
        let s = start.unwrap_or(1).max(1).min(total.max(1));
        let e = end.unwrap_or(s + READ_WINDOW - 1).min(total).min(s + READ_WINDOW - 1).max(s);
        let slice = if total == 0 { String::new() } else { lines[s - 1..e].join("\n") };
        Ok(json!({ "path": rel_of(&root, &full), "text": slice, "start": s, "end": e, "total": total }))
    })
    .await
}

/// The semantic stage: the request's parts grounded in this workspace's code by
/// meaning (the embedding model), for the logic planner.
#[tauri::command]
pub async fn neuro_ws_ground(
    project: String,
    parts: Vec<String>,
    limit: Option<usize>,
) -> Result<crate::neuro_intel::Grounding, String> {
    let root = root_of(&project)?;
    let limit = limit.unwrap_or(6).clamp(1, 20);
    // A plain thread: the embedding client runs its own runtime.
    tauri::async_runtime::spawn_blocking(move || {
        std::thread::spawn(move || crate::neuro_intel::ground(&root, &parts, limit))
            .join()
            .map_err(|_| "grounding stopped".to_string())?
    })
    .await
    .map_err(|e| format!("workspace task failed: {e}"))?
}

#[tauri::command]
pub async fn neuro_ws_locate(
    project: String,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<Value>, String> {
    blocking(move || {
        let root = root_of(&project)?;
        let (hits, _) = with_index(&root, |i| i.locate(&query, limit.unwrap_or(20).clamp(1, 60), &[]));
        Ok(hits
            .into_iter()
            .map(|h| json!({ "path": h.path, "name": h.name, "kind": h.kind, "start": h.start, "end": h.end, "score": h.score, "matched": h.matched }))
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn neuro_ws_graph(
    project: String,
    path: Option<String>,
    name: String,
) -> Result<Value, String> {
    blocking(move || {
        let root = root_of(&project)?;
        let rel = match &path {
            Some(p) if !p.trim().is_empty() => Some(rel_of(&root, &resolve_in(&root, p)?)),
            _ => None,
        };
        let (callers, callees, defs) = with_index(&root, |i| {
            let callers = i.callers(&name, 60);
            let callees = rel
                .as_deref()
                .map(|r| i.callees(r, &name, 40))
                .unwrap_or_default();
            let defs: Vec<Value> = i
                .definitions(&name)
                .into_iter()
                .map(|(p, s)| json!({ "path": p, "line": s.start, "end": s.end, "kind": s.kind }))
                .collect();
            (callers, callees, defs)
        });
        Ok(json!({ "name": name, "definitions": defs, "callers": callers, "callees": callees }))
    })
    .await
}

/// The five checks on a file, or on proposed `code` (appended, or replacing start..=end).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn neuro_ws_check(
    project: String,
    path: String,
    code: Option<String>,
    start: Option<usize>,
    end: Option<usize>,
    constraints: Option<String>,
    types: Option<bool>,
) -> Result<CheckReport, String> {
    blocking(move || {
        let root = root_of(&project)?;
        Ok(check_in(
            &root,
            &path,
            code.as_deref(),
            start.zip(end),
            constraints.as_deref().unwrap_or(""),
            types.unwrap_or(false),
        ))
    })
    .await
}

/// Shared by the workspace and the `neuro_check` MCP tool.
pub fn check_in(
    root: &Path,
    path: &str,
    code: Option<&str>,
    replace: Option<(usize, usize)>,
    constraints: &str,
    types: bool,
) -> CheckReport {
    let full = resolve_in(root, path).unwrap_or_else(|_| root.join(path));
    let rel = rel_of(root, &full);
    let current = std::fs::read_to_string(&full).unwrap_or_default();
    let code = code.filter(|c| !c.trim().is_empty());
    let type_result = types.then(|| {
        let text = match code {
            Some(c) => crate::neuro_checks::apply_change(&current, c, replace),
            None => current.clone(),
        };
        crate::neuro_tsserver::diagnostics(&full, Some(&text))
    });
    run_checks(CheckInput {
        path: &rel,
        current: &current,
        code,
        replace,
        constraints,
        project: project_key(&root.to_string_lossy()),
        types: type_result,
    })
}

#[tauri::command]
pub async fn neuro_ws_types(
    project: String,
    path: String,
) -> Result<Vec<crate::neuro_checks::TypeDiag>, String> {
    blocking(move || {
        let root = root_of(&project)?;
        let full = resolve_in(&root, &path)?;
        crate::neuro_tsserver::diagnostics(&full, None)
    })
    .await
}

#[tauri::command]
pub async fn neuro_pack_list() -> Result<Vec<PackSummary>, String> {
    blocking(|| Ok(crate::neuro_packs::list())).await
}

#[tauri::command]
pub async fn neuro_pack_entries(name: String) -> Result<Vec<PackEntry>, String> {
    blocking(move || {
        crate::neuro_packs::load(&name)
            .map(|p| p.entries)
            .ok_or_else(|| format!("no pack named {name}"))
    })
    .await
}

#[tauri::command]
pub async fn neuro_pack_import(path: String) -> Result<Vec<PackSummary>, String> {
    blocking(move || crate::neuro_packs::import(&path)).await
}

/// Documentation and examples straight into training sets (a folder: one set per subfolder), taught.
#[tauri::command]
pub async fn neuro_pack_import_docs(
    path: String,
) -> Result<Vec<crate::neuro_packs::ImportedSet>, String> {
    blocking(move || crate::neuro_packs::import_docs(&path)).await
}

#[tauri::command]
pub async fn neuro_pack_teach(name: String) -> Result<TeachResult, String> {
    blocking(move || crate::neuro_packs::teach(&name)).await
}

/// Remove a taught training set: its file and the lessons it wrote into memory.
#[tauri::command]
pub async fn neuro_pack_remove(name: String) -> Result<crate::neuro_packs::RemovedSet, String> {
    blocking(move || crate::neuro_packs::remove(&name)).await
}
