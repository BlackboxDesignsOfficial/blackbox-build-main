//! `neuro_task`: the workspace's build / test / lint / run tasks, detected the
//! way VS Code's task providers do and run as jobs with problem matchers
//! (VS Code's `run_task`, `get_task_output`, and its npm / typescript task
//! detection).
//!
//! Sources, in order: `.vscode/tasks.json` (JSONC, `${workspaceFolder}` and
//! `${env:X}` variables, platform overrides, `group` / `isDefault`,
//! `problemMatcher`, `isBackground`, `dependsOn`), then `package.json`
//! scripts (package manager from the lockfile), Cargo (and a Tauri app's
//! `tauri dev` / `tauri build`), Go, Python, .NET, Makefile targets, Deno
//! tasks and a bare `tsconfig.json`. The root and first-level folders with a
//! manifest are scanned.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::neuro_jobs::{self, StartSpec};
use crate::neuro_matchers::{matchers_for_command, Matcher};

#[derive(Clone, Debug)]
pub struct TaskDef {
    pub id: String,
    pub source: &'static str,
    pub label: String,
    pub command: String,
    pub cwd: PathBuf,
    /// build | test | lint | run
    pub group: Option<String>,
    pub is_default: bool,
    pub background: bool,
    pub matchers: Vec<Matcher>,
    pub env: Vec<(String, String)>,
    pub depends_on: Vec<String>,
}

const SKIP_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    "vendor",
    "venv",
    ".venv",
    "__pycache__",
    ".neuro-backup",
    ".neuro-logs",
];

fn quote(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".into();
    }
    if arg.contains([' ', '\t', '"', '&', '|', ';', '<', '>', '(', ')']) {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_string()
    }
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// `${workspaceFolder}`, `${workspaceRoot}`, `${cwd}`, `${env:NAME}`,
/// `${pathSeparator}`. Unknown variables are left in place.
fn substitute(s: &str, root: &Path) -> String {
    let mut out = s
        .replace("${workspaceFolder}", &root.to_string_lossy())
        .replace("${workspaceRoot}", &root.to_string_lossy())
        .replace("${cwd}", &root.to_string_lossy());
    out = out.replace("${pathSeparator}", std::path::MAIN_SEPARATOR_STR);
    out = out.replace(
        "${workspaceFolderBasename}",
        &root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    );
    while let Some(start) = out.find("${env:") {
        let Some(end) = out[start..].find('}') else {
            break;
        };
        let name = &out[start + 6..start + end];
        let value = std::env::var(name).unwrap_or_default();
        out.replace_range(start..start + end + 1, &value);
    }
    out
}

fn package_manager(dir: &Path, root: &Path) -> &'static str {
    let mut d = Some(dir);
    while let Some(cur) = d {
        if cur.join("bun.lockb").is_file() || cur.join("bun.lock").is_file() {
            return "bun";
        }
        if cur.join("pnpm-lock.yaml").is_file() {
            return "pnpm";
        }
        if cur.join("yarn.lock").is_file() {
            return "yarn";
        }
        if cur.join("package-lock.json").is_file() {
            return "npm";
        }
        if cur == root {
            break;
        }
        d = cur.parent();
    }
    "npm"
}

fn script_group(name: &str) -> (Option<String>, bool) {
    let n = name.to_lowercase();
    let bg = ["dev", "start", "serve", "watch", "preview"]
        .iter()
        .any(|k| n == *k || n.starts_with(&format!("{k}:")) || n.ends_with(&format!(":{k}")));
    let group = if bg {
        Some("run")
    } else if n.contains("test") || n.contains("spec") {
        Some("test")
    } else if n.contains("lint")
        || n.contains("typecheck")
        || n.contains("check")
        || n.contains("format")
    {
        Some("lint")
    } else if n.contains("build") || n.contains("compile") || n == "tauri" {
        Some("build")
    } else {
        None
    };
    (group.map(str::to_string), bg)
}

