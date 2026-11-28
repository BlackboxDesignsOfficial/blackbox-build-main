//! Project profiles: a structural fingerprint of each workspace (its languages,
//! frameworks and engines, build tools and top-level layout), so recall can
//! rank what other projects taught by how much those projects resemble this
//! one, and a training set by how much its examples resemble it.
//!
//! Profiles live in `{app data}/project-profiles.json`, keyed like memory's
//! `project` field (the folder name, lowercased), plus `pack:<name>` for the
//! source folder of a training set. A folder is profiled at most every ten
//! minutes per process. Similarity is the weighted Jaccard of two profiles.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Feature → weight (`lang:rust`, `fw:react`, `engine:godot`, `dep:serde`, `dir:src`, …).
pub type Features = BTreeMap<String, f32>;

const MAX_FILES: usize = 4000;
const MAX_DEPTH: usize = 6;
const REFRESH: Duration = Duration::from_secs(600);
const MAX_DEPS: usize = 60;
const MAX_DIRS: usize = 15;
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "bin",
    "obj",
    "venv",
    "__pycache__",
    "vendor",
    "coverage",
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Profile {
    #[serde(default)]
    path: String,
    #[serde(default)]
    features: Features,
    #[serde(default)]
    updated: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct ProfileFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    projects: BTreeMap<String, Profile>,
}

/* ------------------------------------------------------------------ */
/* Fingerprint                                                         */
/* ------------------------------------------------------------------ */

fn language(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "ts" | "tsx" | "mts" | "cts" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "rs" => "rust",
        "py" | "pyw" => "python",
        "lua" | "luau" => "lua",
        "gd" | "gdshader" => "gdscript",
        "cs" => "csharp",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => "cpp",
        "go" => "go",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "rb" => "ruby",
        "php" => "php",
        "swift" => "swift",
        "dart" => "dart",
        "html" | "htm" => "html",
        "css" | "scss" | "sass" | "less" => "css",
        "vue" => "vue",
        "svelte" => "svelte",
        "sh" | "bash" | "ps1" | "psm1" | "bat" | "cmd" => "shell",
        "sql" => "sql",
        "glsl" | "hlsl" | "wgsl" | "frag" | "vert" => "shader",
        _ => return None,
    })
}

/// Dependencies that say what kind of project this is (weighted above the others).
fn framework(dep: &str) -> Option<&'static str> {
    Some(match dep {
        "react" | "react-dom" => "react",
        "vue" => "vue",
        "svelte" | "@sveltejs/kit" => "svelte",
        "@angular/core" => "angular",
        "next" => "next",
        "nuxt" => "nuxt",
        "vite" => "vite",
        "webpack" => "webpack",
        "electron" => "electron",
        "@tauri-apps/api" | "@tauri-apps/cli" | "tauri" | "tauri-build" => "tauri",
        "express" | "fastify" | "koa" | "hono" => "node-server",
        "phaser" => "phaser",
        "three" => "three",
        "pixi.js" => "pixi",
        "@babylonjs/core" | "babylonjs" => "babylon",
        "tailwindcss" => "tailwind",
        "bevy" => "bevy",
        "macroquad" | "ggez" => "rust-game",
        "axum" | "actix-web" | "rocket" | "warp" => "rust-web",
        "egui" | "eframe" | "iced" => "rust-gui",
        "wgpu" => "wgpu",
        "django" => "django",
        "flask" => "flask",
        "fastapi" => "fastapi",
        "pygame" => "pygame",
        "torch" | "tensorflow" | "jax" => "ml",
        "numpy" | "pandas" => "data",
        _ => return None,
    })
}

/// Files and folders that name an engine or a kind of project by their presence.
fn marker(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    Some(match n.as_str() {
        "project.godot" => "engine:godot",
        "default.project.json" | "wally.toml" | "aftman.toml" | "selene.toml" => "engine:roblox",
        "projectversion.txt" => "engine:unity",
        "cmakelists.txt" => "tool:cmake",
        "makefile" => "tool:make",
        "cleo" => "engine:gta-cleo",
        _ if n.ends_with(".uproject") => "engine:unreal",
        _ if n.ends_with(".csproj") || n.ends_with(".sln") => "tool:dotnet",
        _ if n.ends_with(".user.js") => "kind:userscript",
        _ if n.ends_with(".ct") || n.ends_with(".cetrainer") => "engine:cheat-engine",
        _ if n.ends_with(".rbxlx") || n.ends_with(".rbxl") => "engine:roblox",
        _ => return None,
    })
}

fn dependency_name(raw: &str) -> Option<String> {
    let name = raw
        .trim()
        .trim_matches(['"', '\''])
        .split(['=', '<', '>', '!', '~', ';', '[', ' ', '^', ','])
        .next()?
        .trim()
        .to_ascii_lowercase();
    let ok = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.@/".contains(c));
    ok.then_some(name)
}

