//! "Blackbox Build — Live Preview": the HTML preview from the Neurosymbolic
//! editor as its own OS window. Native frame, freely resizable and
//! maximisable (as large as the screen), focus-or-create like the
//! appearance editor. It renders the editor's buffer, which the main window
//! publishes to the shared localStorage (see src/lib/htmlPreviewBridge.ts).

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

pub const HTML_PREVIEW_WINDOW_LABEL: &str = "html-preview";

const PREVIEW_WIDTH: f64 = 1024.0;
const PREVIEW_HEIGHT: f64 = 760.0;
const PREVIEW_MIN_WIDTH: f64 = 320.0;
const PREVIEW_MIN_HEIGHT: f64 = 240.0;

/// Open (or focus) the live preview window.
#[tauri::command]
pub async fn open_html_preview_window(app: AppHandle) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window(HTML_PREVIEW_WINDOW_LABEL) {
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(());
    }
    let window = WebviewWindowBuilder::new(
        &app,
        HTML_PREVIEW_WINDOW_LABEL,
        WebviewUrl::App("index.html#/html-preview".into()),
    )
    .title("Blackbox Build — Live Preview")
    .inner_size(PREVIEW_WIDTH, PREVIEW_HEIGHT)
    .min_inner_size(PREVIEW_MIN_WIDTH, PREVIEW_MIN_HEIGHT)
    .resizable(true)
    .maximizable(true)
    .focused(true)
    .build()
    .map_err(|e| format!("could not open the preview window: {e}"))?;
    #[cfg(windows)]
    crate::win_shell::attach_webview_keyboard_focus(&window);
    let _ = window;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn window_label_is_stable() {
        assert_eq!(super::HTML_PREVIEW_WINDOW_LABEL, "html-preview");
    }
}

/* ------------------------------------------------------------------ */
/* bbpreview://: the page's folder served for real                    */
/* ------------------------------------------------------------------ */
//
// The preview iframe loads http://bbpreview.localhost/<token>/<path> (Windows)
// or bbpreview://localhost/<token>/<path>. Relative links, scripts, ES
// modules, fetch, images, fonts and other pages resolve exactly as on a web
// server, and this origin is not bound by the app's CSP. Only folders the
// editor registered are served, paths cannot climb out of them, and unsaved
// editor text is served in place of the file on disk.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

struct ServedRoot {
    root: PathBuf,
    served: HashSet<PathBuf>,
}

#[derive(Default)]
struct PreviewServer {
    roots: HashMap<String, ServedRoot>,
    overrides: HashMap<String, String>,
    override_version: u64,
}

fn server() -> &'static Mutex<PreviewServer> {
    static S: OnceLock<Mutex<PreviewServer>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(PreviewServer::default()))
}

fn key_of(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn token_for(root: &Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key_of(root).hash(&mut h);
    format!("{:012x}", h.finish() & 0xffff_ffff_ffff)
}

/// Register a workspace folder for the preview; returns its URL token.
#[tauri::command]
pub fn html_preview_register(root: String) -> Result<String, String> {
    let root = PathBuf::from(root.trim());
    if !root.is_dir() {
        return Err(format!("{} is not a folder", root.display()));
    }
    let token = token_for(&root);
    let mut s = server().lock().unwrap_or_else(|e| e.into_inner());
    s.roots.entry(token.clone()).or_insert(ServedRoot {
        root,
        served: HashSet::new(),
    });
    Ok(token)
}

/// Serve unsaved editor text for a file (None clears it, back to the disk copy).
#[tauri::command]
pub fn html_preview_override(path: String, text: Option<String>) {
    let key = key_of(Path::new(path.trim()));
    let mut s = server().lock().unwrap_or_else(|e| e.into_inner());
    let changed = match text {
        Some(t) => s.overrides.insert(key, t.clone()).as_deref() != Some(t.as_str()),
        None => s.overrides.remove(&key).is_some(),
    };
    if changed {
        s.override_version += 1;
    }
}

/// A stamp that changes when any file the page loaded changes on disk, or unsaved text changes.
#[tauri::command]
pub fn html_preview_poll(token: String) -> String {
    let s = server().lock().unwrap_or_else(|e| e.into_inner());
    let Some(r) = s.roots.get(&token) else {
        return String::new();
    };
    let mut newest = 0u128;
    for p in &r.served {
        if let Ok(m) = std::fs::metadata(p).and_then(|m| m.modified()) {
            if let Ok(d) = m.duration_since(std::time::UNIX_EPOCH) {
                newest = newest.max(d.as_millis());
            }
        }
    }
    format!("{}-{}-{}", s.override_version, newest, r.served.len())
}

pub(crate) fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn respond(status: u16, mime: &str, body: Vec<u8>) -> tauri::http::Response<Vec<u8>> {
    tauri::http::Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("Cache-Control", "no-store")
        .header("Access-Control-Allow-Origin", "*")
        .body(body)
        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}

/// Resolve /<token>/<path> to a file inside the registered folder (None if it escapes or is unknown).
fn resolve(uri_path: &str) -> Option<(String, PathBuf)> {
    let mut parts = uri_path.trim_start_matches('/').split('/');
    let token = parts.next()?.to_string();
    let root = server()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .roots
        .get(&token)?
        .root
        .clone();
    let mut p = root.clone();
    let mut depth = 0usize;
    for seg in parts {
        let seg = percent_decode(seg);
        match seg.as_str() {
            "" | "." => {}
            ".." => {
                if depth == 0 {
                    return None;
                }
                p.pop();
                depth -= 1;
            }
            s if s.contains('\\') || s.contains(':') => return None,
            s => {
                p.push(s);
                depth += 1;
            }
        }
    }
    if p.is_dir() {
        p.push("index.html");
    }
    Some((token, p))
}

fn serve(request: &tauri::http::Request<Vec<u8>>) -> tauri::http::Response<Vec<u8>> {
    let Some((token, path)) = resolve(request.uri().path()) else {
        return respond(
            404,
            "text/plain; charset=utf-8",
            b"Not in a previewed folder".to_vec(),
        );
    };
    let key = key_of(&path);
    let body = {
        let s = server().lock().unwrap_or_else(|e| e.into_inner());
        s.overrides.get(&key).map(|t| t.as_bytes().to_vec())
    };
    let body = match body {
        Some(b) => b,
        None => match std::fs::read(&path) {
            Ok(b) => b,
            Err(_) => {
                return respond(
                    404,
                    "text/plain; charset=utf-8",
                    format!("Not found: {}", path.display()).into_bytes(),
                )
            }
        },
    };
    if let Some(r) = server()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .roots
        .get_mut(&token)
    {
        r.served.insert(path.clone());
    }
    let mime = crate::neuro_fs::mime_for(&path);
    let mime = if mime.starts_with("text/")
        || mime.ends_with("json")
        || mime.ends_with("xml")
        || mime.ends_with("javascript")
    {
        format!("{mime}; charset=utf-8")
    } else {
        mime.to_string()
    };
    respond(200, &mime, body)
}

/// Protocol entry point (lib.rs registers "bbpreview").
pub fn dispatch(request: tauri::http::Request<Vec<u8>>, responder: tauri::UriSchemeResponder) {
    std::thread::spawn(move || responder.respond(serve(&request)));
}

#[cfg(test)]
mod server_tests {
    #[test]
    fn decodes_percent_escapes() {
        assert_eq!(super::percent_decode("my%20page.html"), "my page.html");
        assert_eq!(super::percent_decode("a%2Fb"), "a/b");
    }
}