fn prefix(dir: &Path, root: &Path) -> String {
    match dir.strip_prefix(root) {
        Ok(rel) if !rel.as_os_str().is_empty() => {
            format!("{}/", rel.to_string_lossy().replace('\\', "/"))
        }
        _ => String::new(),
    }
}

fn npm_tasks(dir: &Path, root: &Path, out: &mut Vec<TaskDef>) {
    let Some(text) = read(&dir.join("package.json")) else {
        return;
    };
    let Ok(pkg) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    let Some(scripts) = pkg.get("scripts").and_then(Value::as_object) else {
        return;
    };
    let pm = package_manager(dir, root);
    let pre = prefix(dir, root);
    for (name, body) in scripts {
        if name.starts_with("pre") && scripts.contains_key(&name[3..])
            || name.starts_with("post") && scripts.contains_key(&name[4..])
        {
            continue; // lifecycle hooks run with their script
        }
        let body = body.as_str().unwrap_or("");
        let (group, background) = script_group(name);
        let command = if pm == "npm" && (name == "test" || name == "start") {
            format!("npm {name}")
        } else {
            format!("{pm} run {name}")
        };
        out.push(TaskDef {
            id: format!("{pm}: {pre}{name}"),
            source: "npm",
            label: format!("{name} — {}", short(body, 70)),
            command,
            cwd: dir.to_path_buf(),
            group,
            is_default: false,
            background,
            matchers: matchers_for_command(body),
            env: Vec::new(),
            depends_on: Vec::new(),
        });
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

fn simple(
    id: String,
    source: &'static str,
    command: &str,
    dir: &Path,
    group: &str,
    background: bool,
    matchers: Vec<Matcher>,
) -> TaskDef {
    TaskDef {
        id,
        source,
        label: command.to_string(),
        command: command.to_string(),
        cwd: dir.to_path_buf(),
        group: Some(group.to_string()),
        is_default: false,
        background,
        matchers,
        env: Vec::new(),
        depends_on: Vec::new(),
    }
}

fn cargo_tasks(dir: &Path, root: &Path, out: &mut Vec<TaskDef>) {
    if !dir.join("Cargo.toml").is_file() {
        return;
    }
    let pre = prefix(dir, root);
    let rust = vec![Matcher::Rustc];
    for (sub, group) in [
        ("check", "build"),
        ("build", "build"),
        ("test", "test"),
        ("clippy", "lint"),
        ("run", "run"),
    ] {
        out.push(simple(
            format!("cargo: {pre}{sub}"),
            "cargo",
            &format!("cargo {sub}"),
            dir,
            group,
            false,
            rust.clone(),
        ));
    }
    // A Tauri app: its CLI drives the frontend build + bundling.
    if dir.join("tauri.conf.json").is_file() {
        // src-tauri/ inside the app (the usual layout), or the app itself.
        let app_dir = if dir == root {
            dir
        } else {
            dir.parent().unwrap_or(dir)
        };
        let has_script = read(&app_dir.join("package.json"))
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .is_some_and(|p| p.pointer("/scripts/tauri").is_some());
        let pm = package_manager(app_dir, root);
        // `run` works for every package manager (`npm tauri` is not a command).
        let cli = if has_script {
            format!("{pm} run tauri")
        } else {
            "npx --yes @tauri-apps/cli@2".to_string()
        };
        let m = vec![Matcher::Rustc, Matcher::Tsc, Matcher::MsCompile];
        out.push(simple(
            format!("tauri: {}dev", prefix(app_dir, root)),
            "tauri",
            &format!("{cli} dev"),
            app_dir,
            "run",
            true,
            m.clone(),
        ));
        out.push(simple(
            format!("tauri: {}build", prefix(app_dir, root)),
            "tauri",
            &format!("{cli} build"),
            app_dir,
            "build",
            false,
            m,
        ));
    }
}

fn other_tasks(dir: &Path, root: &Path, out: &mut Vec<TaskDef>) {
    let pre = prefix(dir, root);
    if dir.join("go.mod").is_file() {
        out.push(simple(
            format!("go: {pre}build"),
            "go",
            "go build ./...",
            dir,
            "build",
            false,
            vec![Matcher::Go],
        ));
        out.push(simple(
            format!("go: {pre}test"),
            "go",
            "go test ./...",
            dir,
            "test",
            false,
            vec![Matcher::Go],
        ));
        out.push(simple(
            format!("go: {pre}vet"),
            "go",
            "go vet ./...",
            dir,
            "lint",
            false,
            vec![Matcher::Go],
        ));
    }
    let py = if cfg!(windows) { "py" } else { "python3" };
    let python_project = dir.join("pyproject.toml").is_file()
        || dir.join("requirements.txt").is_file()
        || dir.join("setup.py").is_file();
    if python_project {
        let has_tests = dir.join("tests").is_dir()
            || dir.join("test").is_dir()
            || read(&dir.join("pyproject.toml")).is_some_and(|t| t.contains("pytest"));
        if has_tests {
            out.push(simple(
                format!("python: {pre}pytest"),
                "python",
                &format!("{py} -m pytest -q"),
                dir,
                "test",
                false,
                vec![Matcher::Python],
            ));
        }
        if read(&dir.join("pyproject.toml")).is_some_and(|t| t.contains("ruff")) {
            out.push(simple(
                format!("python: {pre}ruff"),
                "python",
                &format!("{py} -m ruff check ."),
                dir,
                "lint",
                false,
                vec![Matcher::Gcc],
            ));
        }
    }
    for main in ["main.py", "app.py"] {
        if dir.join(main).is_file() {
            out.push(simple(
                format!("python: {pre}run {main}"),
                "python",
                &format!("{py} {main}"),
                dir,
                "run",
                false,
                vec![Matcher::Python],
            ));
            break;
        }
    }
    let has_dotnet = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten().any(|e| {
                e.path()
                    .extension()
                    .is_some_and(|x| x == "sln" || x == "csproj" || x == "fsproj")
            })
        })
        .unwrap_or(false);
    if has_dotnet {
        out.push(simple(
            format!("dotnet: {pre}build"),
            "dotnet",
            "dotnet build",
            dir,
            "build",
            false,
            vec![Matcher::MsCompile],
        ));
        out.push(simple(
            format!("dotnet: {pre}test"),
            "dotnet",
            "dotnet test",
            dir,
            "test",
            false,
            vec![Matcher::MsCompile],
        ));
    }
    if let Some(make) = ["Makefile", "makefile", "GNUmakefile"]
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file())
    {
        if let Some(text) = read(&make) {
            let mut first = true;
            for line in text.lines() {
                let Some((target, rest)) = line.split_once(':') else {
                    continue;
                };
                if rest.starts_with('=')
                    || line.starts_with(['\t', ' ', '.', '#'])
                    || target.contains(['$', '%', ' ', '/'])
                    || target.is_empty()
                {
                    continue;
                }
                let group = match target.to_lowercase().as_str() {
                    t if t.contains("test") => "test",
                    t if t.contains("lint") || t.contains("check") => "lint",
                    t if t.contains("run") || t.contains("serve") => "run",
                    _ => "build",
                };
                let mut t = simple(
                    format!("make: {pre}{target}"),
                    "make",
                    &format!("make {target}"),
                    dir,
                    group,
                    false,
                    vec![Matcher::Gcc],
                );
                t.is_default = first && group == "build";
                first = false;
                out.push(t);
                if out.len() > 400 {
                    break;
                }
            }
        }
    }
    if let Some(text) = read(&dir.join("deno.json")).or_else(|| read(&dir.join("deno.jsonc"))) {
        if let Ok(v) = serde_json::from_str::<Value>(&crate::neuro_verify::strip_jsonc(&text)) {
            if let Some(tasks) = v.get("tasks").and_then(Value::as_object) {
                for name in tasks.keys() {
                    let (group, bg) = script_group(name);
                    let mut t = simple(
                        format!("deno: {pre}{name}"),
                        "deno",
                        &format!("deno task {name}"),
                        dir,
                        group.as_deref().unwrap_or("run"),
                        bg,
                        vec![Matcher::Tsc],
                    );
                    t.group = group;
                    out.push(t);
                }
            }
        }
    }
    // A bare tsconfig without a script that already type-checks.
    if dir.join("tsconfig.json").is_file()
        && !out.iter().any(|t| {
            t.cwd == dir && t.matchers.contains(&Matcher::Tsc) && t.group.as_deref() != Some("run")
        })
    {
        out.push(simple(
            format!("tsc: {pre}check"),
            "tsc",
            "npx --no-install tsc -p tsconfig.json --noEmit",
            dir,
            "lint",
            false,
            vec![Matcher::Tsc],
        ));
    }
}

