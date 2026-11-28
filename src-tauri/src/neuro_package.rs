//! `neuro_package`: desktop installers for web apps with Tauri 2, for the
//! Coding Agent. Web apps (Vite, React, Vue, Svelte, Angular, plain HTML/JS…)
//! get a minimal Tauri wrapper; existing Tauri apps are built as they are.
//!
//! - `check`: the toolchain (Node + package manager, Rust, MSVC on Windows,
//!   WebView2, Tauri CLI, cached NSIS / WiX) and how to get what is missing.
//! - `plan`: what kind of project this is and what `scaffold` / `build` would
//!   do. Writes nothing.
//! - `scaffold`: add `src-tauri/` (Cargo.toml, build.rs, main.rs, lib.rs,
//!   tauri.conf.json, capabilities, icons from an image or a generated one).
//!   Never overwrites a file unless `force`.
//! - `icons`: (re)generate the icon set (PNG, ICO, ICNS) from an image.
//! - `build`: `tauri build` as a background job (NSIS setup.exe + MSI on
//!   Windows, .app/.dmg on macOS, .deb/.AppImage on Linux) with Rust, TS and
//!   MSBuild problem matchers.
//! - `status`: the build's progress, the installers it produced, and hints
//!   for well-known failures.
//!
//! A static site in the project folder itself is copied into `.tauri-web/`
//! by the generated build.rs before every build (Tauri embeds a whole folder,
//! and the project folder also holds `src-tauri/target`).

use std::collections::HashSet;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use image::{imageops::FilterType, Rgba, RgbaImage};
use serde_json::{json, Value};

use crate::neuro_jobs::{self, StartSpec};
use crate::neuro_matchers::Matcher;

const TASK: &str = "package: build";
const NO_WORKSPACE: &str = "No workspace folder is known for this session.";
const STATIC_COPY: &str = ".tauri-web";
const SITE_DIRS: &[&str] = &[
    "public", "www", "web", "site", "app", "src", "docs", "html", "static",
];
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

/* ------------------------------------------------------------------ */
/* Helpers                                                             */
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

fn bool_arg(args: &Value, key: &str) -> bool {
    args.get(key)
        .and_then(|v| {
            v.as_bool()
                .or_else(|| v.as_str().map(|s| s.eq_ignore_ascii_case("true")))
        })
        .unwrap_or(false)
}

fn read_json(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&crate::neuro_verify::strip_jsonc(&text)).ok()
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .map(|r| r.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| p.to_string_lossy().replace('\\', "/"))
}

fn fnv(s: &str) -> u64 {
    crate::neuro_vectors::fnv64(&[s.as_bytes()])
}

/// `my_cool-App 2` → `my-cool-app-2`.
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "app".into()
    } else if out.starts_with(|c: char| c.is_ascii_digit()) {
        format!("app-{out}")
    } else {
        out
    }
}

fn title_case(slug: &str) -> String {
    slug.split(['-', '_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A version MSI accepts: numeric `major.minor.patch`, major/minor ≤ 255, patch ≤ 65535.
pub fn msi_version(raw: &str) -> String {
    let core = raw
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()
        .unwrap_or("");
    let mut parts: Vec<u64> = core
        .split('.')
        .map(|p| {
            p.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        })
        .collect();
    parts.resize(3, 0);
    let (a, b, c) = (parts[0].min(255), parts[1].min(255), parts[2].min(65_535));
    if a == 0 && b == 0 && c == 0 {
        "0.1.0".into()
    } else {
        format!("{a}.{b}.{c}")
    }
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

fn run_script(pm: &str, script: &str) -> String {
    match pm {
        "npm" => format!("npm run {script}"),
        other => format!("{other} run {script}"),
    }
}

/// First line a program prints, or None when it is missing / fails / hangs.
fn probe(program: &str, args: &[&str]) -> Option<String> {
    let exe = which::which(program).ok()?;
    let mut cmd = Command::new(exe);
    crate::process_util::apply_cli_env_std(&mut cmd);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                if let Some(mut s) = child.stdout.take() {
                    let _ = s.read_to_string(&mut out);
                }
                if !status.success() {
                    return None;
                }
                return out
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .map(str::to_string);
            }
            Ok(None) if started.elapsed() > PROBE_TIMEOUT => {
                let _ = child.kill();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
            Err(_) => return None,
        }
    }
}

/* ------------------------------------------------------------------ */
/* What kind of project                                                */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone)]
enum Project {
    /// An existing Tauri app: its config, and the folder the CLI runs in.
    Tauri {
        conf: PathBuf,
        app: PathBuf,
    },
    /// A web app with a build step.
    Bundled {
        app: PathBuf,
        pm: &'static str,
        framework: &'static str,
        dist: String,
        build_script: String,
        dev_url: Option<String>,
        dev_script: Option<String>,
        warning: Option<String>,
    },
    /// Plain files: the folder that holds index.html.
    Static {
        app: PathBuf,
        site: PathBuf,
    },
    Unknown {
        app: PathBuf,
    },
}

fn find_tauri_conf(app: &Path) -> Option<PathBuf> {
    [
        "src-tauri/tauri.conf.json",
        "src-tauri/tauri.conf.json5",
        "src-tauri/Tauri.toml",
        "tauri.conf.json",
        "tauri.conf.json5",
        "Tauri.toml",
    ]
    .iter()
    .map(|c| app.join(c))
    .find(|p| p.is_file())
}

fn tauri_app_dir(conf: &Path) -> PathBuf {
    let dir = conf.parent().unwrap_or(Path::new("."));
    if dir.file_name().is_some_and(|n| n == "src-tauri") {
        dir.parent().unwrap_or(dir).to_path_buf()
    } else {
        dir.to_path_buf()
    }
}

fn deps_of(pkg: &Value) -> HashSet<String> {
    let mut out = HashSet::new();
    for key in ["dependencies", "devDependencies"] {
        if let Some(map) = pkg.get(key).and_then(Value::as_object) {
            out.extend(map.keys().cloned());
        }
    }
    out
}

fn first_file(dir: &Path, names: &[&str]) -> Option<String> {
    names
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file())
        .and_then(|p| std::fs::read_to_string(p).ok())
}

fn capture(text: &str, pattern: &str) -> Option<String> {
    regex::Regex::new(pattern)
        .ok()?
        .captures(text)?
        .get(1)
        .map(|m| m.as_str().to_string())
}

