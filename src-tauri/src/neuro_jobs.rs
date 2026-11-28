//! `neuro_job`: shell commands the Coding Agent starts, checks on and stops,
//! modelled on VS Code's agent terminal tools (`run_in_terminal` sync/async
//! modes, `get_terminal_output` deltas, `send_to_terminal`, `kill_terminal`)
//! and its output monitor.
//!
//! - **sync** (default): waits for the command (up to `timeout_s`, default
//!   10 min). A command that needs input, or outlives the timeout, keeps
//!   running as a job and the result says so.
//! - **background**: for servers, watchers and long builds. Returns once the
//!   command has settled (a URL printed, `wait_for` matched, a prompt, quiet
//!   output, exit, or `wait_s`) with a job id to check later.
//!
//! Output is cleaned and compressed for the model (`neuro_output`) and run
//! through problem matchers (`neuro_matchers`); problems feed the workspace
//! Problems view, the next VERIFY note and memory (`neuro_problems`). The full
//! output is always on disk (`{app data}/jobs/<workspace>/<id>.log`).
//!
//! Jobs live in the `--neuro-mcp` server process of one CLI session and end
//! with it: stopped (process tree) when the server exits, and on Windows the
//! server sits in a kill-on-close job object, so they end even when the
//! server itself is killed.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::neuro_matchers::{self, Matcher, Problem};
use crate::neuro_output;

/// Text kept in memory per job (the log file keeps everything).
const MAX_BUFFER: usize = 4 * 1024 * 1024;
/// Log files stop growing here.
const MAX_LOG: u64 = 64 * 1024 * 1024;
const DEFAULT_SYNC_TIMEOUT_S: u64 = 600;
const MAX_SYNC_TIMEOUT_S: u64 = 3600;
const DEFAULT_BG_WAIT_S: u64 = 15;
const MAX_WAIT_S: u64 = 120;
const DEFAULT_MAX_CHARS: usize = 6000;
const MAX_JOBS_KEPT: usize = 40;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Default)]
struct Output {
    /// Retained tail of the output (UTF-8).
    text: String,
    /// Bytes dropped from the front of `text` (so offsets stay absolute).
    dropped: usize,
    last_output: Option<Instant>,
}

impl Output {
    fn total(&self) -> usize {
        self.dropped + self.text.len()
    }

    fn push(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.text.push_str(s);
        self.last_output = Some(Instant::now());
        if self.text.len() > MAX_BUFFER {
            let mut cut = self.text.len() - MAX_BUFFER / 2;
            while !self.text.is_char_boundary(cut) {
                cut += 1;
            }
            self.text.drain(..cut);
            self.dropped += cut;
        }
    }

    /// Text from absolute offset `from` (clamped to what is retained).
    fn since(&self, from: usize) -> (&str, bool) {
        if from >= self.total() {
            return ("", false);
        }
        let truncated = from < self.dropped;
        let mut rel = from.saturating_sub(self.dropped);
        while rel < self.text.len() && !self.text.is_char_boundary(rel) {
            rel += 1;
        }
        (&self.text[rel..], truncated)
    }
}

#[derive(Default)]
struct State {
    out: Output,
    exit: Option<i32>,
    ended_ms: Option<u64>,
    killed: bool,
    /// What the model has been shown (absolute offset).
    read_pos: usize,
    problems: Vec<Problem>,
}

pub struct Job {
    pub id: String,
    pub command: String,
    pub label: String,
    pub cwd: PathBuf,
    pub root: PathBuf,
    pub pid: u32,
    pub started_ms: u64,
    pub log: PathBuf,
    /// Task that started it (`neuro_task`), for problem bookkeeping.
    pub task: Option<String>,
    pub matchers: Vec<Matcher>,
    started: Instant,
    state: Mutex<State>,
    stdin: Mutex<Option<ChildStdin>>,
}

impl Job {
    pub fn running(&self) -> bool {
        self.state.lock().map(|s| s.exit.is_none()).unwrap_or(false)
    }

    pub fn exit_code(&self) -> Option<i32> {
        self.state.lock().ok().and_then(|s| s.exit)
    }

    pub fn was_stopped(&self) -> bool {
        self.state.lock().map(|s| s.killed).unwrap_or(false)
    }

    pub fn elapsed_label(&self) -> String {
        let ms = match self.state.lock().ok().and_then(|s| s.ended_ms) {
            Some(end) => end.saturating_sub(self.started_ms),
            None => self.started.elapsed().as_millis() as u64,
        };
        if ms < 60_000 {
            format!("{:.1}s", ms as f64 / 1000.0)
        } else {
            format!("{}m{:02}s", ms / 60_000, (ms % 60_000) / 1000)
        }
    }

    pub fn status_label(&self) -> String {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match (s.exit, s.killed) {
            (_, true) => "stopped".into(),
            (Some(code), _) => format!("exited {code}"),
            (None, _) => "running".into(),
        }
    }

    pub fn problems(&self) -> Vec<Problem> {
        self.state
            .lock()
            .map(|s| s.problems.clone())
            .unwrap_or_default()
    }

    /// Full output so far (log file when it outgrew memory).
    pub fn full_output(&self) -> String {
        let (dropped, text) = {
            let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            (s.out.dropped, s.out.text.clone())
        };
        if dropped == 0 {
            return text;
        }
        std::fs::read(&self.log)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or(text)
    }
}

fn jobs() -> &'static Mutex<VecDeque<Arc<Job>>> {
    static JOBS: OnceLock<Mutex<VecDeque<Arc<Job>>>> = OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn next_id() -> String {
    static SEQ: OnceLock<Mutex<u32>> = OnceLock::new();
    let mut n = SEQ
        .get_or_init(|| Mutex::new(0))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    *n += 1;
    // short, readable, unique across sessions: j<seq>-<pid hex>
    format!("j{}-{:x}", *n, std::process::id() & 0xffff)
}