fn tasks_json(root: &Path, out: &mut Vec<TaskDef>) {
    let Some(text) = read(&root.join(".vscode").join("tasks.json")) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<Value>(&crate::neuro_verify::strip_jsonc(&text)) else {
        return;
    };
    let Some(list) = v.get("tasks").and_then(Value::as_array) else {
        return;
    };
    let platform_key = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else {
        "linux"
    };
    // top-level options / platform overrides apply to every task
    let global_cwd = v
        .pointer("/options/cwd")
        .and_then(Value::as_str)
        .map(|s| substitute(s, root));
    for task in list {
        let mut t = task.clone();
        if let Some(over) = task.get(platform_key).and_then(Value::as_object) {
            if let Some(obj) = t.as_object_mut() {
                for (k, val) in over {
                    obj.insert(k.clone(), val.clone());
                }
            }
        }
        let kind = t.get("type").and_then(Value::as_str).unwrap_or("shell");
        let label = t
            .get("label")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                t.get("script")
                    .and_then(Value::as_str)
                    .map(|s| format!("npm: {s}"))
            })
            .or_else(|| t.get("command").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| "task".into());
        let cwd = t
            .pointer("/options/cwd")
            .and_then(Value::as_str)
            .map(|s| substitute(s, root))
            .or_else(|| global_cwd.clone())
            .map(|s| {
                let p = PathBuf::from(&s);
                if p.is_absolute() {
                    p
                } else {
                    root.join(s)
                }
            })
            .unwrap_or_else(|| root.to_path_buf());
        let command = match kind {
            "npm" => {
                let dir = t
                    .get("path")
                    .and_then(Value::as_str)
                    .map(|p| root.join(p))
                    .unwrap_or_else(|| cwd.clone());
                let pm = package_manager(&dir, root);
                let script = t.get("script").and_then(Value::as_str).unwrap_or("build");
                format!("{pm} run {script}")
            }
            "typescript" => {
                let cfg = t
                    .get("tsconfig")
                    .and_then(Value::as_str)
                    .unwrap_or("tsconfig.json");
                let watch = t.get("option").and_then(Value::as_str) == Some("watch");
                format!(
                    "npx --no-install tsc -p {}{}",
                    quote(cfg),
                    if watch { " --watch" } else { "" }
                )
            }
            _ => {
                let cmd = t
                    .get("command")
                    .and_then(Value::as_str)
                    .map(|s| substitute(s, root))
                    .unwrap_or_default();
                if cmd.is_empty() {
                    continue;
                }
                let args: Vec<String> = t
                    .get("args")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| {
                                x.as_str().map(str::to_string).or_else(|| {
                                    x.get("value").and_then(Value::as_str).map(str::to_string)
                                })
                            })
                            .map(|s| quote(&substitute(&s, root)))
                            .collect()
                    })
                    .unwrap_or_default();
                if args.is_empty() {
                    cmd
                } else {
                    format!("{cmd} {}", args.join(" "))
                }
            }
        };
        let (group, is_default) = match t.get("group") {
            Some(Value::String(g)) => (Some(g.clone()), false),
            Some(Value::Object(o)) => (
                o.get("kind").and_then(Value::as_str).map(str::to_string),
                o.get("isDefault")
                    .map(|d| d.as_bool().unwrap_or(true))
                    .unwrap_or(false),
            ),
            _ => (None, false),
        };
        let mut matchers: Vec<Matcher> = match t.get("problemMatcher") {
            Some(Value::String(s)) => Matcher::parse(s).into_iter().collect(),
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|x| x.as_str().and_then(Matcher::parse))
                .collect(),
            Some(Value::Object(o)) => o
                .get("base")
                .and_then(Value::as_str)
                .and_then(Matcher::parse)
                .into_iter()
                .collect(),
            _ => Vec::new(),
        };
        if matchers.is_empty() {
            matchers = matchers_for_command(&command);
        }
        let env: Vec<(String, String)> = t
            .pointer("/options/env")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), substitute(v, root))))
                    .collect()
            })
            .unwrap_or_default();
        let depends_on: Vec<String> = match t.get("dependsOn") {
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        };
        out.push(TaskDef {
            id: format!("tasks: {label}"),
            source: "tasks.json",
            label: label.clone(),
            command,
            cwd,
            group,
            is_default,
            background: t
                .get("isBackground")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            matchers,
            env,
            depends_on,
        });
    }
}

