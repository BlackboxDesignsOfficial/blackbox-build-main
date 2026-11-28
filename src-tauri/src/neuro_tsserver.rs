//! Real type diagnostics from the project's own TypeScript (guide §10): a small
//! tsserver client. Lexical checks can say a file balances; only the compiler
//! can say it type-checks.
//!
//! The server is found by walking up from the file to node_modules/typescript,
//! started once per installation with `node tsserver.js`, and kept alive.
//! Requests go in as JSON lines; responses come back Content-Length framed and
//! are read on a background thread. Windows: no console window flashes.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::neuro_checks::TypeDiag;

const FIRST_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(45);

struct Session {
    child: Child,
    stdin: ChildStdin,
    frames: Receiver<Value>,
    seq: u64,
    warmed: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

static SESSIONS: Mutex<Option<HashMap<PathBuf, Session>>> = Mutex::new(None);

/// tsserver.js for the file's project, walking up at most 10 folders.
pub fn find_tsserver(file: &Path) -> Option<PathBuf> {
    let mut dir = file.parent()?.to_path_buf();
    for _ in 0..10 {
        let candidate = dir
            .join("node_modules")
            .join("typescript")
            .join("lib")
            .join("tsserver.js");
        if candidate.is_file() {
            return Some(candidate);
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

fn spawn(tsserver: &Path) -> Result<Session, String> {
    let mut cmd = Command::new("node");
    cmd.arg(tsserver)
        .arg("--disableAutomaticTypingAcquisition")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| {
        format!("could not start Node.js for the type checker ({e}); is node on PATH?")
    })?;
    let stdin = child.stdin.take().ok_or("tsserver stdin unavailable")?;
    let stdout = child.stdout.take().ok_or("tsserver stdout unavailable")?;
    let (tx, rx) = channel::<Value>();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            // Header lines until a blank line.
            let mut length: Option<usize> = None;
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    if length.is_some() {
                        break;
                    }
                    continue;
                }
                if let Some(v) = trimmed.strip_prefix("Content-Length:") {
                    length = v.trim().parse().ok();
                }
            }
            let Some(n) = length else { continue };
            let mut body = vec![0u8; n];
            if reader.read_exact(&mut body).is_err() {
                return;
            }
            if let Ok(value) = serde_json::from_slice::<Value>(&body) {
                if tx.send(value).is_err() {
                    return;
                }
            }
        }
    });
    Ok(Session {
        child,
        stdin,
        frames: rx,
        seq: 0,
        warmed: false,
    })
}

impl Session {
    fn send(&mut self, command: &str, arguments: Value) -> Result<u64, String> {
        self.seq += 1;
        let payload = json!({ "seq": self.seq, "type": "request", "command": command, "arguments": arguments });
        writeln!(self.stdin, "{payload}").map_err(|e| format!("type checker went away: {e}"))?;
        self.stdin
            .flush()
            .map_err(|e| format!("type checker went away: {e}"))?;
        Ok(self.seq)
    }

    fn request(&mut self, command: &str, arguments: Value) -> Result<Value, String> {
        let seq = self.send(command, arguments)?;
        let budget = if self.warmed {
            REQUEST_TIMEOUT
        } else {
            FIRST_REQUEST_TIMEOUT
        };
        let deadline = Instant::now() + budget;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(format!(
                    "type checker did not answer within {}s",
                    budget.as_secs()
                ));
            }
            match self.frames.recv_timeout(left) {
                Ok(frame) => {
                    if frame.get("type").and_then(Value::as_str) == Some("response")
                        && frame.get("request_seq").and_then(Value::as_u64) == Some(seq)
                    {
                        self.warmed = true;
                        if frame.get("success").and_then(Value::as_bool) == Some(false) {
                            return Err(frame
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("request failed")
                                .to_string());
                        }
                        return Ok(frame.get("body").cloned().unwrap_or(Value::Null));
                    }
                }
                Err(_) => return Err("type checker stopped answering".into()),
            }
        }
    }
}