fn detect(app: &Path, root: &Path) -> Project {
    if let Some(conf) = find_tauri_conf(app) {
        let app_dir = tauri_app_dir(&conf);
        return Project::Tauri { conf, app: app_dir };
    }
    let pkg = read_json(&app.join("package.json"));
    let scripts = pkg
        .as_ref()
        .and_then(|p| p.get("scripts"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let build_script = ["build", "generate", "export"]
        .iter()
        .find(|s| scripts.contains_key(**s))
        .map(|s| s.to_string());
    if let (Some(pkg), Some(build_script)) = (pkg.as_ref(), build_script) {
        let pm = package_manager(app, root);
        let deps = deps_of(pkg);
        let dev_script = ["dev", "start", "serve"]
            .iter()
            .find(|s| scripts.contains_key(**s))
            .map(|s| s.to_string());
        let vite_cfg = first_file(
            app,
            &[
                "vite.config.ts",
                "vite.config.js",
                "vite.config.mjs",
                "vite.config.mts",
                "vite.config.cjs",
            ],
        );
        let port_in = |cfg: &Option<String>| {
            cfg.as_deref()
                .and_then(|t| capture(t, r"port\s*:\s*(\d{2,5})"))
        };
        let (framework, dist, port, warning): (
            &'static str,
            String,
            Option<String>,
            Option<String>,
        ) = if deps.contains("@angular/core") {
            let out = read_json(&app.join("angular.json")).and_then(|a| {
                let projects = a.get("projects")?.as_object()?;
                let (name, p) = projects.iter().next()?;
                let build = p.pointer("/architect/build")?;
                let builder = build.get("builder").and_then(Value::as_str).unwrap_or("");
                let base = match build.pointer("/options/outputPath") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Object(o)) => o
                        .get("base")
                        .and_then(Value::as_str)
                        .unwrap_or("dist")
                        .to_string(),
                    _ => format!("dist/{name}"),
                };
                Some(if builder.ends_with(":application") {
                    format!("{base}/browser")
                } else {
                    base
                })
            });
            (
                "Angular",
                out.unwrap_or_else(|| "dist".into()),
                Some("4200".into()),
                None,
            )
        } else if deps.contains("next") {
            let cfg = first_file(
                app,
                &["next.config.js", "next.config.mjs", "next.config.ts"],
            )
            .unwrap_or_default();
            let exported = regex::Regex::new(r#"output\s*:\s*['"]export['"]"#)
                .map(|r| r.is_match(&cfg))
                .unwrap_or(false);
            let warn = (!exported).then(|| "Next.js only writes static files with output: 'export' in next.config — add it before building the desktop app.".to_string());
            ("Next.js", "out".into(), Some("3000".into()), warn)
        } else if deps.contains("@sveltejs/kit") {
            let warn = (!deps.contains("@sveltejs/adapter-static"))
                .then(|| "SvelteKit needs @sveltejs/adapter-static (fallback: 'index.html') for a desktop build.".to_string());
            ("SvelteKit", "build".into(), Some("5173".into()), warn)
        } else if deps.contains("nuxt") {
            (
                "Nuxt",
                ".output/public".into(),
                Some("3000".into()),
                (!scripts.contains_key("generate")).then(|| {
                    "Nuxt needs `nuxt generate` (a generate script) for static files.".to_string()
                }),
            )
        } else if deps.contains("astro") {
            ("Astro", "dist".into(), Some("4321".into()), None)
        } else if deps.contains("react-scripts") {
            (
                "Create React App",
                "build".into(),
                Some("3000".into()),
                None,
            )
        } else if deps.contains("vite") || vite_cfg.is_some() {
            let out = vite_cfg
                .as_deref()
                .and_then(|t| capture(t, r#"outDir\s*:\s*['"`]([^'"`]+)['"`]"#))
                .unwrap_or_else(|| "dist".into());
            (
                "Vite",
                out,
                port_in(&vite_cfg).or_else(|| Some("5173".into())),
                None,
            )
        } else if deps.contains("parcel") {
            ("Parcel", "dist".into(), Some("1234".into()), None)
        } else if deps.contains("webpack") {
            (
                "webpack",
                "dist".into(),
                deps.contains("webpack-dev-server").then(|| "8080".into()),
                None,
            )
        } else {
            ("web app", "dist".into(), None, None)
        };
        let build_script = if framework == "Nuxt" && scripts.contains_key("generate") {
            "generate".to_string()
        } else {
            build_script
        };
        let dev_url = dev_script
            .as_ref()
            .and(port)
            .map(|p| format!("http://localhost:{p}"));
        return Project::Bundled {
            app: app.to_path_buf(),
            pm,
            framework,
            dist,
            build_script,
            dev_url,
            dev_script,
            warning,
        };
    }
    if app.join("index.html").is_file() {
        return Project::Static {
            app: app.to_path_buf(),
            site: app.to_path_buf(),
        };
    }
    for d in SITE_DIRS {
        let site = app.join(d);
        if site.join("index.html").is_file() {
            return Project::Static {
                app: app.to_path_buf(),
                site,
            };
        }
    }
    Project::Unknown {
        app: app.to_path_buf(),
    }
}

fn describe(p: &Project, root: &Path) -> String {
    match p {
        Project::Tauri { conf, app } => format!("an existing Tauri app ({}; runs in {})", rel(root, conf), shown_dir(root, app)),
        Project::Bundled { framework, dist, pm, build_script, .. } => format!("a {framework} app built with `{}` into {dist}/", run_script(pm, build_script)),
        Project::Static { site, .. } => format!("a static site ({}/index.html)", shown_dir(root, site)),
        Project::Unknown { .. } => "not a web app this tool recognises (no Tauri config, no package.json build script, no index.html)".into(),
    }
}

fn shown_dir(root: &Path, dir: &Path) -> String {
    let r = rel(root, dir);
    if r.is_empty() {
        ".".into()
    } else {
        r
    }
}

/* ------------------------------------------------------------------ */
/* Icons                                                               */
/* ------------------------------------------------------------------ */

fn hsl(h: f32, s: f32, l: f32) -> [f32; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h % 360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [r + m, g + m, b + m]
}

fn sd_round_rect(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

/// A clean default icon: a rounded tile in a colour taken from the app name,
/// with a white app-window glyph.
pub fn default_icon(name: &str, size: u32) -> RgbaImage {
    let s = size as f32;
    let hue = (fnv(name) % 360) as f32;
    let a = hsl(hue, 0.62, 0.56);
    let b = hsl((hue + 38.0) % 360.0, 0.70, 0.36);
    let (cx, cy) = (s / 2.0, s / 2.0);
    let (ww, wh, wr) = (s * 0.25, s * 0.20, s * 0.05);
    let stroke = s * 0.036;
    let win_cy = cy + s * 0.01;
    let bar_h = s * 0.085;
    let bar_cy = win_cy - wh + bar_h / 2.0;
    let mut img = RgbaImage::new(size, size);
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let tile =
                (0.5 - sd_round_rect(px, py, cx, cy, s * 0.44, s * 0.44, s * 0.20)).clamp(0.0, 1.0);
            if tile <= 0.0 {
                continue;
            }
            let t = ((px + py) / (2.0 * s)).clamp(0.0, 1.0);
            let mut col = [
                a[0] + (b[0] - a[0]) * t,
                a[1] + (b[1] - a[1]) * t,
                a[2] + (b[2] - a[2]) * t,
            ];
            let d_win = sd_round_rect(px, py, cx, win_cy, ww, wh, wr);
            let outline = (0.5 - (d_win.abs() - stroke / 2.0)).clamp(0.0, 1.0);
            let d_bar = sd_round_rect(px, py, cx, bar_cy, ww, bar_h / 2.0, 0.0).max(d_win);
            let bar = (0.5 - d_bar).clamp(0.0, 1.0);
            let glyph = outline.max(bar) * 0.96;
            for c in &mut col {
                *c += (1.0 - *c) * glyph;
            }
            let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            img.put_pixel(
                x,
                y,
                Rgba([to8(col[0]), to8(col[1]), to8(col[2]), to8(tile)]),
            );
        }
    }
    img
}

/// A square 1024 px base from a picture (padded, not cropped).
fn icon_base_from(path: &Path) -> Result<RgbaImage, String> {
    let img = image::open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    if w < 64 || h < 64 {
        return Err(format!(
            "{} is only {w}×{h}; use an image of at least 256×256 (1024×1024 is best).",
            path.display()
        ));
    }
    let side = w.max(h);
    let mut square = RgbaImage::new(side, side);
    image::imageops::overlay(
        &mut square,
        &img,
        i64::from((side - w) / 2),
        i64::from((side - h) / 2),
    );
    Ok(image::imageops::resize(
        &square,
        1024,
        1024,
        FilterType::Lanczos3,
    ))
}

fn resized(base: &RgbaImage, size: u32) -> RgbaImage {
    if base.width() == size {
        base.clone()
    } else {
        image::imageops::resize(base, size, size, FilterType::Lanczos3)
    }
}

fn png_bytes(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    image::DynamicImage::ImageRgba8(img.clone())
        .write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)
        .map_err(|e| format!("png: {e}"))?;
    Ok(buf)
}

/// 32-bit DIB for an ICO entry (bottom-up BGRA + AND mask).
fn dib_bytes(img: &RgbaImage) -> Vec<u8> {
    let (w, h) = img.dimensions();
    let mask_row = w.div_ceil(32) as usize * 4;
    let mut out = Vec::with_capacity(40 + (w * h * 4) as usize + mask_row * h as usize);
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&((h * 2) as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(w * h * 4 + mask_row as u32 * h).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]);
    for y in (0..h).rev() {
        for x in 0..w {
            let p = img.get_pixel(x, y).0;
            out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    for y in (0..h).rev() {
        let mut row = vec![0u8; mask_row];
        for x in 0..w {
            if img.get_pixel(x, y).0[3] < 128 {
                row[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        out.extend_from_slice(&row);
    }
    out
}

/// Windows icon: 16–64 px as DIB, 256 px as PNG (the way Tauri's own generator writes it).
pub fn ico_bytes(base: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut images: Vec<(u32, Vec<u8>)> = Vec::new();
    for size in [16u32, 24, 32, 48, 64, 256] {
        let img = resized(base, size);
        images.push((
            size,
            if size >= 256 {
                png_bytes(&img)?
            } else {
                dib_bytes(&img)
            },
        ));
    }
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len();
    for (size, data) in &images {
        let dim = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += data.len();
    }
    for (_, data) in images {
        out.extend_from_slice(&data);
    }
    Ok(out)
}

/// macOS icon: PNG entries for 128, 256, 512 and 1024 px.
pub fn icns_bytes(base: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    for (kind, size) in [
        (b"ic07", 128u32),
        (b"ic08", 256),
        (b"ic09", 512),
        (b"ic10", 1024),
    ] {
        let png = png_bytes(&resized(base, size))?;
        body.extend_from_slice(kind);
        body.extend_from_slice(&((png.len() + 8) as u32).to_be_bytes());
        body.extend_from_slice(&png);
    }
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend_from_slice(b"icns");
    out.extend_from_slice(&((body.len() + 8) as u32).to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// The icon files a Tauri app lists in `bundle.icon`.
fn icon_files(base: &RgbaImage) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    Ok(vec![
        ("32x32.png", png_bytes(&resized(base, 32))?),
        ("128x128.png", png_bytes(&resized(base, 128))?),
        ("128x128@2x.png", png_bytes(&resized(base, 256))?),
        ("icon.png", png_bytes(&resized(base, 512))?),
        ("icon.ico", ico_bytes(base)?),
        ("icon.icns", icns_bytes(base)?),
    ])
}

/// An image in the project good enough for an app icon (≥ 256 px).
fn project_icon(app: &Path) -> Option<PathBuf> {
    [
        "app-icon.png",
        "icon.png",
        "logo.png",
        "public/icon.png",
        "public/logo.png",
        "public/logo512.png",
        "public/android-chrome-512x512.png",
        "public/apple-touch-icon.png",
        "assets/icon.png",
        "assets/logo.png",
        "src/assets/logo.png",
        "static/logo.png",
    ]
    .iter()
    .map(|p| app.join(p))
    .find(|p| {
        p.is_file()
            && image::image_dimensions(p)
                .map(|(w, h)| w.min(h) >= 256)
                .unwrap_or(false)
    })
}

fn icon_base(
    args: &Value,
    root: &Path,
    app: &Path,
    name: &str,
) -> Result<(RgbaImage, String), String> {
    if let Some(icon) = str_arg(args, "icon") {
        let p = PathBuf::from(icon);
        let p = if p.is_absolute() { p } else { root.join(icon) };
        return Ok((icon_base_from(&p)?, format!("from {}", rel(root, &p))));
    }
    if let Some(p) = project_icon(app) {
        if let Ok(base) = icon_base_from(&p) {
            return Ok((base, format!("from {}", rel(root, &p))));
        }
    }
    Ok((
        default_icon(name, 1024),
        "generated (pass icon=<image> to use your own)".into(),
    ))
}

fn write_icons(dir: &Path, base: &RgbaImage, force: bool) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut written = Vec::new();
    for (file, bytes) in icon_files(base)? {
        let path = dir.join(file);
        if path.exists() && !force {
            continue;
        }
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        written.push(file.to_string());
    }
    Ok(written)
}

/* ------------------------------------------------------------------ */
/* Scaffold                                                            */
/* ------------------------------------------------------------------ */

struct Plan {
    name: String,
    slug: String,
    identifier: String,
    version: String,
    width: u64,
    height: u64,
    frontend_dist: String,
    dev_url: Option<String>,
    before_dev: Option<String>,
    before_build: Option<String>,
    /// Static site in the app folder itself: build.rs copies it into `.tauri-web/`.
    copy_site: bool,
    notes: Vec<String>,
}

fn plan_for(project: &Project, args: &Value) -> Result<Plan, String> {
    let app = match project {
        Project::Bundled { app, .. } | Project::Static { app, .. } => app.clone(),
        Project::Tauri { .. } => return Err("This is already a Tauri app; use action=build (action=icons to redo its icons).".into()),
        Project::Unknown { app } => {
            return Err(format!(
                "{} is not a web app this tool can wrap: no package.json build script and no index.html. Create the web app first, or pass path to its folder.",
                app.display()
            ))
        }
    };
    let pkg = read_json(&app.join("package.json"));
    let pkg_name = pkg
        .as_ref()
        .and_then(|p| p.get("productName").or_else(|| p.get("name")))
        .and_then(Value::as_str)
        .map(str::to_string);
    let folder = app
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "app".into());
    let name = str_arg(args, "name")
        .map(str::to_string)
        .unwrap_or_else(|| title_case(&slugify(pkg_name.as_deref().unwrap_or(&folder))));
    let slug = slugify(&name);
    let identifier = match str_arg(args, "identifier") {
        Some(id) => {
            let ok = id.split('.').count() >= 2
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
                && !id.ends_with(".app");
            if !ok {
                return Err(format!("identifier `{id}` must be reverse-DNS (com.example.myapp): letters, digits, hyphens and dots, not ending in .app."));
            }
            id.to_string()
        }
        None => format!("com.{slug}.desktop"),
    };
    let version = msi_version(
        str_arg(args, "version")
            .or_else(|| {
                pkg.as_ref()
                    .and_then(|p| p.get("version"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("0.1.0"),
    );
    let width = u64_arg(args, "width").unwrap_or(1200).clamp(320, 7680);
    let height = u64_arg(args, "height").unwrap_or(800).clamp(240, 4320);
    let mut notes = Vec::new();
    let plan = match project {
        Project::Bundled {
            pm,
            dist,
            build_script,
            dev_url,
            dev_script,
            warning,
            ..
        } => {
            if let Some(w) = warning {
                notes.push(w.clone());
            }
            let dist = str_arg(args, "frontend")
                .map(str::to_string)
                .unwrap_or_else(|| dist.clone());
            let dev_url = str_arg(args, "dev_url")
                .map(str::to_string)
                .or_else(|| dev_url.clone());
            let before_dev = match (&dev_url, dev_script) {
                (Some(_), Some(script)) => Some(run_script(pm, script)),
                _ => Some(run_script(pm, build_script)),
            };
            if dev_url.is_none() {
                notes.push("No dev server URL found: `tauri dev` shows the built files (pass dev_url to use your dev server).".into());
            }
            Plan {
                frontend_dist: format!(
                    "../{}",
                    dist.trim_start_matches("./").trim_end_matches('/')
                ),
                dev_url,
                before_dev,
                before_build: Some(run_script(pm, build_script)),
                copy_site: false,
                name,
                slug,
                identifier,
                version,
                width,
                height,
                notes,
            }
        }
        Project::Static { app, site } => {
            let copy_site = site == app;
            if copy_site {
                notes.push(format!(
                    "The site sits in the project folder itself, so the generated build.rs copies it into {STATIC_COPY}/ before every build (Tauri embeds a whole folder). `tauri dev` shows that copy: restart it after editing the site, or keep the site in a folder such as www/."
                ));
            }
            Plan {
                frontend_dist: if copy_site {
                    format!("../{STATIC_COPY}")
                } else {
                    format!("../{}", rel(app, site))
                },
                dev_url: None,
                before_dev: None,
                before_build: None,
                copy_site,
                name,
                slug,
                identifier,
                version,
                width,
                height,
                notes,
            }
        }
        _ => unreachable!("handled above"),
    };
    Ok(plan)
}

fn cargo_toml(plan: &Plan, standalone: bool) -> String {
    let lib = format!("{}_lib", plan.slug.replace('-', "_"));
    let mut out = format!(
        r#"[package]
name = "{slug}"
version = "{version}"
description = "{name}"
edition = "2021"

[lib]
# `_lib` keeps the library name apart from the binary on Windows.
name = "{lib}"
crate-type = ["staticlib", "cdylib", "rlib"]

[build-dependencies]
tauri-build = {{ version = "2", features = [] }}

[dependencies]
tauri = {{ version = "2", features = [] }}

# Smaller installers (Tauri's recommended release settings).
[profile.release]
codegen-units = 1
lto = true
opt-level = "s"
panic = "abort"
strip = true
"#,
        slug = plan.slug,
        version = plan.version,
        name = plan.name.replace('"', "'"),
    );
    if standalone {
        out.push_str("\n# Not part of the enclosing Cargo workspace.\n[workspace]\n");
    }
    out
}

const BUILD_RS_PLAIN: &str = "fn main() {\n    tauri_build::build()\n}\n";

const BUILD_RS_COPY: &str = r#"//! The web app lives in the project folder itself. Tauri embeds one whole
//! folder (`frontendDist`), and the project folder also holds src-tauri and
//! its build output, so the site is copied into ../.tauri-web first.

use std::path::Path;

/// Top-level entries that are not part of the site.
const SKIP: &[&str] = &["src-tauri", "node_modules", "target", ".tauri-web", "package.json", "package-lock.json", "pnpm-lock.yaml", "yarn.lock"];

fn wanted(name: &str, top: bool) -> bool {
    if name.starts_with('.') || name == "node_modules" {
        return false;
    }
    if top {
        let lower = name.to_ascii_lowercase();
        return !SKIP.contains(&name) && !lower.ends_with(".md") && !lower.starts_with("license");
    }
    true
}

fn copy_dir(from: &Path, to: &Path, top: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !wanted(&name, top) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            copy_dir(&path, &to.join(&name), false)?;
        } else {
            std::fs::copy(&path, to.join(&name))?;
        }
    }
    Ok(())
}

fn main() {
    let site = Path::new("..");
    let copy = Path::new("../.tauri-web");
    let _ = std::fs::remove_dir_all(copy);
    copy_dir(site, copy, true).expect("copy the web app into .tauri-web");
    for entry in std::fs::read_dir(site).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if wanted(&name, true) {
            println!("cargo:rerun-if-changed=../{name}");
        }
    }
    tauri_build::build()
}
"#;

/// Same rules as BUILD_RS_COPY, so the folder exists before the first build.
fn copy_site(from: &Path, to: &Path, top: bool) -> std::io::Result<usize> {
    const SKIP: &[&str] = &[
        "src-tauri",
        "node_modules",
        "target",
        STATIC_COPY,
        "package.json",
        "package-lock.json",
        "pnpm-lock.yaml",
        "yarn.lock",
    ];
    std::fs::create_dir_all(to)?;
    let mut n = 0;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        if name.starts_with('.')
            || name == "node_modules"
            || (top
                && (SKIP.contains(&name.as_str())
                    || lower.ends_with(".md")
                    || lower.starts_with("license")))
        {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            n += copy_site(&path, &to.join(&name), false)?;
        } else {
            std::fs::copy(&path, to.join(&name))?;
            n += 1;
        }
    }
    Ok(n)
}

fn tauri_conf(plan: &Plan) -> Value {
    let mut build = serde_json::Map::new();
    build.insert("frontendDist".into(), json!(plan.frontend_dist));
    if let Some(u) = &plan.dev_url {
        build.insert("devUrl".into(), json!(u));
    }
    if let Some(c) = &plan.before_dev {
        build.insert("beforeDevCommand".into(), json!(c));
    }
    if let Some(c) = &plan.before_build {
        build.insert("beforeBuildCommand".into(), json!(c));
    }
    json!({
        "$schema": "https://schema.tauri.app/config/2",
        "productName": plan.name,
        "version": plan.version,
        "identifier": plan.identifier,
        "build": Value::Object(build),
        "app": {
            "windows": [{ "label": "main", "title": plan.name, "width": plan.width, "height": plan.height, "resizable": true, "fullscreen": false }],
            "security": { "csp": null }
        },
        "bundle": {
            "active": true,
            "targets": "all",
            "icon": ["icons/32x32.png", "icons/128x128.png", "icons/128x128@2x.png", "icons/icon.icns", "icons/icon.ico"],
            "windows": { "nsis": { "installMode": "currentUser" } }
        }
    })
}

fn inside_cargo_workspace(dir: &Path) -> bool {
    dir.ancestors().skip(1).any(|d| {
        std::fs::read_to_string(d.join("Cargo.toml"))
            .map(|t| t.contains("[workspace]"))
            .unwrap_or(false)
    })
}

fn scaffold(args: &Value, root: &Path, project: &Project) -> Result<String, String> {
    let plan = plan_for(project, args)?;
    let app = match project {
        Project::Bundled { app, .. } | Project::Static { app, .. } => app.clone(),
        _ => unreachable!("plan_for refused the others"),
    };
    let force = bool_arg(args, "force");
    let dir = app.join("src-tauri");
    let lib = format!("{}_lib", plan.slug.replace('-', "_"));
    let conf_text =
        serde_json::to_string_pretty(&tauri_conf(&plan)).map_err(|e| e.to_string())? + "\n";
    let files: Vec<(&str, String)> = vec![
        ("Cargo.toml", cargo_toml(&plan, inside_cargo_workspace(&dir))),
        ("build.rs", if plan.copy_site { BUILD_RS_COPY.to_string() } else { BUILD_RS_PLAIN.to_string() }),
        (
            "src/main.rs",
            format!("// No console window on Windows in release builds.\n#![cfg_attr(not(debug_assertions), windows_subsystem = \"windows\")]\n\nfn main() {{\n    {lib}::run()\n}}\n"),
        ),
        (
            "src/lib.rs",
            "#[cfg_attr(mobile, tauri::mobile_entry_point)]\npub fn run() {\n    tauri::Builder::default()\n        .run(tauri::generate_context!())\n        .expect(\"error while running the app\");\n}\n".to_string(),
        ),
        ("tauri.conf.json", conf_text),
        (
            "capabilities/default.json",
            serde_json::to_string_pretty(&json!({
                "$schema": "../gen/schemas/desktop-schema.json",
                "identifier": "default",
                "description": "Permissions of the main window",
                "windows": ["main"],
                "permissions": ["core:default"]
            }))
            .map_err(|e| e.to_string())?
                + "\n",
        ),
        (".gitignore", "/target/\n/gen/schemas\n".to_string()),
        (".taurignore", format!("../{STATIC_COPY}\n")),
    ];
    let existing: Vec<&str> = files
        .iter()
        .map(|(f, _)| *f)
        .filter(|f| dir.join(f).exists())
        .collect();
    if !existing.is_empty() && !force {
        return Err(format!(
            "src-tauri/ already has {}. Nothing was written; pass force:true to overwrite these files.",
            existing.join(", ")
        ));
    }
    let dry = bool_arg(args, "dry_run");
    if dry {
        return Ok(format!(
            "Would write src-tauri/{{{}}} and icons. Nothing written.",
            files.iter().map(|(f, _)| *f).collect::<Vec<_>>().join(", ")
        ));
    }
    for (file, text) in &files {
        let abs = crate::neuro_apply::confine(root, &rel(root, &dir.join(file)))?;
        crate::neuro_apply::write_atomic(&abs, text)?;
    }
    let (base, icon_from) = icon_base(args, root, &app, &plan.name)?;
    write_icons(&dir.join("icons"), &base, true)?;
    let mut out = format!(
        "Added a Tauri 2 wrapper for {} in {}:\n  {}\n  icons/ (32, 128, 256, 512 px PNG, icon.ico, icon.icns) {icon_from}\n",
        plan.name,
        rel(root, &dir),
        files.iter().map(|(f, _)| *f).collect::<Vec<_>>().join(", ")
    );
    out.push_str(&format!(
        "productName {} · version {} · identifier {} · window {}×{} · frontendDist {}\n",
        plan.name, plan.version, plan.identifier, plan.width, plan.height, plan.frontend_dist
    ));
    if let Some(c) = &plan.before_build {
        out.push_str(&format!("beforeBuildCommand: {c}\n"));
    }
    if let Some(u) = &plan.dev_url {
        out.push_str(&format!(
            "devUrl: {u} (beforeDevCommand: {})\n",
            plan.before_dev.clone().unwrap_or_default()
        ));
    }
    if plan.copy_site {
        let n = copy_site(&app, &app.join(STATIC_COPY), true)
            .map_err(|e| format!("copying the site: {e}"))?;
        out.push_str(&format!(
            "Copied the site ({n} files) into {STATIC_COPY}/ for the first build.\n"
        ));
        let gitignore = app.join(".gitignore");
        if let Ok(text) = std::fs::read_to_string(&gitignore) {
            if !text
                .lines()
                .any(|l| l.trim().trim_matches('/') == STATIC_COPY)
            {
                let sep = if text.ends_with('\n') || text.is_empty() {
                    ""
                } else {
                    "\n"
                };
                let _ = crate::neuro_apply::write_atomic(
                    &gitignore,
                    &format!("{text}{sep}/{STATIC_COPY}/\n"),
                );
                out.push_str(&format!("Added /{STATIC_COPY}/ to .gitignore.\n"));
            }
        }
    }
    for n in &plan.notes {
        out.push_str(&format!("Note: {n}\n"));
    }
    out.push_str(
        "Next: neuro_package action=build (the first build compiles Tauri, several minutes).",
    );
    Ok(out)
}

/* ------------------------------------------------------------------ */
/* Toolchain check                                                     */
/* ------------------------------------------------------------------ */

#[cfg(windows)]
fn webview2_version() -> Option<String> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;
    const GUID: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    let paths = [
        (
            HKEY_LOCAL_MACHINE,
            format!("SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\{GUID}"),
        ),
        (
            HKEY_LOCAL_MACHINE,
            format!("SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{GUID}"),
        ),
        (
            HKEY_CURRENT_USER,
            format!("Software\\Microsoft\\EdgeUpdate\\Clients\\{GUID}"),
        ),
    ];
    for (hive, path) in paths {
        if let Ok(key) = RegKey::predef(hive).open_subkey(&path) {
            if let Ok(v) = key.get_value::<String, _>("pv") {
                if !v.is_empty() && v != "0.0.0.0" {
                    return Some(v);
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn msvc_tools() -> Option<String> {
    let base =
        std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| "C:\\Program Files (x86)".into());
    let vswhere = PathBuf::from(base)
        .join("Microsoft Visual Studio")
        .join("Installer")
        .join("vswhere.exe");
    if !vswhere.is_file() {
        return None;
    }
    let mut cmd = Command::new(vswhere);
    crate::process_util::apply_cli_env_std(&mut cmd);
    let out = cmd
        .args([
            "-latest",
            "-products",
            "*",
            "-requires",
            "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
            "-property",
            "displayName",
        ])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn tauri_cache_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var("LOCALAPPDATA")
            .ok()
            .map(|d| PathBuf::from(d).join("tauri"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var("HOME").ok().map(|h| {
            PathBuf::from(h)
                .join("Library")
                .join("Caches")
                .join("tauri")
        })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var("XDG_CACHE_HOME")
            .ok()
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|h| PathBuf::from(h).join(".cache"))
            })
            .map(|d| d.join("tauri"))
    }
}

/// Local Tauri CLI version (node_modules/@tauri-apps/cli).
fn local_cli_version(app: &Path) -> Option<String> {
    let mut d = Some(app);
    while let Some(cur) = d {
        if let Some(v) = read_json(&cur.join("node_modules/@tauri-apps/cli/package.json"))
            .and_then(|p| p.get("version").and_then(Value::as_str).map(str::to_string))
        {
            return Some(v);
        }
        d = cur.parent();
    }
    None
}

fn check(app: &Path, root: &Path) -> String {
    let mut lines = vec![format!("Packaging toolchain on {}:", std::env::consts::OS)];
    let mut missing = 0;
    let node = probe("node", &["--version"]);
    let pm = package_manager(app, root);
    let pm_version = probe(pm, &["--version"]);
    let rustc = probe("rustc", &["--version"]);
    let cargo = probe("cargo", &["--version"]);
    let host = which::which("rustc").ok().and_then(|exe| {
        let mut cmd = Command::new(exe);
        crate::process_util::apply_cli_env_std(&mut cmd);
        let out = cmd.arg("-vV").stdin(Stdio::null()).output().ok()?;
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find_map(|l| l.strip_prefix("host: ").map(str::to_string))
    });
    let local_cli = local_cli_version(app);
    let cargo_tauri = if local_cli.is_none() {
        probe("cargo", &["tauri", "--version"])
    } else {
        None
    };
    let mut problems: Vec<String> = Vec::new();
    match &node {
        Some(v) => lines.push(format!(
            "✓ Node.js {v}{}",
            pm_version
                .as_ref()
                .map(|p| format!(" · {pm} {p}"))
                .unwrap_or_default()
        )),
        None => {
            missing += 1;
            problems.push("✗ Node.js not found — needed for npm-based web builds and for `npx @tauri-apps/cli` (https://nodejs.org).".into());
        }
    }
    match (&rustc, &cargo) {
        (Some(r), Some(c)) => lines.push(format!(
            "✓ Rust: {r} · {c}{}",
            host.as_ref()
                .map(|h| format!(" · host {h}"))
                .unwrap_or_default()
        )),
        _ => {
            missing += 1;
            problems.push("✗ Rust not found — install it with rustup (https://rustup.rs), then open a new session.".into());
        }
    }
    #[cfg(windows)]
    {
        if host.as_deref().is_some_and(|h| h.ends_with("-gnu")) {
            problems.push("• Rust's host toolchain is GNU; Tauri on Windows expects MSVC (`rustup default stable-msvc`).".into());
        }
        match msvc_tools() {
            Some(v) => lines.push(format!("✓ MSVC C++ build tools ({v})")),
            None => {
                missing += 1;
                problems.push("✗ MSVC C++ build tools not found — install Visual Studio Build Tools with \"Desktop development with C++\" (https://visualstudio.microsoft.com/visual-cpp-build-tools/).".into());
            }
        }
        match webview2_version() {
            Some(v) => lines.push(format!("✓ WebView2 runtime {v}")),
            None => problems.push("• WebView2 runtime not detected here (Windows 11 ships it). Installers download it on machines that lack it.".into()),
        }
    }
    #[cfg(target_os = "macos")]
    {
        match probe("xcode-select", &["-p"]) {
            Some(p) => lines.push(format!("✓ Xcode command line tools ({p})")),
            None => {
                missing += 1;
                problems.push(
                    "✗ Xcode command line tools not found — run `xcode-select --install`.".into(),
                );
            }
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        match probe("pkg-config", &["--modversion", "webkit2gtk-4.1"]) {
            Some(v) => lines.push(format!("✓ webkit2gtk-4.1 {v}")),
            None => {
                missing += 1;
                problems.push("✗ webkit2gtk-4.1 development files not found — see https://v2.tauri.app/start/prerequisites/ for your distribution's packages.".into());
            }
        }
    }
    match (&local_cli, &cargo_tauri, &node) {
        (Some(v), _, _) => lines.push(format!("✓ Tauri CLI {v} (project)")),
        (None, Some(v), _) => lines.push(format!("✓ Tauri CLI via cargo ({v})")),
        (None, None, Some(_)) => lines.push("• Tauri CLI: not installed in the project; builds run `npx @tauri-apps/cli@2` (downloaded once).".into()),
        (None, None, None) => {
            missing += 1;
            problems.push("✗ No Tauri CLI: install Node.js, or `cargo install tauri-cli --version \"^2\"`.".into());
        }
    }
    #[cfg(windows)]
    {
        let cache = tauri_cache_dir();
        let has = |d: &str| cache.as_ref().is_some_and(|c| c.join(d).is_dir());
        if has("NSIS") && has("WixTools314") {
            lines.push("✓ NSIS and WiX (cached by an earlier build)".into());
        } else {
            lines.push("• NSIS / WiX: the first build downloads them (needs internet once). MSI needs the VBSCRIPT Windows feature.".into());
        }
    }
    lines.extend(problems);
    lines.push(if missing == 0 {
        format!("Ready. The project is {}.", describe(&detect(app, root), root))
    } else {
        format!("{missing} prerequisite(s) missing; install them, then build. Ask the user before installing system software.")
    });
    lines.join("\n")
}

/* ------------------------------------------------------------------ */
/* Build                                                               */
/* ------------------------------------------------------------------ */

const FORMATS: &[&str] = &["nsis", "msi", "app", "dmg", "deb", "rpm", "appimage"];

fn default_formats() -> Vec<&'static str> {
    if cfg!(windows) {
        vec!["nsis", "msi"]
    } else if cfg!(target_os = "macos") {
        vec!["app", "dmg"]
    } else {
        vec!["deb", "appimage"]
    }
}

fn formats_arg(args: &Value) -> Result<Vec<String>, String> {
    let list: Vec<String> = match args.get("formats") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .map(|s| s.trim().to_lowercase())
            .collect(),
        Some(Value::String(s)) => s
            .split([',', ' '])
            .map(|x| x.trim().to_lowercase())
            .filter(|x| !x.is_empty())
            .collect(),
        _ => default_formats().into_iter().map(str::to_string).collect(),
    };
    if let Some(bad) = list.iter().find(|f| !FORMATS.contains(&f.as_str())) {
        return Err(format!(
            "Unknown installer format `{bad}`. Use: {}.",
            FORMATS.join(", ")
        ));
    }
    Ok(list)
}

/// How to run the Tauri CLI for an app folder.
fn tauri_cli(app: &Path, root: &Path) -> Result<String, String> {
    let bin = if cfg!(windows) {
        "node_modules/.bin/tauri.cmd"
    } else {
        "node_modules/.bin/tauri"
    };
    let local = app.ancestors().take(4).any(|d| d.join(bin).is_file());
    if local {
        return Ok(match package_manager(app, root) {
            "pnpm" => "pnpm exec tauri".into(),
            "yarn" => "yarn tauri".into(),
            "bun" => "bunx tauri".into(),
            _ => "npx --no-install tauri".into(),
        });
    }
    if probe("cargo", &["tauri", "--version"]).is_some() {
        return Ok("cargo tauri".into());
    }
    if which::which("npx").is_ok() {
        return Ok("npx --yes @tauri-apps/cli@2".into());
    }
    Err("No Tauri CLI: install Node.js (then `npx @tauri-apps/cli` is used), or run `cargo install tauri-cli --version \"^2\"`.".into())
}

fn conf_value(conf: &Path) -> Option<Value> {
    if conf.extension().is_some_and(|e| e == "toml") {
        return None;
    }
    read_json(conf)
}

/// Problems worth catching before a several-minute build.
fn preflight(conf: &Path, formats: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let Some(v) = conf_value(conf) else {
        return out;
    };
    let dir = conf.parent().unwrap_or(Path::new("."));
    if cfg!(windows) && !dir.join("icons").join("icon.ico").is_file() {
        out.push("icons/icon.ico is missing (Windows builds need it): run neuro_package action=icons first.".into());
    }
    let has_before = v.pointer("/build/beforeBuildCommand").is_some();
    if let Some(dist) = v.pointer("/build/frontendDist").and_then(Value::as_str) {
        let local = !dist.starts_with("http://") && !dist.starts_with("https://");
        if local && !has_before && !dir.join(dist).exists() && !dir.join("build.rs").is_file() {
            out.push(format!(
                "frontendDist {dist} does not exist and no beforeBuildCommand makes it."
            ));
        }
    }
    if formats.iter().any(|f| f == "msi") {
        if let Some(version) = v.get("version").and_then(Value::as_str) {
            if msi_version(version) != version && v.pointer("/bundle/windows/wix/version").is_none()
            {
                out.push(format!("version {version} is not MSI-compatible (numeric major.minor.patch); set it to {} or build formats=[\"nsis\"].", msi_version(version)));
            }
        }
    }
    out
}

fn hints(output: &str) -> Vec<&'static str> {
    let l = output.to_lowercase();
    let mut out = Vec::new();
    let mut hint = |cond: bool, text: &'static str| {
        if cond && !out.contains(&text) {
            out.push(text);
        }
    };
    hint(l.contains("light.exe"), "MSI (WiX light.exe) failed: turn on the VBSCRIPT optional Windows feature, or build formats=[\"nsis\"] only.");
    hint(l.contains("unable to find your web assets") || (l.contains("frontenddist") && l.contains("does not exist")), "The web build output is missing: check build.frontendDist and beforeBuildCommand in tauri.conf.json.");
    hint(l.contains("link.exe") && (l.contains("not found") || l.contains("failed")), "The MSVC linker is missing: install Visual Studio Build Tools with \"Desktop development with C++\".");
    hint(
        l.contains("icon.ico")
            || l.contains("failed to read icon")
            || l.contains("couldn't find icon"),
        "Icons are missing or invalid: run neuro_package action=icons (icon=<image> for your own).",
    );
    hint(
        (l.contains("nsis") || l.contains("wix"))
            && (l.contains("download") || l.contains("timed out") || l.contains("connection")),
        "The first build downloads NSIS / WiX: allow internet access once, then build again.",
    );
    hint(l.contains("not compatible with the msi") || l.contains("invalid msi version") || l.contains("wix version"), "MSI needs a numeric version (major.minor.patch, minor ≤ 255): fix version in tauri.conf.json.");
    hint(
        l.contains("couldn't recognize the current folder as a tauri project"),
        "The CLI ran outside the app: build from the folder with src-tauri/ (path=…).",
    );
    hint(
        l.contains("webkit2gtk") || l.contains("javascriptcoregtk"),
        "Install the webkit2gtk-4.1 development packages (see v2.tauri.app/start/prerequisites).",
    );
    hint(
        (l.contains("rustc") && l.contains("is not supported")) || l.contains("requires rustc"),
        "The Rust toolchain is too old for these crates: `rustup update`.",
    );
    hint(
        l.contains("error: linker `cc` not found"),
        "Install a C toolchain (build-essential / Xcode command line tools).",
    );
    hint(l.contains("permission denied") && l.contains("bundle"), "An installer file is locked or in use (an open installer, antivirus): close it and build again.");
    out
}

#[derive(Debug)]
struct Artifact {
    path: PathBuf,
    bytes: u64,
    modified: SystemTime,
}

fn dir_size(p: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![p.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                Ok(_) => total += e.metadata().map(|m| m.len()).unwrap_or(0),
                Err(_) => {}
            }
        }
    }
    total
}