/// Every detected task for a workspace.
pub fn detect(root: &Path) -> Vec<TaskDef> {
    let mut out = Vec::new();
    tasks_json(root, &mut out);
    let mut dirs = vec![root.to_path_buf()];
    if let Ok(rd) = std::fs::read_dir(root) {
        let mut subs: Vec<PathBuf> = rd
            .flatten()
            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
            .map(|e| e.path())
            .filter(|p| {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_str())
            })
            .filter(|p| {
                [
                    "package.json",
                    "Cargo.toml",
                    "go.mod",
                    "pyproject.toml",
                    "deno.json",
                    "Makefile",
                ]
                .iter()
                .any(|m| p.join(m).is_file())
            })
            .collect();
        subs.sort();
        subs.truncate(12);
        dirs.extend(subs);
    }
    for dir in &dirs {
        npm_tasks(dir, root, &mut out);
        cargo_tasks(dir, root, &mut out);
        other_tasks(dir, root, &mut out);
    }
    // Defaults per group when tasks.json named none: prefer npm build/test,
    // then the first of the group.
    for group in ["build", "test", "lint"] {
        if out
            .iter()
            .any(|t| t.is_default && t.group.as_deref() == Some(group))
        {
            continue;
        }
        let pick = out
            .iter()
            .position(|t| t.group.as_deref() == Some(group) && t.source == "npm" && t.cwd == root)
            .or_else(|| out.iter().position(|t| t.group.as_deref() == Some(group)));
        if let Some(i) = pick {
            out[i].is_default = true;
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|t| seen.insert(t.id.to_lowercase()));
    out
}