pub fn find(id: &str) -> Option<Arc<Job>> {
    let id = id.trim();
    jobs()
        .lock()
        .ok()?
        .iter()
        .find(|j| j.id.eq_ignore_ascii_case(id))
        .cloned()
}

/// Folder for one workspace's job logs.
pub fn workspace_dir(root: &Path) -> PathBuf {
    let key = root
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let name: String = crate::neuro_memory::project_key(&key)
        .unwrap_or_else(|| "workspace".into())
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    crate::paths::app_data_root()
        .join("jobs")
        .join(format!("{name}-{:08x}", h as u32))
}

/* ------------------------------------------------------------------ */
/* Containment (Windows)                                               */
/* ------------------------------------------------------------------ */

/// Put this process (the session's `--neuro-mcp` server) in a job object that
/// kills everything in it when its last handle closes. Children inherit the
/// job, so jobs and type checkers never outlive the session, even when the
/// server is killed instead of shutting down. Best effort; no-op elsewhere.
pub fn contain_children() {
    #[cfg(windows)]
    win_job::contain();
}

#[cfg(windows)]
mod win_job {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Default)]
    struct BasicLimit {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operations: u64,
        write_operations: u64,
        other_operations: u64,
        read_bytes: u64,
        write_bytes: u64,
        other_bytes: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimit {
        basic: BasicLimit,
        io: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(
            job: *mut c_void,
            class: i32,
            info: *const c_void,
            len: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: i32 = 9;

    pub fn contain() {
        // SAFETY: plain Win32 calls with a zeroed, correctly sized limit struct;
        // the job handle is intentionally kept open for the process lifetime.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return;
            }
            let info = ExtendedLimit {
                basic: BasicLimit {
                    limit_flags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                    ..BasicLimit::default()
                },
                ..ExtendedLimit::default()
            };
            let set = SetInformationJobObject(
                job,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                &info as *const ExtendedLimit as *const c_void,
                std::mem::size_of::<ExtendedLimit>() as u32,
            );
            if set == 0 || AssignProcessToJobObject(job, GetCurrentProcess()) == 0 {
                CloseHandle(job);
                tracing::info!(target: "blackbox_build::neuro_jobs", "job containment unavailable; jobs are stopped on clean exit only");
            }
        }
    }
}

/* ------------------------------------------------------------------ */
/* Spawning                                                            */
/* ------------------------------------------------------------------ */

fn which(name: &str) -> Option<PathBuf> {
    which::which(name).ok()
}

/// Link of a `&&` / `||` chain: how a part runs after the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chain {
    First,
    And,
    Or,
}

/// Split a command line at top-level `&&` / `||` (outside quotes, brackets
/// and here-strings). None when it has no chain.
#[cfg_attr(not(windows), allow(dead_code))]
fn split_chain(command: &str) -> Option<Vec<(Chain, String)>> {
    if command.contains("@'") || command.contains("@\"") {
        return None;
    }
    let chars: Vec<char> = command.chars().collect();
    let mut parts = Vec::new();
    let mut link = Chain::First;
    let mut cur = String::new();
    let (mut single, mut double) = (false, false);
    let mut depth: i32 = 0;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if single {
            // `''` inside single quotes closes and reopens: still balanced.
            single = c != '\'';
            cur.push(c);
            i += 1;
            continue;
        }
        if c == '`' {
            cur.push(c);
            if let Some(&next) = chars.get(i + 1) {
                cur.push(next);
            }
            i += 2;
            continue;
        }
        if double {
            double = c != '"';
            cur.push(c);
            i += 1;
            continue;
        }
        match c {
            '\'' => single = true,
            '"' => double = true,
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => depth -= 1,
            '&' | '|' if depth == 0 && chars.get(i + 1) == Some(&c) => {
                let part = cur.trim().to_string();
                if part.is_empty() {
                    return None;
                }
                parts.push((link, part));
                cur.clear();
                link = if c == '&' { Chain::And } else { Chain::Or };
                i += 2;
                continue;
            }
            _ => {}
        }
        cur.push(c);
        i += 1;
    }
    let part = cur.trim().to_string();
    if parts.is_empty() || part.is_empty() {
        return None;
    }
    parts.push((link, part));
    Some(parts)
}

/// The script PowerShell runs: UTF-8 output, the command, then an exit code
/// that reflects native exit codes and cmdlet failures. Windows PowerShell 5
/// has no `&&` / `||`, so for it a chain becomes `if` blocks with the same
/// meaning (`a && b || c` is `(a && b) || c`, as in bash).
#[cfg_attr(not(windows), allow(dead_code))]
fn powershell_script(command: &str, legacy: bool) -> String {
    let mut s = String::from(
        "$ProgressPreference='SilentlyContinue'\n\
         $bbUtf8=New-Object System.Text.UTF8Encoding $false\n\
         try { [Console]::OutputEncoding=$bbUtf8 } catch {}\n\
         $OutputEncoding=$bbUtf8\n\
         $global:LASTEXITCODE=$null\n",
    );
    match split_chain(command) {
        Some(parts) if legacy => {
            for (link, part) in parts {
                match link {
                    Chain::First => s.push_str(&format!("{part}\n$bbChain=$?\n")),
                    Chain::And => {
                        s.push_str(&format!("if ($bbChain) {{\n{part}\n$bbChain=$?\n}}\n"))
                    }
                    Chain::Or => {
                        s.push_str(&format!("if (-not $bbChain) {{\n{part}\n$bbChain=$?\n}}\n"))
                    }
                }
            }
            s.push_str(
                "if ($bbChain) { exit 0 }\n\
                 if ($null -ne $global:LASTEXITCODE -and $global:LASTEXITCODE -ne 0) { exit $global:LASTEXITCODE }\n\
                 exit 1\n",
            );
        }
        // PowerShell 7 runs the chain itself. Its result is the last pipeline's
        // $? (a cmdlet that recovers, as in "|| echo ok", leaves the failed
        // native exit code behind in $LASTEXITCODE), so success is checked first.
        Some(_) => {
            s.push_str(command);
            s.push_str(
                "\n$bbOk=$?\n\
                 if ($bbOk) { exit 0 }\n\
                 if ($null -ne $global:LASTEXITCODE -and $global:LASTEXITCODE -ne 0) { exit $global:LASTEXITCODE }\n\
                 exit 1\n",
            );
        }
        None => {
            s.push_str(command);
            s.push_str(
                "\n$bbOk=$?\n\
                 if ($null -ne $global:LASTEXITCODE -and $global:LASTEXITCODE -ne 0) { exit $global:LASTEXITCODE } elseif (-not $bbOk) { exit 1 }\n",
            );
        }
    }
    s
}

