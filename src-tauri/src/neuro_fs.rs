//! Real file system for the Neurosymbolic Workspace (Pulsar-style): any folder
//! or file on this PC, not only app projects.
//!
//! Reads detect binary files and cap at 5 MB. Saves are atomic (write beside,
//! then swap) and refuse to overwrite a file that changed on disk since it was
//! opened, unless forced, so the user never silently clobbers an agent edit or
//! another program's write. No delete: removing files stays with Explorer / the agent.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;

const MAX_READ_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsItem {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsText {
    pub path: String,
    pub text: String,
    pub size: u64,
    pub mtime: u64,
    pub binary: bool,
    pub too_large: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsStat {
    pub path: String,
    pub exists: bool,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: u64,
}

fn mtime_ms(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn shown(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

async fn blocking<R: Send + 'static>(
    f: impl FnOnce() -> Result<R, String> + Send + 'static,
) -> Result<R, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("file task failed: {e}"))?
}

/// Drive roots on Windows (C:\, D:\ …); `/` elsewhere.
#[tauri::command]
pub async fn neuro_fs_drives() -> Result<Vec<String>, String> {
    blocking(|| {
        if cfg!(windows) {
            Ok((b'A'..=b'Z')
                .map(|c| format!("{}:\\", c as char))
                .filter(|d| Path::new(d).exists())
                .collect())
        } else {
            Ok(vec!["/".to_string()])
        }
    })
    .await
}

/// A folder's entries, folders first, then files, each alphabetical.
#[tauri::command]
pub async fn neuro_fs_list(path: String) -> Result<Vec<FsItem>, String> {
    blocking(move || {
        let dir = PathBuf::from(path.trim());
        let read = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut out: Vec<FsItem> = read
            .flatten()
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                Some(FsItem {
                    name: e.file_name().to_string_lossy().into_owned(),
                    path: shown(&e.path()),
                    is_dir: meta.is_dir(),
                    size: if meta.is_dir() { 0 } else { meta.len() },
                    mtime: mtime_ms(&meta),
                })
            })
            .collect();
        out.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(out)
    })
    .await
}

#[tauri::command]
pub async fn neuro_fs_read(path: String) -> Result<FsText, String> {
    blocking(move || {
        let p = PathBuf::from(path.trim());
        let meta = std::fs::metadata(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        if meta.is_dir() {
            return Err(format!("{} is a folder", p.display()));
        }
        let base = FsText {
            path: shown(&p),
            text: String::new(),
            size: meta.len(),
            mtime: mtime_ms(&meta),
            binary: false,
            too_large: false,
        };
        if meta.len() > MAX_READ_BYTES {
            return Ok(FsText {
                too_large: true,
                ..base
            });
        }
        let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        if bytes.iter().take(8192).any(|b| *b == 0) {
            return Ok(FsText {
                binary: true,
                ..base
            });
        }
        let text = String::from_utf8(bytes)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        Ok(FsText { text, ..base })
    })
    .await
}

/// Save. With `expected_mtime`, refuses when the file changed on disk since it
/// was read (returns an error starting with "changed on disk"); `force` overrides.
#[tauri::command]
pub async fn neuro_fs_write(
    path: String,
    text: String,
    expected_mtime: Option<u64>,
    force: Option<bool>,
) -> Result<FsStat, String> {
    blocking(move || {
        let p = PathBuf::from(path.trim());
        if let (Some(expected), Ok(meta)) = (expected_mtime, std::fs::metadata(&p)) {
            let now = mtime_ms(&meta);
            if !force.unwrap_or(false) && expected != 0 && now != expected {
                return Err(format!(
                    "changed on disk since it was opened ({})",
                    p.display()
                ));
            }
        }
        let tmp = p.with_extension(format!(
            "{}.bbtmp",
            p.extension()
                .map(|e| e.to_string_lossy().into_owned())
                .unwrap_or_default()
        ));
        std::fs::write(&tmp, text.as_bytes()).map_err(|e| format!("write {}: {e}", p.display()))?;
        if let Err(e) = std::fs::rename(&tmp, &p) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("save {}: {e}", p.display()));
        }
        let meta = std::fs::metadata(&p).map_err(|e| e.to_string())?;
        Ok(FsStat {
            path: shown(&p),
            exists: true,
            is_dir: false,
            size: meta.len(),
            mtime: mtime_ms(&meta),
        })
    })
    .await
}