fn find<'a>(tasks: &'a [TaskDef], key: &str) -> Option<&'a TaskDef> {
    let k = key.trim().to_lowercase();
    tasks
        .iter()
        .find(|t| t.id.to_lowercase() == k)
        .or_else(|| tasks.iter().find(|t| t.label.to_lowercase() == k))
        .or_else(|| {
            tasks
                .iter()
                .find(|t| t.id.to_lowercase().ends_with(&format!(": {k}")))
        })
        .or_else(|| tasks.iter().find(|t| t.id.to_lowercase().contains(&k)))
}

fn list_text(tasks: &[TaskDef], root: &Path) -> String {
    if tasks.is_empty() {
        return format!("No tasks detected in {} (no tasks.json, package.json scripts, Cargo.toml, go.mod, Python project, .NET project or Makefile). Use neuro_job to run commands directly.", root.display());
    }
    let mut out = String::new();
    for group in ["build", "test", "lint", "run", ""] {
        let in_group: Vec<&TaskDef> = tasks
            .iter()
            .filter(|t| t.group.as_deref().unwrap_or("") == group)
            .collect();
        if in_group.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "{}:\n",
            if group.is_empty() { "other" } else { group }
        ));
        for t in in_group.iter().take(40) {
            out.push_str(&format!(
                "  {}{}{} → {}\n",
                t.id,
                if t.is_default { " (default)" } else { "" },
                if t.background { " (background)" } else { "" },
                short(&t.command, 80)
            ));
        }
    }
    out.push_str("Run one with neuro_task action=run id=\"<id>\" (or group=build|test|lint for the default).");
    out
}