/// Dependency names declared in a manifest (package.json, Cargo.toml, requirements.txt, pyproject.toml, go.mod).
fn manifest_deps(file: &str, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    match file {
        "package.json" => {
            if let Ok(serde_json::Value::Object(root)) =
                serde_json::from_str::<serde_json::Value>(text)
            {
                for section in ["dependencies", "devDependencies", "peerDependencies"] {
                    if let Some(serde_json::Value::Object(deps)) = root.get(section) {
                        out.extend(deps.keys().map(|k| k.to_ascii_lowercase()));
                    }
                }
            }
        }
        "cargo.toml" | "pyproject.toml" => {
            let mut in_deps = false;
            let mut in_list = false;
            for line in text.lines() {
                let t = line.trim();
                if t.starts_with('[') {
                    let header = t.trim_matches(['[', ']']).to_ascii_lowercase();
                    in_deps =
                        header.ends_with("dependencies") || header.ends_with("dev-dependencies");
                    if let Some(dep) = header.strip_prefix("dependencies.") {
                        out.extend(dependency_name(dep));
                    }
                    in_list = false;
                    continue;
                }
                if t.starts_with("dependencies") && t.contains('[') {
                    in_list = true;
                }
                if in_list {
                    for part in t.split('"').skip(1).step_by(2) {
                        out.extend(dependency_name(part));
                    }
                    if t.contains(']') {
                        in_list = false;
                    }
                    continue;
                }
                if in_deps && !t.starts_with('#') {
                    if let Some(key) = t.split(['=', '.']).next() {
                        out.extend(dependency_name(key));
                    }
                }
            }
        }
        "requirements.txt" => {
            for line in text.lines() {
                let t = line.trim();
                if !t.is_empty() && !t.starts_with('#') && !t.starts_with('-') {
                    out.extend(dependency_name(t));
                }
            }
        }
        "go.mod" => {
            for line in text.lines() {
                let t = line.trim().trim_start_matches("require").trim();
                if t.contains('.') && t.contains('/') {
                    if let Some(module) = t.split_whitespace().next() {
                        out.extend(module.rsplit('/').next().and_then(dependency_name));
                    }
                }
            }
        }
        _ => {}
    }
    out.sort();
    out.dedup();
    out
}

/// The fingerprint of a folder: languages by their share of the code files,
/// frameworks and engines, build tools, dependencies and top-level layout.
pub fn fingerprint(root: &Path) -> Features {
    let mut features = Features::new();
    let mut langs: HashMap<&'static str, usize> = HashMap::new();
    let mut code_files = 0usize;
    let mut seen = 0usize;
    let mut deps: Vec<String> = Vec::new();
    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::from([(root.to_path_buf(), 0)]);
    while let Some((dir, depth)) = queue.pop_front() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut names: Vec<(String, PathBuf, bool)> = entries
            .flatten()
            .map(|e| {
                let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
                (
                    e.file_name().to_string_lossy().into_owned(),
                    e.path(),
                    is_dir,
                )
            })
            .collect();
        names.sort();
        for (name, path, is_dir) in names {
            if name.starts_with('.') {
                continue;
            }
            if let Some(m) = marker(&name) {
                let w = if m.starts_with("tool:") { 0.5 } else { 1.2 };
                features.insert(m.to_string(), w);
            }
            if is_dir {
                let lower = name.to_ascii_lowercase();
                if SKIP_DIRS.contains(&lower.as_str()) {
                    continue;
                }
                if depth == 0
                    && features.keys().filter(|k| k.starts_with("dir:")).count() < MAX_DIRS
                {
                    features.insert(format!("dir:{lower}"), 0.2);
                }
                if depth < MAX_DEPTH {
                    queue.push_back((path, depth + 1));
                }
                continue;
            }
            seen += 1;
            if seen > MAX_FILES {
                queue.clear();
                break;
            }
            let lower = name.to_ascii_lowercase();
            if depth <= 2
                && matches!(
                    lower.as_str(),
                    "package.json"
                        | "cargo.toml"
                        | "requirements.txt"
                        | "pyproject.toml"
                        | "go.mod"
                )
            {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    deps.extend(manifest_deps(&lower, &text));
                }
            }
            if depth == 0 && lower == "index.html" {
                features.insert("kind:web-page".into(), 0.6);
            }
            if depth <= 1 && lower == "manifest.json" {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    if text.contains("\"manifest_version\"") {
                        features.insert("kind:browser-extension".into(), 1.2);
                    }
                }
            }
            if let Some(lang) = lower.rsplit_once('.').and_then(|(_, ext)| language(ext)) {
                *langs.entry(lang).or_default() += 1;
                code_files += 1;
            }
        }
    }
    if code_files > 0 {
        for (lang, n) in langs {
            let share = n as f32 / code_files as f32;
            if share >= 0.03 {
                features.insert(format!("lang:{lang}"), share.sqrt());
            }
        }
    }
    deps.sort();
    deps.dedup();
    for dep in deps.iter().take(MAX_DEPS) {
        if let Some(fw) = framework(dep) {
            features.insert(format!("fw:{fw}"), 1.0);
        }
        features.insert(format!("dep:{dep}"), 0.3);
    }
    features
}