fn artifacts(conf: &Path, app: &Path) -> Vec<Artifact> {
    let tauri_dir = conf.parent().unwrap_or(app);
    let mut bases = vec![tauri_dir.join("target"), app.join("target")];
    if let Ok(t) = std::env::var("CARGO_TARGET_DIR") {
        bases.push(PathBuf::from(t));
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for base in bases {
        for profile in ["release", "debug"] {
            let bundle = base.join(profile).join("bundle");
            for kind in std::fs::read_dir(&bundle).into_iter().flatten().flatten() {
                for e in std::fs::read_dir(kind.path())
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    let p = e.path();
                    let name = p
                        .file_name()
                        .map(|n| n.to_string_lossy().to_lowercase())
                        .unwrap_or_default();
                    let is_dir = p.is_dir();
                    let installer = (!is_dir
                        && [".exe", ".msi", ".dmg", ".deb", ".rpm", ".appimage"]
                            .iter()
                            .any(|x| name.ends_with(x)))
                        || (is_dir && name.ends_with(".app"));
                    if !installer || !seen.insert(p.clone()) {
                        continue;
                    }
                    let meta = e.metadata().ok();
                    out.push(Artifact {
                        bytes: if is_dir {
                            dir_size(&p)
                        } else {
                            meta.as_ref().map(|m| m.len()).unwrap_or(0)
                        },
                        modified: meta
                            .and_then(|m| m.modified().ok())
                            .unwrap_or(SystemTime::UNIX_EPOCH),
                        path: p,
                    });
                }
            }
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.modified));
    out
}