pub fn tool_schema() -> Value {
    serde_json::json!({
        "name": "neuro_task",
        "title": "Workspace tasks and problems",
        "description": "The workspace's build/test/lint/run tasks (VS Code tasks.json, package.json scripts, Cargo/Tauri, Go, Python, .NET, Makefile, Deno). action=list shows them; action=run runs one by id (or the default of a group) as a job and returns compressed output plus file:line problems from problem matchers ($tsc, $rustc, $eslint, $msCompile, $gcc, $go, python, node); watch/dev tasks run in the background. Prefer this over neuro_job for building or testing, and run the build task before declaring a change done. action=problems lists the latest problems from task and job runs (optionally for one file); they also appear in the next VERIFY note.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["list", "run", "problems"], "description": "Default list." },
                "id": { "type": "string", "description": "run: task id or label from list." },
                "group": { "type": "string", "enum": ["build", "test", "lint", "run"], "description": "run: the group's default task when no id is given." },
                "mode": { "type": "string", "enum": ["sync", "background"], "description": "run: override the task's own mode." },
                "args": { "type": "string", "description": "run: extra arguments appended to the task's command." },
                "timeout_s": { "type": "integer", "description": "run sync: seconds before it moves to the background (default 600)." },
                "wait_s": { "type": "integer", "description": "run background: seconds to wait for it to settle (default 15)." },
                "file": { "type": "string", "description": "problems: only this file." },
                "max_chars": { "type": "integer", "description": "Output budget (default 6000)." }
            }
        }
    })
}

pub fn call(args: &Value, root: Option<&Path>) -> Result<String, String> {
    let root = root
        .filter(|p| p.is_dir())
        .ok_or("No workspace folder is known for this session.")?;
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("list")
        .trim()
        .to_lowercase();
    match action.as_str() {
        "list" => Ok(list_text(&detect(root), root)),
        "problems" => Ok(crate::neuro_problems::problems_text(
            root,
            args.get("file").and_then(Value::as_str),
        )),
        "run" => {
            let tasks = detect(root);
            let task = match args
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(id) => find(&tasks, id)
                    .ok_or_else(|| format!("No task \"{id}\". {}", list_text(&tasks, root)))?,
                None => {
                    let group = args.get("group").and_then(Value::as_str).unwrap_or("build");
                    tasks
                        .iter()
                        .find(|t| t.is_default && t.group.as_deref() == Some(group))
                        .ok_or_else(|| {
                            format!("No {group} task detected. {}", list_text(&tasks, root))
                        })?
                }
            };
            let max_chars = args
                .get("max_chars")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(6000)
                .clamp(1000, 30_000);
            let mut prelude = String::new();
            for dep in &task.depends_on {
                let Some(d) = find(&tasks, dep) else {
                    prelude.push_str(&format!("(dependency \"{dep}\" not found, skipped)\n"));
                    continue;
                };
                if d.background {
                    prelude.push_str(&format!(
                        "(background dependency {} started separately is assumed running)\n",
                        d.id
                    ));
                    continue;
                }
                let (job, text) =
                    neuro_jobs::run_for_tool(spec_for(d, root, None), false, args, max_chars / 2)?;
                prelude.push_str(&text);
                if job.exit_code().is_some_and(|c| c != 0) {
                    return Ok(format!(
                        "{prelude}Dependency {} failed; {} was not run.",
                        d.id, task.id
                    ));
                }
            }
            let background = match args.get("mode").and_then(Value::as_str) {
                Some(m) => m.eq_ignore_ascii_case("background"),
                None => task.background,
            };
            let extra = args
                .get("args")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let (_, text) =
                neuro_jobs::run_for_tool(spec_for(task, root, extra), background, args, max_chars)?;
            Ok(format!(
                "{prelude}Task {} ({})\n{text}",
                task.id,
                short(&task.command, 120)
            ))
        }
        other => Err(format!(
            "Unknown action {other}. Use list, run or problems."
        )),
    }
}