/// Cheap polling for open tabs: has anything changed on disk?
#[tauri::command]
pub async fn neuro_fs_stat(paths: Vec<String>) -> Result<Vec<FsStat>, String> {
    blocking(move || {
        Ok(paths
            .into_iter()
            .take(200)
            .map(|path| match std::fs::metadata(path.trim()) {
                Ok(meta) => FsStat {
                    path,
                    exists: true,
                    is_dir: meta.is_dir(),
                    size: meta.len(),
                    mtime: mtime_ms(&meta),
                },
                Err(_) => FsStat {
                    path,
                    exists: false,
                    is_dir: false,
                    size: 0,
                    mtime: 0,
                },
            })
            .collect())
    })
    .await
}

/// New empty file (never overwrites) or folder.
#[tauri::command]
pub async fn neuro_fs_create(path: String, dir: bool) -> Result<String, String> {
    blocking(move || {
        let p = PathBuf::from(path.trim());
        if p.exists() {
            return Err(format!("{} already exists", p.display()));
        }
        if dir {
            std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&p)
                .map_err(|e| e.to_string())?;
        }
        Ok(shown(&p))
    })
    .await
}

/// Where the Coding Agent's New Project puts projects: `Documents/Blackbox Code Projects`.
pub const PROJECTS_FOLDER: &str = "Blackbox Code Projects";

fn documents_dir() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|d| d.document_dir().map(Path::to_path_buf))
        .unwrap_or_else(|| crate::process_util::user_home().join("Documents"))
}

/// A project name that is a valid folder name on every system, or why not.
pub fn project_folder_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("Give the project a name.".into());
    }
    if n.chars().count() > 100 {
        return Err("Keep the project name under 100 characters.".into());
    }
    if let Some(c) = n.chars().find(|&c| {
        matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control()
    }) {
        return Err(format!("A project name cannot contain {c:?}."));
    }
    if n.ends_with('.') || n == "." || n == ".." {
        return Err("A project name cannot end with a dot.".into());
    }
    let stem = n.split('.').next().unwrap_or(n).trim().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem[3..].chars().all(|c| c.is_ascii_digit() && c != '0'));
    if reserved {
        return Err(format!("{n} is a name Windows reserves; choose another."));
    }
    Ok(n.to_string())
}

/// Create an empty project folder `name` in `base`; never reuses one that exists.
pub fn create_project_in(base: &Path, name: &str) -> Result<PathBuf, String> {
    let name = project_folder_name(name)?;
    std::fs::create_dir_all(base)
        .map_err(|e| format!("could not create {}: {e}", base.display()))?;
    let dir = base.join(&name);
    match std::fs::create_dir(&dir) {
        Ok(()) => Ok(dir),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(format!(
            "A project named {name} already exists in {}.",
            base.display()
        )),
        Err(e) => Err(format!("could not create {}: {e}", dir.display())),
    }
}

/// New Project (Coding Agent): an empty folder named by the user in
/// `Documents/Blackbox Code Projects`. Returns its path.
#[tauri::command]
pub async fn neuro_fs_new_project(name: String) -> Result<String, String> {
    blocking(move || {
        create_project_in(&documents_dir().join(PROJECTS_FOLDER), &name).map(|p| shown(&p))
    })
    .await
}

#[tauri::command]
pub async fn neuro_fs_rename(from: String, to: String) -> Result<String, String> {
    blocking(move || {
        let (a, b) = (PathBuf::from(from.trim()), PathBuf::from(to.trim()));
        if b.exists() {
            return Err(format!("{} already exists", b.display()));
        }
        std::fs::rename(&a, &b).map_err(|e| e.to_string())?;
        Ok(shown(&b))
    })
    .await
}