fn human_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1_073_741_824.0 {
        format!("{:.1} GB", b / 1_073_741_824.0)
    } else if b >= 1_048_576.0 {
        format!("{:.1} MB", b / 1_048_576.0)
    } else {
        format!("{:.0} KB", (b / 1024.0).max(1.0))
    }
}

fn artifacts_text(conf: &Path, app: &Path, since: Option<SystemTime>) -> String {
    let list = artifacts(conf, app);
    if list.is_empty() {
        return "No installers found under target/*/bundle yet.".into();
    }
    let fresh: Vec<&Artifact> = list
        .iter()
        .filter(|a| since.is_none_or(|t| a.modified >= t))
        .collect();
    let shown: Vec<&Artifact> = if fresh.is_empty() {
        list.iter().take(6).collect()
    } else {
        fresh
    };
    let mut out = String::from(if since.is_some() {
        "Installers from this build:\n"
    } else {
        "Installers:\n"
    });
    for a in shown.iter().take(10) {
        out.push_str(&format!(
            "  {} ({})\n",
            a.path.display(),
            human_size(a.bytes)
        ));
    }
    out.trim_end().to_string()
}

fn build(args: &Value, root: &Path, project: &Project) -> Result<String, String> {
    let (conf, app) = match project {
        Project::Tauri { conf, app } => (conf.clone(), app.clone()),
        _ => {
            return Err(format!(
                "This is {}; it has no Tauri config yet. Run neuro_package action=scaffold first (action=plan shows what it adds).",
                describe(project, root)
            ))
        }
    };
    if let Some(job) = neuro_jobs::jobs_in(root)
        .into_iter()
        .find(|j| j.task.as_deref() == Some(TASK) && j.running())
    {
        return Err(format!("A build is already running (job {}). Check it with neuro_package action=status, or stop it with neuro_job action=stop id={}.", job.id, job.id));
    }
    let formats = formats_arg(args)?;
    let warnings = preflight(&conf, &formats);
    let blocking: Vec<&String> = warnings
        .iter()
        .filter(|w| w.contains("missing") || w.contains("does not exist"))
        .collect();
    if !blocking.is_empty() && !bool_arg(args, "force") {
        return Err(format!(
            "Not building yet:\n{}\nforce:true builds anyway.",
            blocking
                .iter()
                .map(|w| format!("- {w}"))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    let cli = tauri_cli(&app, root)?;
    let mut command = format!("{cli} build --ci --bundles {}", formats.join(","));
    if bool_arg(args, "debug") {
        command.push_str(" --debug");
    }
    let mut wait = if args.is_object() {
        args.clone()
    } else {
        json!({})
    };
    if wait.get("wait_s").is_none() {
        wait["wait_s"] = json!(20);
    }
    let started = SystemTime::now();
    let spec = StartSpec {
        command: command.clone(),
        cwd: app.clone(),
        root: root.to_path_buf(),
        label: Some("tauri build (installers)".into()),
        shell: None,
        env: Vec::new(),
        task: Some(TASK.into()),
        matchers: vec![Matcher::Rustc, Matcher::Tsc, Matcher::MsCompile],
    };
    let max_chars = u64_arg(args, "max_chars")
        .map(|n| n as usize)
        .unwrap_or(5000)
        .clamp(1000, 30_000);
    let (job, text) = neuro_jobs::run_for_tool(spec, true, &wait, max_chars)?;
    let mut out = format!(
        "Building installers ({}) with `{command}` in {}.\n",
        formats.join(", "),
        shown_dir(root, &app)
    );
    for w in &warnings {
        out.push_str(&format!("Warning: {w}\n"));
    }
    out.push_str(&text);
    if job.running() {
        out.push_str("\nThe build keeps running in the background (the first one compiles Tauri: several minutes). Check with neuro_package action=status wait_s=120.");
    } else {
        out.push_str(&finish_text(&job, &conf, &app, Some(started)));
    }
    Ok(out)
}

fn finish_text(
    job: &neuro_jobs::Job,
    conf: &Path,
    app: &Path,
    since: Option<SystemTime>,
) -> String {
    let mut out = String::new();
    if job.exit_code() == Some(0) {
        out.push('\n');
        out.push_str(&artifacts_text(
            conf,
            app,
            since.or_else(|| {
                SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(job.started_ms))
            }),
        ));
    } else if !job.was_stopped() {
        let tips = hints(&job.full_output());
        if !tips.is_empty() {
            out.push_str("\nLikely fixes:\n");
            for t in tips {
                out.push_str(&format!("- {t}\n"));
            }
        }
    }
    out.trim_end().to_string()
}

fn status(args: &Value, root: &Path, project: &Project) -> Result<String, String> {
    let job = neuro_jobs::jobs_in(root)
        .into_iter()
        .find(|j| j.task.as_deref() == Some(TASK));
    let paths = match project {
        Project::Tauri { conf, app } => Some((conf.clone(), app.clone())),
        _ => None,
    };
    let Some(job) = job else {
        let mut out = "No installer build in this session.".to_string();
        if let Some((conf, app)) = &paths {
            out.push('\n');
            out.push_str(&artifacts_text(conf, app, None));
        }
        return Ok(out);
    };
    let wait = u64_arg(args, "wait_s").unwrap_or(0).min(120);
    let max_chars = u64_arg(args, "max_chars").unwrap_or(4000);
    let mut out = neuro_jobs::call(
        &json!({ "action": "output", "id": job.id, "wait_s": wait, "max_chars": max_chars }),
        Some(root),
    )?;
    if !job.running() {
        if let Some((conf, app)) = &paths {
            let tail = finish_text(&job, conf, app, None);
            if !tail.is_empty() {
                out.push('\n');
                out.push_str(&tail);
            }
        }
    }
    Ok(out)
}

fn icons(args: &Value, root: &Path, project: &Project) -> Result<String, String> {
    let (dir, app, name) = match project {
        Project::Tauri { conf, app } => {
            let name = conf_value(conf).and_then(|v| v.get("productName").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| "App".into());
            (conf.parent().unwrap_or(app).join("icons"), app.clone(), name)
        }
        _ => return Err("No Tauri app here yet: neuro_package action=scaffold makes the icons with the wrapper.".into()),
    };
    let (base, from) = icon_base(args, root, &app, &name)?;
    let written = write_icons(
        &dir,
        &base,
        bool_arg(args, "force") || str_arg(args, "icon").is_some(),
    )?;
    if written.is_empty() {
        return Ok(format!(
            "Every icon in {} already exists; pass icon=<image> (or force:true) to replace them.",
            rel(root, &dir)
        ));
    }
    Ok(format!(
        "Wrote {} in {} ({from}).",
        written.join(", "),
        rel(root, &dir)
    ))
}

/* ------------------------------------------------------------------ */
/* The MCP tool                                                        */
/* ------------------------------------------------------------------ */

pub fn tool_schema() -> Value {
    json!({
        "name": "neuro_package",
        "title": "Build desktop installers (Tauri)",
        "description": "Turn the workspace's web app (Vite/React/Vue/Svelte/Angular/Next export or plain HTML/JS) into a desktop app with installers, using Tauri 2; existing Tauri apps build as they are. action=check: toolchain (Node, Rust, MSVC, WebView2, Tauri CLI, NSIS/WiX) and what is missing. action=plan: what kind of project it is and what scaffold/build would do (writes nothing). action=scaffold: add src-tauri/ (config, Rust entry, capabilities, icons from icon=<image> or generated); never overwrites without force. action=icons: regenerate the icon set. action=build: tauri build as a background job — on Windows an NSIS setup.exe and an MSI (formats to choose) — with Rust/TypeScript problems as file:line. action=status: progress, the installers produced (paths, sizes) and fixes for known failures. Ask the user before installing missing system software.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["check", "plan", "scaffold", "icons", "build", "status"], "description": "Default plan." },
                "path": { "type": "string", "description": "The app folder, relative to the workspace (default: the workspace)." },
                "name": { "type": "string", "description": "scaffold: product name shown to users." },
                "identifier": { "type": "string", "description": "scaffold: reverse-DNS id, e.g. com.example.notes (default com.<name>.desktop)." },
                "version": { "type": "string", "description": "scaffold: app version (MSI needs numeric major.minor.patch)." },
                "icon": { "type": "string", "description": "scaffold / icons: square image (PNG/JPEG/WebP, 1024 px best) for the app icon." },
                "width": { "type": "integer", "description": "scaffold: window width (default 1200)." },
                "height": { "type": "integer", "description": "scaffold: window height (default 800)." },
                "frontend": { "type": "string", "description": "scaffold: the web build's output folder, when detection is wrong." },
                "dev_url": { "type": "string", "description": "scaffold: the dev server URL for `tauri dev`." },
                "formats": { "type": "array", "items": { "type": "string", "enum": FORMATS }, "description": "build: installer formats (default nsis+msi on Windows, app+dmg on macOS, deb+appimage on Linux)." },
                "debug": { "type": "boolean", "description": "build: faster unoptimised build." },
                "wait_s": { "type": "integer", "description": "build / status: seconds to wait for progress (default 20 / 0, max 120)." },
                "dry_run": { "type": "boolean", "description": "scaffold: list the files without writing." },
                "force": { "type": "boolean", "description": "scaffold: overwrite existing wrapper files; icons: replace icons; build: ignore preflight problems." }
            }
        }
    })
}