/// The program + args that run `command` through a shell.
fn shell_command(command: &str, shell: Option<&str>) -> (Command, String) {
    let pick = shell
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        match pick.as_deref() {
            Some("cmd") => {
                // /S with outer quotes: cmd runs the text between them as is.
                let mut c = Command::new("cmd");
                c.args(["/D", "/S", "/C"]).raw_arg(format!("\"{command}\""));
                return (c, "cmd".into());
            }
            Some("bash") | Some("sh") if which("bash").is_some() => {
                let mut c = Command::new("bash");
                c.args(["-lc", command]);
                return (c, "bash".into());
            }
            _ => {}
        }
        let pwsh = pick.as_deref() != Some("powershell") && which("pwsh").is_some();
        let (exe, label) = if pwsh {
            ("pwsh", "pwsh")
        } else {
            ("powershell", "powershell")
        };
        // -Command, not -EncodedCommand: with an encoded command and redirected
        // stderr, Windows PowerShell writes its errors as CLIXML.
        let mut c = Command::new(exe);
        c.args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
        ])
        .arg(powershell_script(command, !pwsh));
        (c, label.into())
    }
    #[cfg(not(windows))]
    {
        let (exe, label) = match pick.as_deref() {
            Some("sh") => ("sh", "sh"),
            Some("zsh") if which("zsh").is_some() => ("zsh", "zsh"),
            _ if which("bash").is_some() => ("bash", "bash"),
            _ => ("sh", "sh"),
        };
        let mut c = Command::new(exe);
        c.args([if exe == "sh" { "-c" } else { "-lc" }, command]);
        (c, label.into())
    }
}

/// Decode a byte stream that may split UTF-8 sequences across reads.
fn decode_chunk(carry: &mut Vec<u8>, chunk: &[u8]) -> String {
    carry.extend_from_slice(chunk);
    match std::str::from_utf8(carry) {
        Ok(s) => {
            let out = s.to_string();
            carry.clear();
            out
        }
        Err(e) => {
            let valid = e.valid_up_to();
            // an incomplete sequence at the end waits for the next read
            let keep_tail = e.error_len().is_none() && carry.len() - valid < 4;
            let upto = if keep_tail { valid } else { carry.len() };
            let out = String::from_utf8_lossy(&carry[..upto]).into_owned();
            carry.drain(..upto);
            out
        }
    }
}

fn pump(
    mut reader: impl Read + Send + 'static,
    job: Arc<Job>,
    log: Arc<Mutex<Option<std::fs::File>>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut carry = Vec::new();
        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            if let Ok(mut file) = log.lock() {
                if let Some(f) = file.as_mut() {
                    let over = f.metadata().map(|m| m.len() > MAX_LOG).unwrap_or(false);
                    if over {
                        let _ = f.write_all(b"\n[log capped]\n");
                        *file = None;
                    } else {
                        let _ = f.write_all(&buf[..n]);
                    }
                }
            }
            let text = decode_chunk(&mut carry, &buf[..n]);
            if let Ok(mut s) = job.state.lock() {
                s.out.push(&text);
            }
        }
        if !carry.is_empty() {
            let text = String::from_utf8_lossy(&carry).into_owned();
            if let Ok(mut s) = job.state.lock() {
                s.out.push(&text);
            }
        }
    })
}

/// What to run, where, and how its output is read.
pub struct StartSpec {
    pub command: String,
    pub cwd: PathBuf,
    pub root: PathBuf,
    pub label: Option<String>,
    pub shell: Option<String>,
    pub env: Vec<(String, String)>,
    pub task: Option<String>,
    /// Empty: picked from the command (`neuro_matchers::matchers_for_command`).
    pub matchers: Vec<Matcher>,
}