/// Show the item selected in Explorer (Finder / file manager elsewhere).
#[tauri::command]
pub async fn neuro_fs_reveal(path: String) -> Result<(), String> {
    blocking(move || {
        let p = PathBuf::from(path.trim());
        #[cfg(windows)]
        let r = std::process::Command::new("explorer")
            .arg(format!("/select,{}", p.display()))
            .spawn();
        #[cfg(target_os = "macos")]
        let r = std::process::Command::new("open").arg("-R").arg(&p).spawn();
        #[cfg(all(not(windows), not(target_os = "macos")))]
        let r = std::process::Command::new("xdg-open")
            .arg(p.parent().unwrap_or(&p))
            .spawn();
        r.map(|_| ()).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn neuro_fs_pick_folder() -> Result<Option<String>, String> {
    blocking(|| {
        Ok(rfd::FileDialog::new()
            .set_title("Add folder to the workspace")
            .pick_folder()
            .map(|p| shown(&p)))
    })
    .await
}

#[tauri::command]
pub async fn neuro_fs_pick_files() -> Result<Vec<String>, String> {
    blocking(|| {
        Ok(rfd::FileDialog::new()
            .set_title("Open files")
            .pick_files()
            .unwrap_or_default()
            .iter()
            .map(|p| shown(p))
            .collect())
    })
    .await
}

/* ------------------------------------------------------------------ */
/* Run a file (atom-script's job): the right interpreter, real output  */
/* ------------------------------------------------------------------ */

const RUN_OUTPUT_CAP: usize = 64 * 1024;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunResult {
    pub command: String,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub ms: u64,
    pub timed_out: bool,
}

/// Interpreter and arguments for a file, by extension.
fn runner_for(path: &Path) -> Option<(String, Vec<String>)> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let file = path.to_string_lossy().into_owned();
    let py = if cfg!(windows) { "py" } else { "python3" };
    Some(match ext.as_str() {
        "js" | "mjs" | "cjs" => ("node".into(), vec![file]),
        "ts" => (
            "node".into(),
            vec!["--experimental-strip-types".into(), file],
        ),
        "py" | "pyw" => (py.into(), vec![file]),
        "lua" => ("lua".into(), vec![file]),
        "rb" => ("ruby".into(), vec![file]),
        "go" => ("go".into(), vec!["run".into(), file]),
        "sh" => ("bash".into(), vec![file]),
        "ps1" => (
            "powershell".into(),
            vec![
                "-NoProfile".into(),
                "-ExecutionPolicy".into(),
                "Bypass".into(),
                "-File".into(),
                file,
            ],
        ),
        "bat" | "cmd" => ("cmd".into(), vec!["/C".into(), file]),
        _ => return None,
    })
}

fn read_capped(mut r: impl std::io::Read) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match r.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if buf.len() < RUN_OUTPUT_CAP {
                    let take = n.min(RUN_OUTPUT_CAP - buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                }
                // keep draining past the cap so the child never blocks on a full pipe
            }
        }
    }
    let mut s = String::from_utf8_lossy(&buf).into_owned();
    if buf.len() >= RUN_OUTPUT_CAP {
        s.push_str("\n… (output truncated at 64 KB)");
    }
    s
}

/// Run a file with its interpreter in its own folder; stdout/stderr captured
/// (64 KB each), killed at the timeout. No console window flashes up.
#[tauri::command]
pub async fn neuro_run(path: String, timeout_ms: Option<u64>) -> Result<RunResult, String> {
    blocking(move || {
        let p = PathBuf::from(path.trim());
        if !p.is_file() {
            return Err(format!("{} is not a file", p.display()));
        }
        let (program, args) = runner_for(&p).ok_or_else(|| {
            format!(
                "No runner for {} (supported: js, ts, py, lua, rb, go, sh, ps1, bat)",
                p.display()
            )
        })?;
        let command = format!(
            "{program} {}",
            args.iter()
                .map(|a| if a.contains(' ') {
                    format!("\"{a}\"")
                } else {
                    a.clone()
                })
                .collect::<Vec<_>>()
                .join(" ")
        );
        let mut cmd = std::process::Command::new(&program);
        cmd.args(&args)
            .current_dir(p.parent().unwrap_or(Path::new(".")))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let started = std::time::Instant::now();
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("{program}: {e} (is it installed and on PATH?)"))?;
        let out = child
            .stdout
            .take()
            .map(|s| std::thread::spawn(move || read_capped(s)));
        let err = child
            .stderr
            .take()
            .map(|s| std::thread::spawn(move || read_capped(s)));
        let limit =
            std::time::Duration::from_millis(timeout_ms.unwrap_or(30_000).clamp(1_000, 600_000));
        let mut timed_out = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if started.elapsed() >= limit => {
                    timed_out = true;
                    let _ = child.kill();
                    break child.wait().ok();
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(40)),
                Err(_) => break None,
            }
        };
        let stdout = out.and_then(|h| h.join().ok()).unwrap_or_default();
        let stderr = err.and_then(|h| h.join().ok()).unwrap_or_default();
        Ok(RunResult {
            command,
            exit_code: status.and_then(|s| s.code()),
            stdout,
            stderr,
            ms: started.elapsed().as_millis() as u64,
            timed_out,
        })
    })
    .await
}