pub fn call(args: &Value, root: Option<&Path>) -> Result<String, String> {
    let root = root.filter(|p| p.is_dir()).ok_or(NO_WORKSPACE)?;
    let app = match str_arg(args, "path") {
        Some(p) => {
            let abs = crate::neuro_apply::confine(root, p)?;
            if !abs.is_dir() {
                return Err(format!("{p} is not a folder in the workspace."));
            }
            abs
        }
        None => root.to_path_buf(),
    };
    let project = detect(&app, root);
    let action = str_arg(args, "action").unwrap_or("plan").to_lowercase();
    match action.as_str() {
        "check" => Ok(check(&app, root)),
        "plan" => Ok(plan_text(args, root, &project)),
        "scaffold" | "init" => scaffold(args, root, &project),
        "icons" | "icon" => icons(args, root, &project),
        "build" => build(args, root, &project),
        "status" => status(args, root, &project),
        other => Err(format!(
            "Unknown action {other}. Use check, plan, scaffold, icons, build or status."
        )),
    }
}

fn plan_text(args: &Value, root: &Path, project: &Project) -> String {
    let mut out = format!("This is {}.\n", describe(project, root));
    match project {
        Project::Tauri { conf, app } => {
            if let Some(v) = conf_value(conf) {
                let get = |p: &str| {
                    v.pointer(p)
                        .map(|x| x.to_string().trim_matches('"').to_string())
                        .unwrap_or_else(|| "-".into())
                };
                out.push_str(&format!(
                    "productName {} · version {} · identifier {} · frontendDist {}\n",
                    get("/productName"),
                    get("/version"),
                    get("/identifier"),
                    get("/build/frontendDist")
                ));
            }
            let formats = formats_arg(args)
                .unwrap_or_else(|_| default_formats().into_iter().map(str::to_string).collect());
            for w in preflight(conf, &formats) {
                out.push_str(&format!("Warning: {w}\n"));
            }
            match tauri_cli(app, root) {
                Ok(cli) => out.push_str(&format!(
                    "build would run: {cli} build --ci --bundles {}\n",
                    formats.join(",")
                )),
                Err(e) => out.push_str(&format!("{e}\n")),
            }
            out.push_str(&artifacts_text(conf, app, None));
        }
        Project::Unknown { .. } => {
            out.push_str("Create the web app first (an index.html, or a package.json with a build script), or pass path to its folder.");
        }
        _ => {
            match plan_for(project, args) {
                Ok(plan) => {
                    out.push_str(&format!(
                    "scaffold would add src-tauri/ with productName {} · version {} · identifier {} · window {}×{} · frontendDist {}{}{}\n",
                    plan.name,
                    plan.version,
                    plan.identifier,
                    plan.width,
                    plan.height,
                    plan.frontend_dist,
                    plan.before_build.as_ref().map(|c| format!(" · beforeBuildCommand {c}")).unwrap_or_default(),
                    plan.dev_url.as_ref().map(|u| format!(" · devUrl {u}")).unwrap_or_default()
                ));
                    for n in &plan.notes {
                        out.push_str(&format!("Note: {n}\n"));
                    }
                    out.push_str("Then build makes the installers (formats: ");
                    out.push_str(&default_formats().join(", "));
                    out.push_str("). Run action=check first if this machine has not built a Tauri app before.");
                }
                Err(e) => out.push_str(&e),
            }
        }
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(label: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("bb-package-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn names_and_versions() {
        assert_eq!(slugify("My Cool_App 2"), "my-cool-app-2");
        assert_eq!(slugify("3d viewer"), "app-3d-viewer");
        assert_eq!(slugify("---"), "app");
        assert_eq!(title_case("my-cool-app"), "My Cool App");
        assert_eq!(msi_version("1.2.3"), "1.2.3");
        assert_eq!(msi_version("v2.0.0-beta.4"), "2.0.0");
        assert_eq!(msi_version("300.1"), "255.1.0");
        assert_eq!(msi_version("nonsense"), "0.1.0");
    }

    #[test]
    fn icon_formats_are_well_formed() {
        let base = default_icon("Notes", 256);
        assert_eq!(base.dimensions(), (256, 256));
        assert!(
            base.get_pixel(128, 128).0[3] > 200,
            "tile is opaque in the middle"
        );
        assert_eq!(base.get_pixel(0, 0).0[3], 0, "corners are transparent");
        let ico = ico_bytes(&base).unwrap();
        assert_eq!(&ico[..4], &[0, 0, 1, 0]);
        assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 6);
        // first entry: 16x16, 32 bpp, data right after the directory
        assert_eq!(ico[6], 16);
        assert_eq!(
            u32::from_le_bytes(ico[18..22].try_into().unwrap()) as usize,
            6 + 16 * 6
        );
        let icns = icns_bytes(&base).unwrap();
        assert_eq!(&icns[..4], b"icns");
        assert_eq!(
            u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize,
            icns.len()
        );
        assert_eq!(&icns[8..12], b"ic07");
    }

    #[test]
    fn detects_projects() {
        let vite = temp("vite");
        std::fs::write(vite.join("package.json"), r#"{"name":"notes-app","version":"1.4.0","scripts":{"dev":"vite","build":"vite build"},"devDependencies":{"vite":"^5"}}"#).unwrap();
        std::fs::write(
            vite.join("vite.config.ts"),
            "export default { build: { outDir: 'out-web' }, server: { port: 5200 } }",
        )
        .unwrap();
        std::fs::write(vite.join("pnpm-lock.yaml"), "").unwrap();
        match detect(&vite, &vite) {
            Project::Bundled {
                framework,
                dist,
                dev_url,
                pm,
                ..
            } => {
                assert_eq!(framework, "Vite");
                assert_eq!(dist, "out-web");
                assert_eq!(dev_url.as_deref(), Some("http://localhost:5200"));
                assert_eq!(pm, "pnpm");
            }
            other => panic!("{other:?}"),
        }
        let plan = plan_for(&detect(&vite, &vite), &json!({})).unwrap();
        assert_eq!(plan.name, "Notes App");
        assert_eq!(plan.identifier, "com.notes-app.desktop");
        assert_eq!(plan.frontend_dist, "../out-web");
        assert_eq!(plan.before_build.as_deref(), Some("pnpm run build"));
        let site = temp("static");
        std::fs::create_dir_all(site.join("www")).unwrap();
        std::fs::write(
            site.join("www/index.html"),
            "<!doctype html><title>x</title>",
        )
        .unwrap();
        assert!(matches!(detect(&site, &site), Project::Static { .. }));
        let _ = std::fs::remove_dir_all(&vite);
        let _ = std::fs::remove_dir_all(&site);
    }

    #[test]
    fn scaffolds_a_static_site_without_overwriting() {
        let root = temp("scaffold");
        std::fs::write(
            root.join("index.html"),
            "<!doctype html><title>Pad</title><script src=\"app.js\"></script>",
        )
        .unwrap();
        std::fs::write(root.join("app.js"), "console.log(1)").unwrap();
        std::fs::write(root.join("README.md"), "# pad").unwrap();
        let out = call(&json!({ "action": "scaffold", "name": "Pad" }), Some(&root)).unwrap();
        assert!(out.contains("Added a Tauri 2 wrapper"), "{out}");
        let conf: Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("src-tauri/tauri.conf.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(conf["build"]["frontendDist"], "../.tauri-web");
        assert_eq!(conf["identifier"], "com.pad.desktop");
        assert!(root.join("src-tauri/icons/icon.ico").is_file());
        assert!(root.join(".tauri-web/index.html").is_file());
        assert!(!root.join(".tauri-web/README.md").exists());
        assert!(std::fs::read_to_string(root.join("src-tauri/build.rs"))
            .unwrap()
            .contains(".tauri-web"));
        let again = call(&json!({ "action": "scaffold" }), Some(&root));
        assert!(
            again.is_err_and(|e| e.contains("already")),
            "second scaffold must refuse"
        );
        assert!(matches!(detect(&root, &root), Project::Tauri { .. }));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hints_name_known_failures() {
        let h = hints("Error failed to bundle project: error running light.exe: `failed to run C:\\..\\light.exe`");
        assert!(h.iter().any(|t| t.contains("VBSCRIPT")));
        assert!(hints("all good").is_empty());
    }
}
