//! Command output for the model: what VS Code's agent terminal does before a
//! command's output reaches the model, ported for the Coding Agent's jobs
//! (`neuro_job`, `neuro_task`).
//!
//! - Clean: ANSI escapes, carriage-return progress redraws, backspaces.
//! - Compress by command family (terminalOutputCompressor.ts): cargo / npm /
//!   pnpm / test-runner / linter / git noise is dropped, runs of identical
//!   lines collapse to one line with a count.
//! - Truncate (outputHelpers.ts): head + tail inside a character budget, and
//!   unlike VS Code the error lines from the dropped middle are kept, so a
//!   failure deep in a long build is never cut away. The full log stays on disk.
//! - Detect (outputMonitor.ts): a process waiting for input (y/n, password,
//!   "press any key", inquirer chevrons), sensitive prompts, and dev servers
//!   that are up (their URL).
//!
//! Pure text functions, no I/O.

/// Strip ANSI / VT escape sequences (CSI, OSC, two-byte ESC forms).
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' && c != '\u{9b}' {
            out.push(c);
            continue;
        }
        if c == '\u{9b}' {
            // 8-bit CSI: parameters until a final byte in @..~
            for n in chars.by_ref() {
                if ('@'..='~').contains(&n) {
                    break;
                }
            }
            continue;
        }
        match chars.peek().copied() {
            Some('[') => {
                chars.next();
                for n in chars.by_ref() {
                    if ('@'..='~').contains(&n) {
                        break;
                    }
                }
            }
            Some(']') => {
                // OSC: until BEL or ESC \
                chars.next();
                while let Some(n) = chars.next() {
                    if n == '\u{7}' {
                        break;
                    }
                    if n == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            Some('(') | Some(')') | Some('#') | Some('%') => {
                chars.next();
                chars.next();
            }
            Some(_) => {
                chars.next();
            }
            None => {}
        }
    }
    out
}

/// Resolve terminal redraws: within a line only the text after the last
/// carriage return survives (progress bars), backspaces erase.
pub fn resolve_redraws(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for (i, raw) in input.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let visible = match line.rfind('\r') {
            Some(at) if at + 1 < line.len() => &line[at + 1..],
            Some(_) => line.trim_end_matches('\r'),
            None => line,
        };
        if visible.contains('\u{8}') {
            let mut buf: Vec<char> = Vec::new();
            for ch in visible.chars() {
                if ch == '\u{8}' {
                    buf.pop();
                } else {
                    buf.push(ch);
                }
            }
            out.extend(buf);
        } else {
            out.push_str(visible);
        }
    }
    out
}

/// ANSI + redraw cleanup in one step.
pub fn clean(input: &str) -> String {
    resolve_redraws(&strip_ansi(input))
}

/* ------------------------------------------------------------------ */
/* Command families                                                    */
/* ------------------------------------------------------------------ */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Build,
    Install,
    Test,
    Lint,
    GitDiff,
    GitStatus,
    Listing,
    Other,
}

/// First program + subcommand of each `&&` / `;` / `|` segment, lower-cased,
/// with wrappers (`npx`, `pnpm exec`, `env X=1`, `cmd /c`) skipped.
pub fn command_heads(command: &str) -> Vec<(String, String)> {
    let mut heads = Vec::new();
    for seg in command.split(['&', ';', '|', '\n']) {
        let mut words = seg
            .split_whitespace()
            .map(|w| w.trim_matches(|c| c == '"' || c == '\'' || c == '(' || c == ')'))
            .filter(|w| !w.is_empty() && !w.contains('='))
            .map(|w| {
                if w.starts_with('/') && w.len() <= 3 || w.starts_with('-') {
                    // a switch (`/c`, `-lc`), not a program path
                    return w.to_lowercase();
                }
                let base = w.rsplit(['/', '\\']).next().unwrap_or(w).to_lowercase();
                base.trim_end_matches(".exe")
                    .trim_end_matches(".cmd")
                    .trim_end_matches(".bat")
                    .to_string()
            })
            .peekable();
        let mut head = None;
        while let Some(w) = words.next() {
            match w.as_str() {
                "npx" | "env" | "time" | "sudo" | "call" | "&" | "." | "exec" | "bunx" => continue,
                "cmd" | "powershell" | "pwsh" | "bash" | "sh" => {
                    // `cmd /c X`, `bash -lc "X"`: skip the switch
                    if words
                        .peek()
                        .is_some_and(|n| n.starts_with('/') || n.starts_with('-'))
                    {
                        words.next();
                    }
                    continue;
                }
                _ => {
                    head = Some(w);
                    break;
                }
            }
        }
        let Some(head) = head else { continue };
        let mut sub = words.next().unwrap_or_default();
        if (head == "pnpm" || head == "yarn" || head == "npm" || head == "bun")
            && (sub == "exec" || sub == "run" || sub == "dlx")
        {
            sub = words.next().unwrap_or_default();
        }
        heads.push((head, sub));
    }
    heads
}

