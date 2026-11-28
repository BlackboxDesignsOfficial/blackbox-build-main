//! One-time move from the identity this codebase shipped with before it became
//! Blackbox Build: the data folder, the Tauri folders keyed by the bundle
//! identifier (WebView profile with the app's local storage, window state,
//! knowledge packs) and the user-level session command. API keys move lazily,
//! on first read, in [`crate::secrets`].
//!
//! Runs first thing in `run()` (and in the `--neuro-mcp` server), before
//! anything opens the data root or a WebView. Every step is best-effort and
//! retried on the next launch when it could not finish:
//!
//! - The data folder is renamed (one atomic step) and a junction / symlink is
//!   left at the old path so absolute paths saved in old chats (pasted
//!   images, the general workspace) keep resolving. When the rename is not
//!   possible it is copied; a copy that hits an error is discarded and this
//!   run keeps using the old folder through `BLACKBOX_HOME`.
//! - Identifier folders are copied without browser caches. A copy with errors
//!   (for example a still-running old build holding the profile) is discarded.
//!
//! A `.bb-identity-migrated` marker in each new folder records completion.

use std::fs;
use std::path::{Path, PathBuf};

/// Bundle identifier of builds made before the rebrand.
pub const LEGACY_IDENTIFIER: &str = "com.grokapp.desktop";
const MARKER: &str = ".bb-identity-migrated";

/// Browser cache folders that are rebuilt on demand: never worth copying.
const SKIP_DIRS: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "GrShaderCache",
    "GraphiteDawnCache",
    "ShaderCache",
    "DawnCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "CacheStorage",
    "ScriptCache",
    "Crashpad",
    "component_crx_cache",
    "extensions_crx_cache",
    "BrowserMetrics",
    "Safe Browsing",
];

/// What happened, for the log (written once logging is up).
#[derive(Debug, Default)]
pub struct Report {
    pub lines: Vec<String>,
}

impl Report {
    fn note(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }
}

/// Data folder only: the part the `--neuro-mcp` server needs (it never
/// creates a WebView). Safe to call from both entry points.
pub fn migrate_data_root(report: &mut Report) {
    if crate::paths::app_data_root_override().is_some() {
        return;
    }
    let Some(old) = crate::paths::legacy_app_data_root() else {
        return;
    };
    let new = crate::paths::app_data_root();
    if old == new || new.join(MARKER).exists() || !old.is_dir() {
        return;
    }
    if new.exists() {
        if has_user_data(&new) {
            // Data already lives in the new place (written by this build).
            mark(&new, &old);
            return;
        }
        // An empty skeleton (folders only): safe to replace.
        let _ = fs::remove_dir_all(&new);
    }
    if let Some(parent) = new.parent() {
        let _ = fs::create_dir_all(parent);
    }
    match fs::rename(&old, &new) {
        Ok(()) => {
            mark(&new, &old);
            match link_back(&old, &new) {
                Ok(()) => report.note(format!(
                    "moved data {} -> {} (old path links to the new one)",
                    old.display(),
                    new.display()
                )),
                Err(e) => report.note(format!(
                    "moved data {} -> {} (no link left at the old path: {e})",
                    old.display(),
                    new.display()
                )),
            }
        }
        Err(rename_err) => {
            let tmp = sibling(&new, "migrating");
            let _ = fs::remove_dir_all(&tmp);
            let errors = copy_tree(&old, &tmp, &[]);
            if errors.is_empty() && fs::rename(&tmp, &new).is_ok() {
                mark(&new, &old);
                report.note(format!(
                    "copied data {} -> {} (rename failed: {rename_err})",
                    old.display(),
                    new.display()
                ));
            } else {
                let _ = fs::remove_dir_all(&tmp);
                // Keep using the old folder for this run; retry next launch.
                std::env::set_var(crate::paths::HOME_ENV, &old);
                report.note(format!(
                    "data stays in {} for now ({} copy error(s), first: {})",
                    old.display(),
                    errors.len(),
                    errors
                        .first()
                        .map(String::as_str)
                        .unwrap_or("rename failed")
                ));
            }
        }
    }
}

/// Everything: data folder, identifier folders and the session command.
/// `identifier` is the running bundle identifier (release or `.dev`).
pub fn run(identifier: &str) -> Report {
    let mut report = Report::default();
    migrate_data_root(&mut report);
    migrate_identifier_dirs(identifier, &mut report);
    if let Some(line) = crate::session_api::migrate_legacy_cli_link() {
        report.note(line);
    }
    report
}

/// Write the report to the app log (call after `logging::init`).
pub fn log(report: &Report) {
    for line in &report.lines {
        tracing::info!(target: "blackbox_build::identity", "{line}");
    }
}

fn legacy_identifier_for(identifier: &str) -> String {
    if identifier.ends_with(".dev") {
        format!("{LEGACY_IDENTIFIER}.dev")
    } else {
        LEGACY_IDENTIFIER.to_string()
    }
}

/// Tauri keeps per-identifier folders (`%APPDATA%\<id>`, `%LOCALAPPDATA%\<id>`
/// with the WebView2 profile, and their macOS / Linux equivalents).
fn identifier_dir_pairs(identifier: &str) -> Vec<(PathBuf, PathBuf)> {
    let legacy = legacy_identifier_for(identifier);
    let Some(base) = directories::BaseDirs::new() else {
        return Vec::new();
    };
    let mut roots: Vec<PathBuf> = vec![
        base.data_dir().to_path_buf(),
        base.data_local_dir().to_path_buf(),
        base.config_dir().to_path_buf(),
        base.cache_dir().to_path_buf(),
    ];
    #[cfg(target_os = "macos")]
    roots.push(base.home_dir().join("Library").join("WebKit"));
    roots.sort();
    roots.dedup();
    roots
        .into_iter()
        .map(|r| (r.join(&legacy), r.join(identifier)))
        .collect()
}