pub fn start(spec: StartSpec) -> Result<Arc<Job>, String> {
    if spec.command.trim().is_empty() {
        return Err("command is empty".into());
    }
    if !spec.cwd.is_dir() {
        return Err(format!("{} is not a folder", spec.cwd.display()));
    }
    let (mut cmd, shell) = shell_command(&spec.command, spec.shell.as_deref());
    crate::process_util::apply_cli_env_std(&mut cmd);
    cmd.current_dir(&spec.cwd)
        .env("NO_COLOR", "1")
        .env("FORCE_COLOR", "0")
        .env("CLICOLOR", "0")
        .env("TERM", "dumb")
        .env("PYTHONUNBUFFERED", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .env("BLACKBOX_JOB", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::process_util::windows_process_group_flags());
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child: Child = cmd
        .spawn()
        .map_err(|e| format!("could not start {shell}: {e}"))?;
    let id = next_id();
    let dir = workspace_dir(&spec.root);
    let _ = std::fs::create_dir_all(&dir);
    let log = dir.join(format!("{id}.log"));
    let log_file = std::fs::File::create(&log).ok();
    let label = spec
        .label
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| short(&spec.command, 60));
    let matchers = if spec.matchers.is_empty() {
        neuro_matchers::matchers_for_command(&spec.command)
    } else {
        spec.matchers
    };
    let job = Arc::new(Job {
        id: id.clone(),
        command: spec.command,
        label,
        cwd: spec.cwd,
        root: spec.root,
        pid: child.id(),
        started_ms: now_ms(),
        log,
        task: spec.task,
        matchers,
        started: Instant::now(),
        state: Mutex::new(State::default()),
        stdin: Mutex::new(child.stdin.take()),
    });
    let log_handle = Arc::new(Mutex::new(log_file));
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        readers.push(pump(out, job.clone(), log_handle.clone()));
    }
    if let Some(err) = child.stderr.take() {
        readers.push(pump(err, job.clone(), log_handle.clone()));
    }
    {
        let job = job.clone();
        std::thread::spawn(move || {
            let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
            // Let the pipe readers drain what is left. A grandchild that keeps
            // the pipe open (a detached server) must not hold up the result.
            let deadline = Instant::now() + Duration::from_secs(2);
            for r in readers {
                while !r.is_finished() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            finish(&job, code);
        });
    }
    {
        let mut list = jobs().lock().unwrap_or_else(|e| e.into_inner());
        list.push_back(job.clone());
        while list.len() > MAX_JOBS_KEPT {
            if let Some(pos) = list.iter().position(|j| !j.running()) {
                list.remove(pos);
            } else {
                break;
            }
        }
    }
    crate::neuro_problems::note_job_index(&job, None);
    Ok(job)
}

/// The process ended: match problems, then record the run. `ended_ms` is set
/// last, so a caller that waits for it sees problems and records in place.
fn finish(job: &Arc<Job>, code: i32) {
    let ended = now_ms();
    let text = neuro_output::clean(&job.full_output());
    let problems = neuro_matchers::run(&text, &job.matchers, 200);
    {
        let mut s = job.state.lock().unwrap_or_else(|e| e.into_inner());
        s.problems = problems.clone();
        if s.exit.is_none() {
            s.exit = Some(code);
        }
    }
    if !job.was_stopped() {
        crate::neuro_problems::record_run(job, code, &problems);
    }
    crate::neuro_problems::note_job_index(job, Some(code));
    if let Ok(mut s) = job.state.lock() {
        s.ended_ms = Some(ended);
    }
}

fn short(s: &str, n: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n {
        one
    } else {
        format!("{}…", one.chars().take(n).collect::<String>())
    }
}