pub fn family(command: &str) -> Family {
    for (head, sub) in command_heads(command) {
        let s = sub.as_str();
        let f = match head.as_str() {
            "cargo" if matches!(s, "build" | "check" | "run" | "tauri" | "b" | "c") => {
                Family::Build
            }
            "cargo" if matches!(s, "test" | "nextest" | "t") => Family::Test,
            "cargo" if s == "clippy" => Family::Lint,
            "cargo" if matches!(s, "install" | "fetch" | "update") => Family::Install,
            "tsc" | "vue-tsc" | "make" | "cmake" | "msbuild" | "gradle" | "gradlew" | "mvn"
            | "ninja" | "vite" | "webpack" | "esbuild" | "rollup" | "tauri" | "gcc" | "g++"
            | "clang" | "javac" => Family::Build,
            "dotnet" | "go" if matches!(s, "build" | "vet" | "publish") => Family::Build,
            "dotnet" | "go" if s == "test" => Family::Test,
            "npm" | "pnpm" | "yarn" | "bun" if matches!(s, "install" | "i" | "ci" | "add" | "") => {
                Family::Install
            }
            "npm" | "pnpm" | "yarn" | "bun" if s.contains("test") => Family::Test,
            "npm" | "pnpm" | "yarn" | "bun" if s.contains("lint") => Family::Lint,
            "npm" | "pnpm" | "yarn" | "bun"
                if s.contains("build")
                    || s.contains("compile")
                    || s == "tauri"
                    || s.contains("typecheck") =>
            {
                Family::Build
            }
            "pip" | "pip3" | "uv" | "poetry" if matches!(s, "install" | "add" | "sync") => {
                Family::Install
            }
            "pytest" | "jest" | "vitest" | "mocha" | "playwright" => Family::Test,
            "eslint" | "ruff" | "mypy" | "prettier" | "rubocop" | "golangci-lint" | "flake8"
            | "pylint" | "biome" => Family::Lint,
            "git" if matches!(s, "diff" | "show") => Family::GitDiff,
            "git" if s == "status" => Family::GitStatus,
            "ls" | "dir" | "find" | "tree" | "get-childitem" | "gci" | "grep" | "rg"
            | "findstr" | "select-string" => Family::Listing,
            _ => Family::Other,
        };
        if f != Family::Other {
            return f;
        }
    }
    Family::Other
}

fn drop_for(family: Family, line: &str) -> bool {
    let t = line.trim_start();
    match family {
        Family::Build => {
            t.starts_with("Compiling ")
                || t.starts_with("Checking ")
                || t.starts_with("Downloading ")
                || t.starts_with("Downloaded ")
                || t.starts_with("Fresh ")
                || t.starts_with("Updating crates.io index")
                || t.starts_with("Locking ")
                || t.starts_with("Adding ")
                || t.starts_with("Blocking waiting for file lock")
                || t.starts_with("> Task :")
                || t.starts_with("[INFO] Download")
                || (t.starts_with("make[")
                    && (t.contains("Entering directory") || t.contains("Leaving directory")))
                || t.starts_with("transforming (")
                || t.starts_with("rendering chunks")
                || t.starts_with("computing gzip size")
        }
        Family::Install => {
            let lower = t.to_lowercase();
            lower.starts_with("npm warn deprecated")
                || lower.starts_with("npm http ")
                || lower.starts_with("npm timing ")
                || lower.starts_with("npm sill ")
                || lower.starts_with("npm verb ")
                || lower.contains("packages are looking for funding")
                || lower.contains("run `npm fund`")
                || lower.starts_with("run `npm audit")
                || lower.starts_with("progress: resolved")
                || lower.starts_with("packages: +")
                || lower.starts_with("downloading ")
                || lower.starts_with("collecting ")
                || lower.starts_with("using cached ")
                || lower.starts_with("requirement already satisfied")
                || lower.starts_with("updating crates.io index")
                || lower.starts_with("downloaded ")
                || lower.starts_with("compiling ")
        }
        Family::Test => {
            t.starts_with("PASS ")
                || (t.starts_with("ok ")
                    && t.split_whitespace()
                        .nth(1)
                        .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit())))
                || t.starts_with("✓ ")
                || t.starts_with("√ ")
                || (t.starts_with("test ") && t.ends_with(" ... ok"))
                || t.starts_with("running ") && t.ends_with(" tests")
                || t.starts_with("Compiling ")
                || t.chars().filter(|c| !c.is_whitespace()).count() >= 10
                    && t.chars()
                        .filter(|c| !c.is_whitespace())
                        .all(|c| matches!(c, '.' | 's' | 'S'))
        }
        Family::Lint => {
            let lower = t.to_lowercase();
            lower.starts_with("success: no issues found")
                || lower.starts_with("all checks passed")
                || t.starts_with("Checking ")
                || t.starts_with("Compiling ")
        }
        Family::GitStatus => t.starts_with("(use \"git ") || t.starts_with("(commit or discard"),
        Family::GitDiff | Family::Listing | Family::Other => false,
    }
}