fn to_diags(body: &Value) -> Vec<TypeDiag> {
    body.as_array()
        .map(|list| {
            list.iter()
                .map(|d| TypeDiag {
                    line: d
                        .pointer("/start/line")
                        .and_then(Value::as_u64)
                        .unwrap_or(1) as usize,
                    col: d
                        .pointer("/start/offset")
                        .and_then(Value::as_u64)
                        .unwrap_or(1) as usize,
                    code: d.get("code").and_then(Value::as_i64),
                    category: d
                        .get("category")
                        .and_then(Value::as_str)
                        .unwrap_or("error")
                        .to_string(),
                    message: d
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn is_ts_like(file: &Path) -> bool {
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs"
    )
}

/// Run `f` against the tsserver of the TypeScript installation that owns
/// `file` (started on demand, kept alive). `f` gets the file's tsserver name.
fn with_session<R>(
    file: &Path,
    f: impl FnOnce(&mut Session, &str) -> Result<R, String>,
) -> Result<R, String> {
    if !is_ts_like(file) {
        return Err("not a TypeScript/JavaScript file".into());
    }
    let tsserver = find_tsserver(file).ok_or("no node_modules/typescript found above this file")?;
    let name = file.to_string_lossy().replace('\\', "/");
    let mut guard = SESSIONS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    let alive = map
        .get_mut(&tsserver)
        .is_some_and(|s| matches!(s.child.try_wait(), Ok(None)));
    if !alive {
        map.remove(&tsserver);
        map.insert(tsserver.clone(), spawn(&tsserver)?);
    }
    let session = map.get_mut(&tsserver).ok_or("type checker unavailable")?;
    f(session, &name)
}

/// Re-open so the server sees exactly `content` (or the current disk state).
fn reopen(session: &mut Session, name: &str, content: Option<&str>) -> Result<(), String> {
    let mut open = json!({ "file": name });
    if let Some(text) = content {
        open["fileContent"] = json!(text);
    }
    let _ = session.send("close", json!({ "file": name }));
    session.send("open", open)?;
    Ok(())
}

/// Syntactic + semantic diagnostics for one .ts/.tsx/.js file, using `content`
/// when given (check a change before it is written) or the file on disk.
pub fn diagnostics(file: &Path, content: Option<&str>) -> Result<Vec<TypeDiag>, String> {
    with_session(file, |session, name| {
        reopen(session, name, content)?;
        let mut out =
            to_diags(&session.request("syntacticDiagnosticsSync", json!({ "file": name }))?);
        out.extend(to_diags(
            &session.request("semanticDiagnosticsSync", json!({ "file": name }))?,
        ));
        out.sort_by(|a, b| a.line.cmp(&b.line).then(a.col.cmp(&b.col)));
        Ok(out)
    })
}

/// One reference or rename location. Lines are 1-based; `offset` /
/// `end_offset` are tsserver's 1-based UTF-16 columns.
#[derive(Clone, Debug, Default)]
pub struct TsLocation {
    pub file: String,
    pub line: usize,
    pub offset: usize,
    pub end_line: usize,
    pub end_offset: usize,
    pub line_text: String,
    pub is_definition: bool,
    pub is_write: bool,
    /// Rename only: text that goes before / after the new name (shorthand
    /// properties and import/export specifiers keep their meaning).
    pub prefix: String,
    pub suffix: String,
}

fn location(v: &Value, file: &str) -> TsLocation {
    let n = |p: &str| v.pointer(p).and_then(Value::as_u64).unwrap_or(1) as usize;
    TsLocation {
        file: v
            .get("file")
            .and_then(Value::as_str)
            .unwrap_or(file)
            .to_string(),
        line: n("/start/line"),
        offset: n("/start/offset"),
        end_line: n("/end/line"),
        end_offset: n("/end/offset"),
        line_text: v
            .get("lineText")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        is_definition: v
            .get("isDefinition")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        is_write: v
            .get("isWriteAccess")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        prefix: v
            .get("prefixText")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        suffix: v
            .get("suffixText")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    }
}

/// Every reference to the symbol at `line`:`offset` of `file`, across the
/// file's TypeScript project (the language service's find-all-references).
pub fn references(
    file: &Path,
    line: usize,
    offset: usize,
) -> Result<(String, Vec<TsLocation>), String> {
    with_session(file, |session, name| {
        reopen(session, name, None)?;
        let body = session.request(
            "references",
            json!({ "file": name, "line": line, "offset": offset }),
        )?;
        let symbol = body
            .get("symbolDisplayString")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let refs = body
            .get("refs")
            .and_then(Value::as_array)
            .map(|list| list.iter().map(|r| location(r, name)).collect())
            .unwrap_or_default();
        Ok((symbol, refs))
    })
}

/// What a rename of the symbol at `line`:`offset` would change.
#[derive(Clone, Debug, Default)]
pub struct TsRename {
    pub can_rename: bool,
    pub error: Option<String>,
    pub locations: Vec<TsLocation>,
}

pub fn rename_locations(file: &Path, line: usize, offset: usize) -> Result<TsRename, String> {
    with_session(file, |session, name| {
        // Shorthand properties and import specifiers come back with prefix /
        // suffix text, the way VS Code renames them.
        let _ = session.request(
            "configure",
            json!({ "preferences": { "providePrefixAndSuffixTextForRename": true, "allowRenameOfImportPath": false } }),
        );
        reopen(session, name, None)?;
        let body = session.request(
            "rename",
            json!({ "file": name, "line": line, "offset": offset, "findInStrings": false, "findInComments": false }),
        )?;
        let info = body.get("info").cloned().unwrap_or(Value::Null);
        let mut out = TsRename {
            can_rename: info
                .get("canRename")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            error: info
                .get("localizedErrorMessage")
                .and_then(Value::as_str)
                .map(str::to_string),
            locations: Vec::new(),
        };
        for group in body
            .get("locs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let file = group
                .get("file")
                .and_then(Value::as_str)
                .unwrap_or(name)
                .to_string();
            for loc in group
                .get("locs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let mut l = location(loc, &file);
                l.file = file.clone();
                out.locations.push(l);
            }
        }
        Ok(out)
    })
}

/// Byte index in `line` of tsserver's 1-based UTF-16 `offset`.
pub fn utf16_offset_to_byte(line: &str, offset: usize) -> usize {
    let want = offset.saturating_sub(1);
    let mut units = 0usize;
    for (i, c) in line.char_indices() {
        if units >= want {
            return i;
        }
        units += c.len_utf16();
    }
    line.len()
}

/// tsserver's 1-based UTF-16 offset of byte index `byte` in `line`.
pub fn byte_to_utf16_offset(line: &str, byte: usize) -> usize {
    line[..byte.min(line.len())].encode_utf16().count() + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_round_trip() {
        let line = "const é𝒳 = fooBar();";
        let byte = line.find("fooBar").unwrap();
        let off = byte_to_utf16_offset(line, byte);
        assert_eq!(off, 13); // "const " 6 + é 1 + 𝒳 2 + " = " 3 → 12 units before, 1-based 13
        assert_eq!(utf16_offset_to_byte(line, off), byte);
    }
}
