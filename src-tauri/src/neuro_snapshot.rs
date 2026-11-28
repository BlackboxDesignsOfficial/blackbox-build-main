//! neuro_snapshot (a neuro MCP tool): render a workspace page the way the app's
//! HTML5 live preview does (Chromium: Microsoft Edge, the engine of WebView2,
//! or Chrome) and return a PNG. The folder is served over a temporary local
//! web server, so relative CSS / JS / modules / fetch / images all load.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

fn browser() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("BLACKBOX_BROWSER") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    [
        "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
        "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
        "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
        "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/usr/bin/microsoft-edge",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
}

fn serve_one(mut stream: TcpStream, root: &Path) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = [0u8; 8192];
    let n = stream.read(&mut buf).unwrap_or(0);
    let req = String::from_utf8_lossy(&buf[..n]);
    let target = req
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .split(['?', '#'])
        .next()
        .unwrap_or("/");
    let mut path = root.to_path_buf();
    let mut depth = 0usize;
    let mut ok = true;
    for seg in target.split('/') {
        let seg = crate::html_preview_window::percent_decode(seg);
        match seg.as_str() {
            "" | "." => {}
            ".." if depth > 0 => {
                path.pop();
                depth -= 1;
            }
            ".." => ok = false,
            s if s.contains('\\') || s.contains(':') => ok = false,
            s => {
                path.push(s);
                depth += 1;
            }
        }
    }
    if path.is_dir() {
        path.push("index.html");
    }
    let (status, mime, body) = match (ok, std::fs::read(&path)) {
        (true, Ok(b)) => ("200 OK", crate::neuro_fs::mime_for(&path), b),
        _ => ("404 Not Found", "text/plain", b"not found".to_vec()),
    };
    let head = format!("HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len());
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
}

fn serve(root: PathBuf, stop: Arc<AtomicBool>) -> std::io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    listener.set_nonblocking(true)?;
    std::thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let root = root.clone();
                    std::thread::spawn(move || serve_one(stream, &root));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    });
    Ok(port)
}

fn fail(text: String) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}

/// The MCP tool result: the page as an image, plus where the PNG was saved.
pub fn call(args: &Value, cwd: Option<&Path>) -> Value {
    let Some(root) = cwd.map(Path::to_path_buf) else {
        return fail("no workspace folder".into());
    };
    let rel = args
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("index.html")
        .trim()
        .trim_start_matches(['/', '\\'])
        .to_string();
    let file = root.join(&rel);
    if !file.is_file() {
        return fail(format!("{rel} was not found in the workspace"));
    }
    let width = args
        .get("width")
        .and_then(Value::as_u64)
        .unwrap_or(1280)
        .clamp(200, 3840);
    let height = args
        .get("height")
        .and_then(Value::as_u64)
        .unwrap_or(800)
        .clamp(200, 4000);
    let Some(exe) = browser() else {
        return fail(
            "no Chromium browser found (Microsoft Edge or Chrome); set BLACKBOX_BROWSER".into(),
        );
    };
    let stop = Arc::new(AtomicBool::new(false));
    let port = match serve(root.clone(), stop.clone()) {
        Ok(p) => p,
        Err(e) => return fail(format!("could not start the preview server: {e}")),
    };
    let url_path = rel
        .replace('\\', "/")
        .split('/')
        .map(|s| s.replace(' ', "%20"))
        .collect::<Vec<_>>()
        .join("/");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let out = std::env::temp_dir().join(format!("blackbox-snapshot-{stamp}.png"));
    let profile = std::env::temp_dir().join(format!("blackbox-snapshot-profile-{stamp}"));
    let mut cmd = std::process::Command::new(&exe);
    cmd.args([
        "--headless=new",
        "--disable-gpu",
        "--hide-scrollbars",
        "--no-first-run",
        "--no-default-browser-check",
        "--virtual-time-budget=4000",
    ])
    .arg(format!("--window-size={width},{height}"))
    .arg(format!("--screenshot={}", out.display()))
    .arg(format!("--user-data-dir={}", profile.display()))
    .arg(format!("http://127.0.0.1:{port}/{url_path}"))
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let result = match cmd.spawn() {
        Ok(mut child) => {
            let started = Instant::now();
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break Ok(()),
                    Ok(None) if started.elapsed() > Duration::from_secs(45) => {
                        let _ = child.kill();
                        break Err("the browser did not finish within 45 s".to_string());
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                    Err(e) => break Err(e.to_string()),
                }
            }
        }
        Err(e) => Err(format!("could not start {}: {e}", exe.display())),
    };
    stop.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(&profile);
    if let Err(e) = result {
        return fail(e);
    }
    match std::fs::read(&out) {
        Ok(png) if !png.is_empty() => json!({
            "content": [
                { "type": "image", "data": crate::neuro_fs::base64_encode(&png), "mimeType": "image/png" },
                { "type": "text", "text": format!("Snapshot of {rel} at {width}x{height}, rendered like the app's HTML5 live preview. Saved to {}.", out.display()) },
            ],
            "isError": false,
        }),
        _ => fail(format!("the browser produced no screenshot for {rel}")),
    }
}