fn spec_for(task: &TaskDef, root: &Path, extra: Option<&str>) -> StartSpec {
    StartSpec {
        command: match extra {
            Some(e) => format!("{} {e}", task.command),
            None => task.command.clone(),
        },
        cwd: task.cwd.clone(),
        root: root.to_path_buf(),
        label: Some(task.id.clone()),
        shell: None,
        env: task.env.clone(),
        task: Some(task.id.clone()),
        matchers: task.matchers.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(label: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("bb-tasks-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn detects_npm_cargo_and_tasks_json() {
        let root = temp("detect");
        std::fs::write(root.join("package.json"), r#"{"scripts":{"build":"tsc -b && vite build","dev":"vite","test":"vitest run","prebuild":"echo"}}"#).unwrap();
        std::fs::write(root.join("pnpm-lock.yaml"), "").unwrap();
        std::fs::create_dir_all(root.join("src-tauri")).unwrap();
        std::fs::write(root.join("src-tauri/Cargo.toml"), "[package]\nname='x'").unwrap();
        std::fs::write(root.join("src-tauri/tauri.conf.json"), "{}").unwrap();
        std::fs::create_dir_all(root.join(".vscode")).unwrap();
        std::fs::write(
            root.join(".vscode/tasks.json"),
            r#"{ // comment
              "version": "2.0.0",
              "tasks": [
                { "label": "Build All", "type": "shell", "command": "pnpm", "args": ["build"], "group": { "kind": "build", "isDefault": true }, "problemMatcher": ["$tsc"] },
              ]
            }"#,
        )
        .unwrap();
        let tasks = detect(&root);
        let ids: Vec<&str> = tasks.iter().map(|t| t.id.as_str()).collect();
        assert!(ids.contains(&"tasks: Build All"), "{ids:?}");
        assert!(ids.contains(&"pnpm: build"), "{ids:?}");
        assert!(!ids.iter().any(|i| i.ends_with("prebuild")), "{ids:?}");
        assert!(ids.contains(&"cargo: src-tauri/check"), "{ids:?}");
        assert!(ids.contains(&"tauri: build"), "{ids:?}");
        let dev = tasks.iter().find(|t| t.id == "pnpm: dev").unwrap();
        assert!(dev.background);
        let default_build = tasks
            .iter()
            .find(|t| t.is_default && t.group.as_deref() == Some("build"))
            .unwrap();
        assert_eq!(default_build.id, "tasks: Build All");
        assert_eq!(default_build.matchers, vec![Matcher::Tsc]);
        assert_eq!(
            find(&tasks, "build all").map(|t| t.id.as_str()),
            Some("tasks: Build All")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn substitutes_variables() {
        let root = Path::new("/w");
        std::env::set_var("BB_TASK_TEST", "x1");
        assert_eq!(
            substitute("${workspaceFolder}/a ${env:BB_TASK_TEST}", root),
            "/w/a x1"
        );
    }
}