/// Lines worth keeping even when the middle of a long output is cut.
pub fn is_error_line(line: &str) -> bool {
    let l = line.to_lowercase();
    (l.contains("error")
        && !l.contains("0 error")
        && !l.contains("no error")
        && !l.contains("errors: 0"))
        || l.contains("failed")
        || l.contains("panicked")
        || l.contains("exception")
        || l.contains("traceback")
        || l.contains("cannot find")
        || l.contains("not found")
        || l.contains("fatal")
        || l.contains("denied")
        || l.contains("✗")
        || l.contains("✘")
        || l.starts_with("fail ")
        || l.contains(" fail ")
        || l.trim_start().starts_with("--> ")
}

/// Drop the family's noise and collapse runs of identical lines.
pub fn compress(text: &str, family: Family) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut last: Option<String> = None;
    let mut repeats = 0usize;
    let mut blank_run = 0usize;
    let flush = |out: &mut Vec<String>, last: &Option<String>, repeats: usize| {
        if repeats > 0 {
            if let Some(l) = last {
                out.push(format!("{l}  (×{} more)", repeats));
            }
        }
    };
    for line in text.split('\n') {
        let trimmed = line.trim_end();
        if drop_for(family, trimmed) {
            continue;
        }
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run > 1 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        if last.as_deref() == Some(trimmed) && !trimmed.is_empty() {
            repeats += 1;
            continue;
        }
        if repeats > 0 {
            // replace the single kept copy with a counted one
            out.pop();
            flush(&mut out, &last, repeats);
            repeats = 0;
        }
        out.push(trimmed.to_string());
        last = Some(trimmed.to_string());
    }
    if repeats > 0 {
        out.pop();
        flush(&mut out, &last, repeats);
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

/// Head + error lines from the middle + tail, inside `budget` characters.
/// `log` names the file that has everything (said in the cut marker).
pub fn truncate(text: &str, budget: usize, log: Option<&str>) -> String {
    let budget = budget.max(800);
    if text.chars().count() <= budget {
        return text.to_string();
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let head_budget = budget / 5;
    let tail_budget = budget / 2;
    let mid_budget = budget - head_budget - tail_budget;

    let mut head_end = 0usize;
    let mut used = 0usize;
    for (i, l) in lines.iter().enumerate() {
        let n = l.chars().count() + 1;
        if used + n > head_budget {
            break;
        }
        used += n;
        head_end = i + 1;
    }
    let mut tail_start = lines.len();
    used = 0;
    for i in (head_end..lines.len()).rev() {
        let n = lines[i].chars().count() + 1;
        if used + n > tail_budget {
            break;
        }
        used += n;
        tail_start = i;
    }
    let mut middle: Vec<&str> = Vec::new();
    used = 0;
    let mut kept_errors = 0usize;
    for l in &lines[head_end..tail_start] {
        if is_error_line(l) {
            let n = l.chars().count().min(300) + 1;
            if used + n > mid_budget {
                break;
            }
            used += n;
            kept_errors += 1;
            middle.push(l);
        }
    }
    let omitted = tail_start
        .saturating_sub(head_end)
        .saturating_sub(kept_errors);
    let mut out = String::with_capacity(budget + 200);
    out.push_str(&lines[..head_end].join("\n"));
    out.push_str(&format!(
        "\n… {omitted} line(s) omitted{}{} …\n",
        if kept_errors > 0 {
            format!("; {kept_errors} error line(s) from them follow")
        } else {
            String::new()
        },
        log.map(|p| format!("; full log: {p}")).unwrap_or_default()
    ));
    for l in middle {
        let short: String = l.chars().take(300).collect();
        out.push_str(&short);
        out.push('\n');
    }
    if kept_errors > 0 {
        out.push_str("… (end of kept lines) …\n");
    }
    out.push_str(&lines[tail_start..].join("\n"));
    out
}

/// Everything the model sees for a chunk of output.
pub fn for_model(raw: &str, command: &str, budget: usize, log: Option<&str>) -> String {
    let cleaned = clean(raw);
    let compressed = compress(&cleaned, family(command));
    truncate(&compressed, budget, log)
}

/* ------------------------------------------------------------------ */
/* Monitor: input prompts and servers                                  */
/* ------------------------------------------------------------------ */

/// Last non-empty line (after cleanup), where a prompt would sit.
pub fn last_line(text: &str) -> String {
    clean(text)
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .to_string()
}

/// Prompts specific enough to trust even on a busy line (VS Code's
/// detectsHighConfidenceInputPattern). The raw last line keeps its trailing
/// space, which is how most prompts show the cursor is waiting.
pub fn high_confidence_prompt(line: &str) -> bool {
    let l = line.trim_start();
    let lower = l.to_lowercase();
    let t = lower.trim_end();
    // (y/n) [Y/n] (yes/no) at the end, optionally after ? or :
    let yn = [
        "(y/n)", "[y/n]", "(yes/no)", "[yes/no]", "(n/y)", "[n/y]", "(no/yes)", "[no/yes]",
    ];
    if yn.iter().any(|p| t.ends_with(p)) {
        return true;
    }
    if t.ends_with("? (y)") || t.ends_with("(y)") && line.ends_with(' ') {
        return true;
    }
    // PowerShell choice line: [Y] Yes  [N] No  [?] Help (default is "Y"):
    if t.contains("[y] yes") && t.contains("[n] no") {
        return true;
    }
    if t.ends_with("(end)") {
        return true;
    }
    if lower.contains("press any key") || lower.contains("press a key") {
        return true;
    }
    if t.ends_with("password:") || (t.contains("password for ") && t.ends_with(':')) {
        return true;
    }
    // npm init style default: "package name: (demo) "
    if line.ends_with(' ') && t.ends_with(')') && t.contains(": (") {
        return true;
    }
    // prompts / enquirer / inquirer: "? Question ›" with a chevron at the end
    if l.starts_with('?') && ['›', '❯', '▸', '▶'].iter().any(|c| t.ends_with(*c)) {
        return true;
    }
    false
}

/// Broader prompt shapes, only trusted when the process is alive and the
/// output has been quiet (VS Code's detectsLikelyInputRequiredPattern).
pub fn likely_prompt(line: &str) -> bool {
    if high_confidence_prompt(line) {
        return true;
    }
    let t = line.trim_end_matches('\n');
    (t.ends_with(": ") || t.ends_with("? ") || t.ends_with("> ")) && t.trim().len() > 2
}

/// A prompt for a secret: never answered through the model.
pub fn sensitive_prompt(line: &str) -> bool {
    let l = line.to_lowercase();
    [
        "password",
        "passphrase",
        "token",
        "api key",
        "apikey",
        "secret",
        "verification code",
        "one-time",
        "otp",
        "2fa",
        "mfa",
        "pin:",
    ]
    .iter()
    .any(|k| l.contains(k))
}

/// "press h to show help" lines of dev servers are not prompts.
pub fn non_interactive_help(line: &str) -> bool {
    let l = line.to_lowercase();
    (l.contains("press h")
        || l.contains("press ?")
        || l.contains("press q")
        || l.contains("press r")
        || l.contains("press o")
        || l.contains("press u"))
        && (l.contains("help")
            || l.contains("quit")
            || l.contains("restart")
            || l.contains("open")
            || l.contains("url")
            || l.contains("exit"))
}

/// First local URL a dev server printed, when it says it is up.
pub fn server_url(text: &str) -> Option<String> {
    let cleaned = clean(text);
    for line in cleaned.lines() {
        let lower = line.to_lowercase();
        let ready = lower.contains("local:")
            || lower.contains("listening")
            || lower.contains("running at")
            || lower.contains("running on")
            || lower.contains("server started")
            || lower.contains("started server")
            || lower.contains("ready in")
            || lower.contains("available on")
            || lower.contains("serving")
            || lower.contains("compiled successfully")
            || lower.contains("network:");
        if !ready {
            continue;
        }
        for scheme in ["http://", "https://"] {
            if let Some(at) = line.find(scheme) {
                let url: String = line[at..]
                    .chars()
                    .take_while(|c| {
                        !c.is_whitespace() && *c != '"' && *c != '\'' && *c != ')' && *c != ','
                    })
                    .collect();
                let host = url[scheme.len()..].to_lowercase();
                if host.starts_with("localhost")
                    || host.starts_with("127.")
                    || host.starts_with("0.0.0.0")
                    || host.starts_with("[::1]")
                    || host.starts_with("192.168.")
                    || host.starts_with("10.")
                {
                    return Some(url.trim_end_matches('/').to_string() + "/");
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ansi_and_progress_redraws() {
        let raw = "\u{1b}[32mok\u{1b}[0m\n 10%\r 50%\r100% done\nab\u{8}c\n";
        assert_eq!(clean(raw), "ok\n100% done\nac\n");
        assert_eq!(strip_ansi("\u{1b}]0;title\u{7}hi"), "hi");
    }

    #[test]
    fn families_follow_the_command_head() {
        assert_eq!(family("cargo build --release"), Family::Build);
        assert_eq!(family("cd app && pnpm install"), Family::Install);
        assert_eq!(family("npx vitest run"), Family::Test);
        assert_eq!(family("pnpm run test:unit"), Family::Test);
        assert_eq!(family("npm run build"), Family::Build);
        assert_eq!(family("git status"), Family::GitStatus);
        assert_eq!(family("node server.js"), Family::Other);
        assert_eq!(family("cmd /c npm run lint"), Family::Lint);
    }

    #[test]
    fn compress_drops_cargo_noise_and_counts_repeats() {
        let text = "   Compiling serde v1.0.0\nwarning: unused\nwarning: unused\nwarning: unused\nerror[E0308]: mismatched types\n";
        let out = compress(text, Family::Build);
        assert!(!out.contains("Compiling serde"));
        assert!(out.contains("warning: unused  (×2 more)"));
        assert!(out.contains("error[E0308]"));
    }

    #[test]
    fn truncate_keeps_errors_from_the_middle() {
        let mut lines: Vec<String> = (0..2000).map(|i| format!("line {i} fine")).collect();
        lines[1000] = "src/main.rs:10:5 error: boom".into();
        let text = lines.join("\n");
        let out = truncate(&text, 2000, Some("C:/logs/j1.log"));
        assert!(out.contains("error: boom"));
        assert!(out.contains("full log: C:/logs/j1.log"));
        assert!(out.contains("line 0 fine"));
        assert!(out.contains("line 1999 fine"));
        assert!(out.chars().count() < 2600);
    }

    #[test]
    fn prompts_and_secrets() {
        assert!(high_confidence_prompt("Overwrite existing files? (y/N) "));
        assert!(high_confidence_prompt(
            "[Y] Yes  [N] No  [?] Help (default is \"Y\"): "
        ));
        assert!(high_confidence_prompt("Password:"));
        assert!(high_confidence_prompt("package name: (demo) "));
        assert!(high_confidence_prompt("? Install dependencies? ›"));
        assert!(!high_confidence_prompt("Compiling foo v1.0"));
        assert!(likely_prompt("Enter your name: "));
        assert!(!likely_prompt("Last command:"));
        assert!(sensitive_prompt("Enter API key: "));
        assert!(non_interactive_help("  press h + enter to show help"));
    }

    #[test]
    fn finds_dev_server_urls() {
        let vite = "\n  VITE v6.3.5  ready in 312 ms\n\n  ➜  Local:   http://localhost:5173/\n  ➜  Network: use --host to expose\n";
        assert_eq!(server_url(vite).as_deref(), Some("http://localhost:5173/"));
        assert_eq!(
            server_url("Server listening on http://127.0.0.1:8080").as_deref(),
            Some("http://127.0.0.1:8080/")
        );
        assert_eq!(server_url("see https://example.com/docs"), None);
    }
}