fn migrate_identifier_dirs(identifier: &str, report: &mut Report) {
    if identifier.is_empty() || identifier.starts_with(LEGACY_IDENTIFIER) {
        return;
    }
    for (old, new) in identifier_dir_pairs(identifier) {
        if !old.is_dir() || new.join(MARKER).exists() {
            continue;
        }
        let tmp = sibling(&new, "migrating");
        let _ = fs::remove_dir_all(&tmp);
        let errors = copy_tree(&old, &tmp, SKIP_DIRS);
        if !errors.is_empty() {
            let _ = fs::remove_dir_all(&tmp);
            report.note(format!(
                "kept {} for a later launch ({} copy error(s), first: {})",
                old.display(),
                errors.len(),
                errors[0]
            ));
            continue;
        }
        // A profile created by an earlier run that could not migrate is
        // replaced: the old one holds the user's settings.
        if new.exists() {
            let _ = fs::remove_dir_all(&new);
        }
        if let Some(parent) = new.parent() {
            let _ = fs::create_dir_all(parent);
        }
        match fs::rename(&tmp, &new) {
            Ok(()) => {
                mark(&new, &old);
                report.note(format!("copied {} -> {}", old.display(), new.display()));
            }
            Err(e) => {
                let _ = fs::remove_dir_all(&tmp);
                report.note(format!("could not place {}: {e}", new.display()));
            }
        }
    }
}

/// Files that only exist once the app has been used.
fn has_user_data(root: &Path) -> bool {
    [
        "settings.json",
        "sessions_index.json",
        "projects.json",
        "neurosymbolic-memory.json",
    ]
    .iter()
    .any(|f| root.join(f).is_file())
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    path.with_file_name(format!("{name}.{suffix}"))
}

fn mark(new: &Path, old: &Path) {
    let _ = fs::write(
        new.join(MARKER),
        format!("migrated from {}\n", old.display()),
    );
}

/// Recursive copy; returns one line per failure (empty = complete).
fn copy_tree(from: &Path, to: &Path, skip: &[&str]) -> Vec<String> {
    let mut errors = Vec::new();
    if let Err(e) = fs::create_dir_all(to) {
        errors.push(format!("{}: {e}", to.display()));
        return errors;
    }
    let entries = match fs::read_dir(from) {
        Ok(e) => e,
        Err(e) => {
            errors.push(format!("{}: {e}", from.display()));
            return errors;
        }
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let src = entry.path();
        let dst = to.join(&name);
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if skip.iter().any(|s| s.eq_ignore_ascii_case(&name_str)) {
                continue;
            }
            errors.extend(copy_tree(&src, &dst, skip));
        } else if kind.is_file() {
            if let Err(e) = fs::copy(&src, &dst) {
                errors.push(format!("{}: {e}", src.display()));
            }
        }
        // Symlinks / junctions inside app data are not followed.
    }
    errors
}

/// Leave the old path pointing at the new folder.
fn link_back(old: &Path, new: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // A junction needs no elevation or Developer Mode (a symlink would).
        let out = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(old)
            .arg(new)
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(new, old).map_err(|e| e.to_string())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (old, new);
        Err("unsupported platform".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(label: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("bb-identity-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn copy_tree_skips_cache_dirs_and_reports_nothing_on_success() {
        let root = temp("copy");
        let from = root.join("from");
        fs::create_dir_all(from.join("EBWebView/Default/Local Storage/leveldb")).unwrap();
        fs::create_dir_all(from.join("EBWebView/Default/Cache/Cache_Data")).unwrap();
        fs::write(
            from.join("EBWebView/Default/Local Storage/leveldb/000003.log"),
            b"kv",
        )
        .unwrap();
        fs::write(
            from.join("EBWebView/Default/Cache/Cache_Data/data_0"),
            b"cached",
        )
        .unwrap();
        fs::write(from.join(".window-state.json"), b"{}").unwrap();
        let to = root.join("to");
        let errors = copy_tree(&from, &to, SKIP_DIRS);
        assert!(errors.is_empty(), "{errors:?}");
        assert!(to
            .join("EBWebView/Default/Local Storage/leveldb/000003.log")
            .is_file());
        assert!(to.join(".window-state.json").is_file());
        assert!(!to.join("EBWebView/Default/Cache").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_identifier_follows_dev_suffix() {
        assert_eq!(
            legacy_identifier_for("com.blackboxbuild.desktop"),
            "com.grokapp.desktop"
        );
        assert_eq!(
            legacy_identifier_for("com.blackboxbuild.desktop.dev"),
            "com.grokapp.desktop.dev"
        );
    }

    #[test]
    fn user_data_detection_and_sibling_names() {
        let root = temp("data");
        assert!(!has_user_data(&root));
        fs::write(root.join("settings.json"), b"{}").unwrap();
        assert!(has_user_data(&root));
        assert_eq!(
            sibling(Path::new("/a/data"), "migrating"),
            PathBuf::from("/a/data.migrating")
        );
        let _ = fs::remove_dir_all(&root);
    }
}