/// Stop a job and its whole process tree.
pub fn stop(job: &Job) -> bool {
    if !job.running() {
        return false;
    }
    if let Ok(mut s) = job.state.lock() {
        s.killed = true;
    }
    #[cfg(windows)]
    {
        crate::process_util::kill_process_tree(job.pid)
    }
    #[cfg(unix)]
    {
        let pgid = job.pid as i32;
        // SAFETY: signalling the job's own process group (it was spawned as a
        // group leader with process_group(0)).
        unsafe {
            libc::kill(-pgid, libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_millis(1500);
        while job.running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        if job.running() {
            // SAFETY: as above.
            unsafe {
                libc::kill(-pgid, libc::SIGKILL);
            }
        }
        true
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

/// Stop every job this process started (the session's server is exiting).
pub fn stop_all() {
    let list: Vec<Arc<Job>> = jobs()
        .lock()
        .map(|l| l.iter().cloned().collect())
        .unwrap_or_default();
    for job in list {
        if job.running() {
            stop(&job);
        }
    }
}

/* ------------------------------------------------------------------ */
/* Waiting and reporting                                               */
/* ------------------------------------------------------------------ */

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Settled {
    Exited,
    Prompt,
    Secret,
    Server,
    Matched,
    Quiet,
    Timeout,
    /// The client cancelled the tool call; the job keeps running.
    Cancelled,
}

struct WaitOpts<'a> {
    max: Duration,
    /// Return once output has been quiet this long (background settle).
    quiet: Option<Duration>,
    wait_for: Option<&'a regex::Regex>,
    detect_server: bool,
    /// Sync runs: a server URL followed by this much quiet means the command
    /// is serving, not finishing (a dev server started without background).
    quiet_server: Option<Duration>,
    from: usize,
}

fn wait(job: &Job, opts: WaitOpts<'_>) -> Settled {
    let deadline = Instant::now() + opts.max;
    let mut seen_output = false;
    loop {
        let (exited, tail, quiet_for, any_new) = {
            let s = job.state.lock().unwrap_or_else(|e| e.into_inner());
            let (new, _) = s.out.since(opts.from);
            let quiet_for = s
                .out
                .last_output
                .map(|t| t.elapsed())
                .unwrap_or_else(|| job.started.elapsed());
            let mut ts = new.len().saturating_sub(4000);
            while ts < new.len() && !new.is_char_boundary(ts) {
                ts += 1;
            }
            (
                s.exit.is_some(),
                new[ts..].to_string(),
                quiet_for,
                !new.is_empty(),
            )
        };
        if exited {
            return Settled::Exited;
        }
        if crate::neuro_mcp::cancelled() {
            return Settled::Cancelled;
        }
        seen_output |= any_new;
        if let Some(re) = opts.wait_for {
            if re.is_match(&neuro_output::clean(&tail)) {
                return Settled::Matched;
            }
        }
        if opts.detect_server && neuro_output::server_url(&tail).is_some() {
            return Settled::Server;
        }
        if let Some(q) = opts.quiet_server {
            if quiet_for >= q && neuro_output::server_url(&tail).is_some() {
                return Settled::Server;
            }
        }
        // A prompt: the process is alive and the output stopped at a question.
        if any_new && quiet_for >= Duration::from_millis(1200) {
            let raw_last = tail.rsplit('\n').next().unwrap_or("");
            let last = neuro_output::clean(raw_last);
            let line = if last.trim().is_empty() {
                neuro_output::last_line(&tail)
            } else {
                last
            };
            if !neuro_output::non_interactive_help(&line) {
                let confident = neuro_output::high_confidence_prompt(&line);
                if confident
                    || (quiet_for >= Duration::from_millis(2500)
                        && neuro_output::likely_prompt(&line))
                {
                    return if neuro_output::sensitive_prompt(&line) {
                        Settled::Secret
                    } else {
                        Settled::Prompt
                    };
                }
            }
        }
        if let Some(q) = opts.quiet {
            if seen_output && quiet_for >= q {
                return Settled::Quiet;
            }
        }
        if Instant::now() >= deadline {
            return Settled::Timeout;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The model-facing report: header, new output (compressed), problems, hints.
pub fn report(job: &Job, settled: Option<Settled>, from: usize, max_chars: usize) -> String {
    let (raw, truncated, total, prompt_line) = {
        let s = job.state.lock().unwrap_or_else(|e| e.into_inner());
        let (new, truncated) = s.out.since(from);
        (
            new.to_string(),
            truncated,
            s.out.total(),
            neuro_output::last_line(&s.out.text),
        )
    };
    if let Ok(mut s) = job.state.lock() {
        s.read_pos = total;
    }
    let status = job.status_label();
    let mut out = format!(
        "Job {} · {} · {} · {}\ncwd: {}\n",
        job.id,
        status,
        job.elapsed_label(),
        job.label,
        job.cwd.display()
    );
    let log = job.log.display().to_string();
    if raw.trim().is_empty() {
        out.push_str(if from == 0 {
            "(no output)\n"
        } else {
            "(no new output)\n"
        });
    } else {
        if truncated {
            out.push_str("(earlier output is only in the log)\n");
        }
        out.push_str(&neuro_output::for_model(
            &raw,
            &job.command,
            max_chars,
            Some(&log),
        ));
        out.push('\n');
    }
    let problems = if job.running() {
        Vec::new()
    } else {
        job.problems()
    };
    if !problems.is_empty() {
        let errors = problems.iter().filter(|p| p.severity == "error").count();
        out.push_str(&format!(
            "Problems: {} ({} error{})\n",
            problems.len(),
            errors,
            if errors == 1 { "" } else { "s" }
        ));
        for p in problems.iter().take(25) {
            let (_, rel) = neuro_matchers::resolve_path(&p.file, &job.cwd, &job.root);
            out.push_str(&format!(
                "  {}:{}{} {}{}: {}\n",
                rel,
                p.line,
                p.column.map(|c| format!(":{c}")).unwrap_or_default(),
                p.severity,
                p.code.as_ref().map(|c| format!(" {c}")).unwrap_or_default(),
                p.message
            ));
        }
        if problems.len() > 25 {
            out.push_str(&format!(
                "  … {} more (neuro_task action=problems)\n",
                problems.len() - 25
            ));
        }
    }
    match settled {
        Some(Settled::Prompt) => out.push_str(&format!(
            "Waiting for input: \"{}\". Answer with neuro_job action=input id={} text=…, one answer per prompt, then read the next prompt with action=output. If you do not know the answer, ask the user.\n",
            prompt_line.trim(),
            job.id
        )),
        Some(Settled::Secret) => out.push_str(&format!(
            "Waiting for a secret: \"{}\". Never send passwords or keys through this tool: stop the job (neuro_job action=stop id={}) and ask the user to run the command themselves, or use a non-interactive option.\n",
            prompt_line.trim(),
            job.id
        )),
        Some(Settled::Server) if job.running() => out.push_str(&format!(
            "Still running as job {} (it serves until stopped). Read new output with neuro_job action=output id={}; stop it with action=stop.\n",
            job.id, job.id
        )),
        Some(Settled::Timeout) | Some(Settled::Cancelled) if job.running() => out.push_str(&format!(
            "Still running as job {} (moved to the background). Check with neuro_job action=output id={} wait_s=60, or stop it with action=stop.\n",
            job.id, job.id
        )),
        _ => {}
    }
    if job.running() {
        if let Some(url) = neuro_output::server_url(&raw) {
            out.push_str(&format!("Server up: {url}\n"));
        }
    }
    out.push_str(&format!("Log: {log}\n"));
    out
}

/* ------------------------------------------------------------------ */
/* The MCP tool                                                        */
/* ------------------------------------------------------------------ */

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn u64_arg(args: &Value, key: &str) -> Option<u64> {
    args.get(key).and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
    })
}

/// `cwd` argument resolved against the workspace (absolute paths allowed).
pub fn resolve_cwd(root: &Path, cwd: Option<&str>) -> PathBuf {
    match cwd {
        Some(c) => {
            let p = PathBuf::from(c);
            if p.is_absolute() {
                p
            } else {
                root.join(c.trim_start_matches("./"))
            }
        }
        None => root.to_path_buf(),
    }
}

fn env_arg(args: &Value) -> Vec<(String, String)> {
    args.get("env")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

pub fn tool_schema() -> Value {
    json!({
        "name": "neuro_job",
        "title": "Run and manage shell jobs",
        "description": "Run a shell command in the workspace and manage it as a job (PowerShell on Windows, bash elsewhere; && and || chains work in both). action=run (default mode sync): waits for the command and returns compressed output plus file:line problems found by compiler/linter matchers; a command that needs input or outlives timeout_s keeps running as a job. mode=background: for dev servers, watchers and long builds (cargo/Tauri): returns once it settles (URL printed, wait_for regex matched, quiet output or wait_s) with a job id. action=output: new output since your last read (wait_s waits for more or for exit). action=input: answer a prompt (never secrets). action=stop: stop the job's process tree. action=list: this workspace's jobs. Jobs end with the session. Full logs stay on disk. Prefer neuro_task for the project's own build/test/lint tasks.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["run", "output", "input", "stop", "list"], "description": "Default run." },
                "command": { "type": "string", "description": "run: the command line." },
                "mode": { "type": "string", "enum": ["sync", "background"], "description": "run: sync (default) or background." },
                "cwd": { "type": "string", "description": "run: folder, relative to the workspace or absolute. Default: workspace." },
                "timeout_s": { "type": "integer", "description": "run sync: seconds before the command is moved to the background (default 600)." },
                "wait_s": { "type": "integer", "description": "background run / output: seconds to wait (default 15 / 0, max 120)." },
                "wait_for": { "type": "string", "description": "background run: regex that means 'ready' (e.g. 'compiled successfully')." },
                "label": { "type": "string", "description": "run: short description shown in lists." },
                "shell": { "type": "string", "enum": ["powershell", "pwsh", "cmd", "bash", "sh"], "description": "run: shell (default PowerShell on Windows, bash elsewhere)." },
                "env": { "type": "object", "description": "run: extra environment variables." },
                "id": { "type": "string", "description": "output / input / stop: job id from run or list." },
                "since": { "type": "string", "description": "output: 'last' (default, only new output) or 'start'." },
                "text": { "type": "string", "description": "input: the answer to send." },
                "enter": { "type": "boolean", "description": "input: press Enter after the text (default true)." },
                "all": { "type": "boolean", "description": "stop: stop every running job of this session." },
                "max_chars": { "type": "integer", "description": "Output budget in characters (default 6000, max 30000)." }
            }
        }
    })
}

pub fn call(args: &Value, root: Option<&Path>) -> Result<String, String> {
    let action = str_arg(args, "action").unwrap_or("run").to_lowercase();
    let max_chars = u64_arg(args, "max_chars")
        .map(|n| n as usize)
        .unwrap_or(DEFAULT_MAX_CHARS)
        .clamp(1000, 30_000);
    match action.as_str() {
        "run" | "start" => {
            let root = root
                .filter(|p| p.is_dir())
                .ok_or("No workspace folder is known for this session.")?;
            let command = str_arg(args, "command").ok_or("command is required")?;
            let background = str_arg(args, "mode").is_some_and(|m| {
                m.eq_ignore_ascii_case("background") || m.eq_ignore_ascii_case("async")
            });
            let spec = StartSpec {
                command: command.to_string(),
                cwd: resolve_cwd(root, str_arg(args, "cwd")),
                root: root.to_path_buf(),
                label: str_arg(args, "label").map(str::to_string),
                shell: str_arg(args, "shell").map(str::to_string),
                env: env_arg(args),
                task: None,
                matchers: Vec::new(),
            };
            let (_, text) = run_for_tool(spec, background, args, max_chars)?;
            Ok(text)
        }
        "output" | "status" => {
            let id = str_arg(args, "id").ok_or("id is required (see action=list)")?;
            let Some(job) = find(id) else {
                return crate::neuro_problems::foreign_job_output(id, root, max_chars);
            };
            let from = if str_arg(args, "since").is_some_and(|s| s.eq_ignore_ascii_case("start")) {
                0
            } else {
                job.state.lock().map(|s| s.read_pos).unwrap_or(0)
            };
            let wait_s = u64_arg(args, "wait_s").unwrap_or(0).min(MAX_WAIT_S);
            let settled = if wait_s > 0 && job.running() {
                Some(wait(
                    &job,
                    WaitOpts {
                        max: Duration::from_secs(wait_s),
                        quiet: Some(Duration::from_secs(3)),
                        wait_for: None,
                        detect_server: false,
                        quiet_server: None,
                        from,
                    },
                ))
            } else {
                None
            };
            let settled = settled.filter(|s| matches!(s, Settled::Prompt | Settled::Secret));
            Ok(report(&job, settled, from, max_chars))
        }
        "input" | "send" => {
            let id = str_arg(args, "id").ok_or("id is required")?;
            let job = find(id)
                .ok_or_else(|| format!("No job {id} in this session (see action=list)."))?;
            if !job.running() {
                return Err(format!("Job {id} is not running ({}).", job.status_label()));
            }
            let prompt = job
                .state
                .lock()
                .map(|s| neuro_output::last_line(&s.out.text))
                .unwrap_or_default();
            if neuro_output::sensitive_prompt(&prompt) {
                return Err(format!(
                    "Job {id} is asking for a secret (\"{}\"). Secrets are never sent through the model: stop the job and ask the user to run the command themselves.",
                    prompt.trim()
                ));
            }
            let text = args.get("text").and_then(Value::as_str).unwrap_or("");
            let enter = args.get("enter").and_then(Value::as_bool).unwrap_or(true);
            let from = job.state.lock().map(|s| s.out.total()).unwrap_or(0);
            {
                let mut stdin = job.stdin.lock().unwrap_or_else(|e| e.into_inner());
                let pipe = stdin.as_mut().ok_or("this job's input is closed")?;
                let mut payload = text.to_string();
                if enter {
                    payload.push_str(if cfg!(windows) { "\r\n" } else { "\n" });
                }
                pipe.write_all(payload.as_bytes())
                    .map_err(|e| format!("could not send input: {e}"))?;
                pipe.flush()
                    .map_err(|e| format!("could not send input: {e}"))?;
            }
            let settled = wait(
                &job,
                WaitOpts {
                    max: Duration::from_secs(20),
                    quiet: Some(Duration::from_millis(1500)),
                    wait_for: None,
                    detect_server: false,
                    quiet_server: None,
                    from,
                },
            );
            let settled = Some(settled).filter(|s| matches!(s, Settled::Prompt | Settled::Secret));
            Ok(report(&job, settled, from, max_chars))
        }
        "stop" | "kill" => {
            if args.get("all").and_then(Value::as_bool).unwrap_or(false) {
                stop_all();
                return Ok("Stopped every running job of this session.".into());
            }
            let id = str_arg(args, "id").ok_or("id is required")?;
            match find(id) {
                Some(job) => {
                    if !job.running() {
                        return Ok(format!("Job {id} already {}.", job.status_label()));
                    }
                    stop(&job);
                    let deadline = Instant::now() + Duration::from_secs(3);
                    while job.running() && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Ok(format!(
                        "Stopped job {id} ({}, {}).",
                        job.label,
                        job.elapsed_label()
                    ))
                }
                None => crate::neuro_problems::stop_foreign_job(id),
            }
        }
        "list" | "jobs" => Ok(list_text(root)),
        other => Err(format!(
            "Unknown action {other}. Use run, output, input, stop or list."
        )),
    }
}

fn run_wait(
    job: &Arc<Job>,
    background: bool,
    args: &Value,
    wait_for: Option<&regex::Regex>,
) -> Settled {
    if background {
        let wait_s = u64_arg(args, "wait_s")
            .unwrap_or(DEFAULT_BG_WAIT_S)
            .min(MAX_WAIT_S);
        wait(
            job,
            WaitOpts {
                max: Duration::from_secs(wait_s),
                quiet: if wait_for.is_some() {
                    None
                } else {
                    Some(Duration::from_secs(3))
                },
                wait_for,
                detect_server: wait_for.is_none(),
                quiet_server: None,
                from: 0,
            },
        )
    } else {
        let timeout = u64_arg(args, "timeout_s")
            .unwrap_or(DEFAULT_SYNC_TIMEOUT_S)
            .clamp(1, MAX_SYNC_TIMEOUT_S);
        wait(
            job,
            WaitOpts {
                max: Duration::from_secs(timeout),
                quiet: None,
                wait_for: None,
                detect_server: false,
                quiet_server: Some(Duration::from_secs(5)),
                from: 0,
            },
        )
    }
}

/// Start a command and wait the way action=run does (sync, or background
/// settle), for this tool and for others (`neuro_task`, `neuro_package`).
pub fn run_for_tool(
    spec: StartSpec,
    background: bool,
    args: &Value,
    max_chars: usize,
) -> Result<(Arc<Job>, String), String> {
    let wait_for = match str_arg(args, "wait_for") {
        Some(re) => {
            Some(regex::Regex::new(re).map_err(|e| format!("wait_for is not a valid regex: {e}"))?)
        }
        None => None,
    };
    let job = start(spec)?;
    let settled = run_wait(&job, background, args, wait_for.as_ref());
    // A finished run: give the exit thread a moment to match problems.
    if settled == Settled::Exited {
        let deadline = Instant::now() + Duration::from_secs(3);
        while job
            .state
            .lock()
            .map(|s| s.ended_ms.is_none())
            .unwrap_or(false)
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let text = report(&job, Some(settled), 0, max_chars);
    Ok((job, text))
}

/// Jobs of this session in a workspace, newest first.
pub fn jobs_in(root: &Path) -> Vec<Arc<Job>> {
    let mut list: Vec<Arc<Job>> = jobs()
        .lock()
        .map(|l| l.iter().filter(|j| j.root == root).cloned().collect())
        .unwrap_or_default();
    list.sort_by_key(|j| std::cmp::Reverse(j.started_ms));
    list
}

fn list_text(root: Option<&Path>) -> String {
    let list: Vec<Arc<Job>> = jobs()
        .lock()
        .map(|l| l.iter().cloned().collect())
        .unwrap_or_default();
    let mut mine: Vec<&Arc<Job>> = list
        .iter()
        .filter(|j| root.is_none_or(|r| j.root == r))
        .collect();
    let mut out = String::new();
    if mine.is_empty() {
        out.push_str("No jobs in this session.\n");
    } else {
        mine.sort_by_key(|j| (!j.running(), std::cmp::Reverse(j.started_ms)));
        for j in mine {
            let last = j
                .state
                .lock()
                .map(|s| neuro_output::last_line(&s.out.text))
                .unwrap_or_default();
            out.push_str(&format!(
                "{} · {} · {} · {}{}\n",
                j.id,
                j.status_label(),
                j.elapsed_label(),
                j.label,
                if last.trim().is_empty() {
                    String::new()
                } else {
                    format!("\n    last: {}", short(&last, 100))
                }
            ));
        }
    }
    if let Some(r) = root {
        let others = crate::neuro_problems::other_session_jobs(r);
        if !others.is_empty() {
            out.push_str("Other sessions (read-only, output via the log):\n");
            for line in others {
                out.push_str(&format!("  {line}\n"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_keeps_split_utf8_sequences() {
        let bytes = "héllo ✓".as_bytes();
        let mut carry = Vec::new();
        let mut out = String::new();
        for chunk in bytes.chunks(2) {
            out.push_str(&decode_chunk(&mut carry, chunk));
        }
        out.push_str(&String::from_utf8_lossy(&carry));
        assert_eq!(out, "héllo ✓");
    }

    #[test]
    fn output_offsets_survive_trimming() {
        let mut o = Output::default();
        o.push("abc");
        assert_eq!(o.total(), 3);
        assert_eq!(o.since(1).0, "bc");
        assert_eq!(o.since(3).0, "");
        let big = "x".repeat(MAX_BUFFER + 10);
        o.push(&big);
        assert!(o.dropped > 0);
        let (tail, truncated) = o.since(0);
        assert!(truncated);
        assert_eq!(o.total(), 3 + big.len());
        assert!(tail.len() <= MAX_BUFFER);
    }

    #[test]
    fn splits_top_level_chains_only() {
        let parts = split_chain("cd app && npm test || echo failed").expect("chain");
        assert_eq!(
            parts,
            vec![
                (Chain::First, "cd app".to_string()),
                (Chain::And, "npm test".to_string()),
                (Chain::Or, "echo failed".to_string()),
            ]
        );
        let call = split_chain("& \"C:\\x y\\tool.exe\" --flag && Write-Output ok").expect("call");
        assert_eq!(call[0].1, "& \"C:\\x y\\tool.exe\" --flag");
        for plain in [
            "echo \"x && y\"",
            "echo 'a || b'",
            "Get-Content f | Select-String x",
            "node -e \"process.exit(1)\" 2>&1",
            "if ($a) { b && c }",
            "cmd /c \"a && b\"",
            "echo `&& literal",
            "&& npm test",
            "npm test &&",
        ] {
            assert!(split_chain(plain).is_none(), "{plain}");
        }
    }

    #[test]
    fn legacy_powershell_gets_if_blocks_for_chains() {
        let s = powershell_script("npm run build && npm test", true);
        assert!(s.contains("npm run build\n$bbChain=$?\n"), "{s}");
        assert!(
            s.contains("if ($bbChain) {\nnpm test\n$bbChain=$?\n}"),
            "{s}"
        );
        assert!(s.contains("if ($bbChain) { exit 0 }"), "{s}");
        let modern = powershell_script("npm run build && npm test", false);
        assert!(
            modern.contains("npm run build && npm test\n$bbOk=$?"),
            "{modern}"
        );
        // pwsh: a chain that recovers succeeds even with a native failure before it.
        assert!(
            modern.contains("$bbOk=$?\nif ($bbOk) { exit 0 }"),
            "{modern}"
        );
        let plain = powershell_script("npm test", false);
        assert!(!plain.contains("if ($bbOk) { exit 0 }"), "{plain}");
    }

    #[test]
    fn chained_commands_run_like_bash() {
        let _g = crate::paths::APP_HOME_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let home = std::env::temp_dir().join(format!("bb-jobs-chain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        std::env::set_var("BLACKBOX_HOME", &home);
        let run = |command: &str| {
            let spec = StartSpec {
                command: command.to_string(),
                cwd: home.clone(),
                root: home.clone(),
                // not the command: the report header shows the label
                label: Some("chain test".into()),
                shell: None,
                env: Vec::new(),
                task: Some("test: chain".into()),
                matchers: vec![Matcher::Tsc],
            };
            run_for_tool(spec, false, &json!({ "timeout_s": 60 }), 4000).expect("run")
        };
        let (fail, ok) = if cfg!(windows) {
            ("cmd /c \"exit 2\"", "cmd /c \"exit 0\"")
        } else {
            ("sh -c 'exit 2'", "true")
        };
        let (recovered, text) = run(&format!("{fail} && echo skipped || echo recovered"));
        let (stopped, _) = run(&format!("{ok} && {fail} && echo never"));
        std::env::remove_var("BLACKBOX_HOME");
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(recovered.exit_code(), Some(0), "{text}");
        assert!(
            text.contains("recovered") && !text.contains("skipped"),
            "{text}"
        );
        assert_eq!(stopped.exit_code(), Some(2));
    }

    #[test]
    fn sync_run_reports_exit_code_output_and_problems() {
        let _g = crate::paths::APP_HOME_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let home = std::env::temp_dir().join(format!("bb-jobs-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        std::env::set_var("BLACKBOX_HOME", &home);
        let root = home.join("ws");
        std::fs::create_dir_all(&root).unwrap();
        let line =
            "src/app.ts(3,7): error TS2322: Type 'string' is not assignable to type 'number'.";
        let spec = StartSpec {
            command: if cfg!(windows) {
                format!("Write-Output 'hello job'; Write-Output \"{line}\"; exit 3")
            } else {
                format!("echo hello job; echo \"{line}\"; exit 3")
            },
            cwd: root.clone(),
            root: root.clone(),
            label: None,
            shell: None,
            env: Vec::new(),
            task: Some("test: jobs".into()),
            matchers: vec![Matcher::Tsc],
        };
        let result = run_for_tool(spec, false, &json!({ "timeout_s": 60 }), 4000);
        let slots = crate::neuro_problems::problems_for(&root);
        std::env::remove_var("BLACKBOX_HOME");
        let (job, text) = result.expect("run");
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(job.exit_code(), Some(3));
        assert!(text.contains("hello job"), "{text}");
        assert!(text.contains("exited 3"), "{text}");
        assert!(text.contains("src/app.ts:3:7 error TS2322"), "{text}");
        assert_eq!(slots.len(), 1, "{slots:?}");
        assert_eq!(slots[0].slot, "test: jobs");
        assert_eq!(slots[0].problems[0].rel, "src/app.ts");
    }
}