/* ------------------------------------------------------------------ */
/* Binary files as base64 (the live preview's images, fonts, media)    */
/* ------------------------------------------------------------------ */

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsBinary {
    pub path: String,
    pub mime: String,
    pub base64: String,
    pub size: u64,
}

pub(crate) fn mime_for(path: &Path) -> &'static str {
    match path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("bmp") => "image/bmp",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("ogg" | "oga") => "audio/ogg",
        Some("m4a") => "audio/mp4",
        Some("mp4" | "m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("json") => "application/json",
        Some("js" | "mjs" | "cjs") => "text/javascript",
        Some("css") => "text/css",
        Some("txt" | "md" | "csv") => "text/plain",
        Some("xml") => "application/xml",
        Some("html" | "htm") => "text/html",
        _ => "application/octet-stream",
    }
}

pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// A file as base64 with its MIME type (refused past max_bytes, default 3 MB).
#[tauri::command]
pub async fn neuro_fs_read_base64(
    path: String,
    max_bytes: Option<u64>,
) -> Result<FsBinary, String> {
    blocking(move || {
        let p = PathBuf::from(path.trim());
        let meta = std::fs::metadata(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        let cap = max_bytes.unwrap_or(3 * 1024 * 1024);
        if meta.len() > cap {
            return Err(format!("{} is larger than {} KB", p.display(), cap / 1024));
        }
        let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(FsBinary {
            path: shown(&p),
            mime: mime_for(&p).to_string(),
            base64: base64_encode(&bytes),
            size: meta.len(),
        })
    })
    .await
}

#[cfg(test)]
mod base64_tests {
    #[test]
    fn encodes_like_the_standard() {
        assert_eq!(super::base64_encode(b""), "");
        assert_eq!(super::base64_encode(b"f"), "Zg==");
        assert_eq!(super::base64_encode(b"fo"), "Zm8=");
        assert_eq!(super::base64_encode(b"foobar"), "Zm9vYmFy");
    }
}

#[cfg(test)]
mod new_project_tests {
    use super::*;

    #[test]
    fn project_names_must_be_valid_folder_names() {
        assert_eq!(project_folder_name("  My Game  ").as_deref(), Ok("My Game"));
        assert!(project_folder_name("").is_err());
        assert!(project_folder_name("a/b").is_err());
        assert!(project_folder_name("what?").is_err());
        assert!(project_folder_name("name.").is_err());
        assert!(project_folder_name("..").is_err());
        assert!(project_folder_name("con").is_err());
        assert!(project_folder_name("COM3.txt").is_err());
        assert!(project_folder_name("COM0").is_ok());
        assert!(project_folder_name("Console").is_ok());
        assert!(project_folder_name(&"x".repeat(101)).is_err());
    }

    #[test]
    fn a_new_project_is_an_empty_folder_and_never_reuses_one() {
        let base = std::env::temp_dir()
            .join(format!("bb-new-project-{}", std::process::id()))
            .join(PROJECTS_FOLDER);
        let _ = std::fs::remove_dir_all(&base);
        let dir = create_project_in(&base, "Space Shooter").unwrap();
        assert_eq!(dir, base.join("Space Shooter"));
        assert!(dir.is_dir());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        assert!(create_project_in(&base, "Space Shooter")
            .unwrap_err()
            .contains("already exists"));
        let _ = std::fs::remove_dir_all(base.parent().unwrap());
    }
}