/// Weighted Jaccard similarity of two fingerprints (0 = nothing shared, 1 = the same).
pub fn similarity(a: &Features, b: &Features) -> f32 {
    let mut shared = 0.0f32;
    let mut union = 0.0f32;
    for (k, wa) in a {
        let wb = b.get(k).copied().unwrap_or(0.0);
        shared += wa.min(wb);
        union += wa.max(wb);
    }
    for (k, wb) in b {
        if !a.contains_key(k) {
            union += wb;
        }
    }
    if union <= f32::EPSILON {
        0.0
    } else {
        (shared / union).clamp(0.0, 1.0)
    }
}

/// How much a lesson from another project, or from a training set, counts in this
/// one, by how much that project (or the set's examples) resembles this one.
/// Solutions and failures are the most project-specific, so they move the most.
pub fn cross_project_factor(kind: &str, similarity: f32, pack: bool) -> f64 {
    let s = f64::from(similarity.clamp(0.0, 1.0));
    if !pack && matches!(kind, "solution" | "failure") {
        0.7 + 0.5 * s
    } else {
        0.85 + 0.35 * s
    }
}

/* ------------------------------------------------------------------ */
/* Store                                                               */
/* ------------------------------------------------------------------ */

fn store_file() -> PathBuf {
    crate::paths::app_data_root().join("project-profiles.json")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

struct Cache {
    file: ProfileFile,
    mtime: Option<SystemTime>,
    /// Folder → when this process last profiled it.
    fresh: HashMap<String, Instant>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn with_cache<R>(f: impl FnOnce(&mut Cache) -> R) -> R {
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let mtime = std::fs::metadata(store_file())
        .and_then(|m| m.modified())
        .ok();
    let reload = guard.as_ref().is_none_or(|c| c.mtime != mtime);
    if reload {
        let file = std::fs::read_to_string(store_file())
            .ok()
            .and_then(|t| serde_json::from_str::<ProfileFile>(&t).ok())
            .unwrap_or_default();
        let fresh = guard.take().map(|c| c.fresh).unwrap_or_default();
        *guard = Some(Cache { file, mtime, fresh });
    }
    f(guard.as_mut().expect("profile cache"))
}

fn save(cache: &mut Cache) {
    let path = store_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    cache.file.version = 1;
    let Ok(text) = serde_json::to_string_pretty(&cache.file) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
        cache.mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    }
}

/// Profile `folder` under `key` (unless this process did so in the last ten minutes) and remember it.
pub fn observe_as(folder: &Path, key: &str) -> Option<Features> {
    let key = key.trim().to_lowercase();
    if key.is_empty() || !folder.is_dir() {
        return None;
    }
    let shown = folder.to_string_lossy().into_owned();
    let cached = with_cache(|c| {
        let recent = c.fresh.get(&shown).is_some_and(|t| t.elapsed() < REFRESH);
        if recent {
            c.file.projects.get(&key).map(|p| p.features.clone())
        } else {
            None
        }
    });
    if cached.is_some() {
        return cached;
    }
    let features = fingerprint(folder);
    with_cache(|c| {
        c.fresh.insert(shown.clone(), Instant::now());
        let changed = c
            .file
            .projects
            .get(&key)
            .is_none_or(|p| p.features != features || p.path != shown);
        if changed {
            c.file.projects.insert(
                key.clone(),
                Profile {
                    path: shown.clone(),
                    features: features.clone(),
                    updated: now_ms(),
                },
            );
            save(c);
        }
    });
    Some(features)
}

/// Drop a remembered project or training-set profile (`pack:<name>`).
pub fn forget(key: &str) {
    let key = key.trim().to_lowercase();
    if key.is_empty() {
        return;
    }
    with_cache(|c| {
        if c.file.projects.remove(&key).is_some() {
            save(c);
        }
    });
}

/// Profile a project folder under memory's key for it (the folder name).
pub fn observe(path: &str) -> Option<String> {
    let key = crate::neuro_memory::project_key(path)?.to_lowercase();
    observe_as(Path::new(path.trim()), &key).map(|_| key)
}

/// How much every other remembered project and training set resembles the
/// project at `path` (0–1, keyed like memory: folder name or `pack:<name>`).
pub fn similarities_for_path(path: &str) -> HashMap<String, f32> {
    let Some(key) = observe(path) else {
        return HashMap::new();
    };
    with_cache(|c| {
        let Some(me) = c.file.projects.get(&key) else {
            return HashMap::new();
        };
        c.file
            .projects
            .iter()
            .filter(|(k, _)| **k != key)
            .map(|(k, p)| (k.clone(), similarity(&me.features, &p.features)))
            .collect()
    })
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Similar {
    pub key: String,
    pub similarity: f32,
    pub training_set: bool,
}

/// The projects and training sets most like this one (Overview tab).
#[tauri::command]
pub async fn neuro_project_similar(project: String) -> Result<Vec<Similar>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut out: Vec<Similar> = similarities_for_path(&project)
            .into_iter()
            .filter(|(_, s)| *s >= 0.2)
            .map(|(k, s)| Similar {
                training_set: k.starts_with("pack:"),
                key: k.trim_start_matches("pack:").to_string(),
                similarity: (s * 100.0).round() / 100.0,
            })
            .collect();
        out.sort_by(|a, b| b.similarity.total_cmp(&a.similarity));
        out.truncate(8);
        out
    })
    .await
    .map_err(|e| format!("project profile failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bb-profile-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn similar_projects_score_high_and_unrelated_ones_low() {
        let shop = temp("shop");
        write(
            &shop,
            "package.json",
            r#"{"dependencies":{"react":"18","react-dom":"18"},"devDependencies":{"vite":"5","typescript":"5"}}"#,
        );
        write(&shop, "src/App.tsx", "export {}");
        write(&shop, "src/cart.ts", "export {}");
        write(&shop, "src/styles.css", "a{}");
        write(&shop, "node_modules/react/index.js", "x");
        let admin = temp("admin");
        write(
            &admin,
            "package.json",
            r#"{"dependencies":{"react":"18","react-dom":"18","zustand":"4"},"devDependencies":{"vite":"5"}}"#,
        );
        write(&admin, "src/main.tsx", "export {}");
        write(&admin, "src/users.ts", "export {}");
        let game = temp("game");
        write(&game, "Cargo.toml", "[package]\nname = \"g\"\n\n[dependencies]\nbevy = \"0.14\"\nserde = { version = \"1\" }\n");
        write(&game, "src/main.rs", "fn main() {}");
        write(&game, "assets/player.png", "png");

        let (a, b, c) = (fingerprint(&shop), fingerprint(&admin), fingerprint(&game));
        assert!(
            a.contains_key("fw:react")
                && a.contains_key("fw:vite")
                && a.contains_key("lang:typescript")
        );
        assert!(
            !a.keys().any(|k| k.contains("node_modules")),
            "build folders are skipped"
        );
        assert!(
            c.contains_key("fw:bevy") && c.contains_key("dep:serde") && c.contains_key("lang:rust")
        );
        let near = similarity(&a, &b);
        let far = similarity(&a, &c);
        assert!(near > 0.5, "{near}");
        assert!(far < 0.15, "{far}");
        assert!((similarity(&a, &a) - 1.0).abs() < 1e-6);
        for d in [shop, admin, game] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn manifests_and_markers_name_the_stack() {
        assert_eq!(
            manifest_deps(
                "requirements.txt",
                "Flask>=2\n# c\npygame==2.5\n-r other.txt\n"
            ),
            vec!["flask", "pygame"]
        );
        assert_eq!(
            manifest_deps(
                "pyproject.toml",
                "[project]\ndependencies = [\n  \"fastapi>=0.1\",\n  \"numpy\"\n]\n"
            ),
            vec!["fastapi", "numpy"]
        );
        assert_eq!(
            manifest_deps(
                "go.mod",
                "module x\n\nrequire (\n\tgithub.com/gin-gonic/gin v1.9.1\n)\n"
            ),
            vec!["gin"]
        );
        assert_eq!(marker("project.godot"), Some("engine:godot"));
        assert_eq!(marker("CLEO"), Some("engine:gta-cleo"));
        assert_eq!(marker("Tables.CT"), Some("engine:cheat-engine"));
    }

    #[test]
    fn other_projects_count_by_resemblance() {
        assert!(cross_project_factor("solution", 1.0, false) > 1.15);
        assert!(cross_project_factor("solution", 0.0, false) < 0.75);
        assert!(
            cross_project_factor("rule", 0.0, false) > cross_project_factor("solution", 0.0, false)
        );
        assert!((cross_project_factor("insight", 0.5, true) - 1.025).abs() < 1e-9);
    }
}
