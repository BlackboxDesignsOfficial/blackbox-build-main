//! Release updates. Blackbox Build is published in the GitHub releases of
//! `BlackboxDesignsOfficial/Blackbox-Build-App`; the app checks the latest
//! release (once a day and from Settings → About) and offers its installer.
//! Nothing is downloaded or installed without the user: the release page or
//! the installer for this platform opens in the browser.

use serde::Serialize;
use std::time::Duration;

/// The repository Blackbox Build is published from.
pub const REPO_SLUG: &str = "BlackboxDesignsOfficial/Blackbox-Build-App";
pub const RELEASES_URL: &str =
    "https://github.com/BlackboxDesignsOfficial/Blackbox-Build-App/releases";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// Release notes reach the UI clipped to this.
const NOTES_MAX_CHARS: usize = 4000;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateAsset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateCheck {
    /// This build's version.
    pub current: String,
    /// The latest published release's version (tag without a leading `v`).
    pub latest: Option<String>,
    pub update_available: bool,
    /// The release page (or the releases list when there is none yet).
    pub html_url: String,
    /// The installer for this platform in the latest release, when it has one.
    pub download_url: Option<String>,
    pub name: Option<String>,
    pub published_at: Option<String>,
    pub notes: Option<String>,
    pub assets: Vec<AppUpdateAsset>,
    /// The repository has no published release yet.
    pub no_releases: bool,
}

impl AppUpdateCheck {
    fn none_published(current: &str) -> Self {
        Self {
            current: current.to_string(),
            latest: None,
            update_available: false,
            html_url: RELEASES_URL.to_string(),
            download_url: None,
            name: None,
            published_at: None,
            notes: None,
            assets: Vec::new(),
            no_releases: true,
        }
    }
}

/// Installer file endings for this platform, best first.
fn platform_installer_suffixes() -> &'static [&'static str] {
    if cfg!(target_os = "windows") {
        &["-setup.exe", ".msi", ".exe"]
    } else if cfg!(target_os = "macos") {
        &[".dmg"]
    } else {
        &[".appimage", ".deb", ".rpm"]
    }
}

/// The installer for this platform among a release's assets.
fn pick_installer(assets: &[AppUpdateAsset]) -> Option<String> {
    let arch_ok = |name: &str| {
        let n = name.to_ascii_lowercase();
        if cfg!(target_arch = "aarch64") {
            !n.contains("x64") && !n.contains("x86_64") && !n.contains("amd64")
        } else {
            !n.contains("aarch64") && !n.contains("arm64")
        }
    };
    for suffix in platform_installer_suffixes() {
        if let Some(a) = assets.iter().find(|a| {
            let n = a.name.to_ascii_lowercase();
            n.ends_with(suffix) && arch_ok(&n) && !n.ends_with(".sig")
        }) {
            return Some(a.url.clone());
        }
    }
    None
}

/// The check result from the GitHub `releases/latest` answer.
pub fn parse_latest_release(current: &str, v: &serde_json::Value) -> AppUpdateCheck {
    let text = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let tag = text("tag_name");
    let latest = tag
        .as_deref()
        .map(|t| t.trim_start_matches(['v', 'V']).to_string());
    let assets: Vec<AppUpdateAsset> = v
        .get("assets")
        .and_then(|a| a.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|a| {
                    Some(AppUpdateAsset {
                        name: a.get("name")?.as_str()?.to_string(),
                        url: a.get("browser_download_url")?.as_str()?.to_string(),
                        size: a.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let update_available = latest
        .as_deref()
        .is_some_and(|l| crate::semver_util::is_remote_newer(current, l));
    let notes = text("body").map(|b| {
        if b.chars().count() > NOTES_MAX_CHARS {
            let cut: String = b.chars().take(NOTES_MAX_CHARS - 1).collect();
            format!("{}…", cut.trim_end())
        } else {
            b
        }
    });
    AppUpdateCheck {
        current: current.to_string(),
        update_available,
        html_url: text("html_url").unwrap_or_else(|| RELEASES_URL.to_string()),
        download_url: pick_installer(&assets),
        name: text("name").or(tag),
        published_at: text("published_at"),
        notes,
        assets,
        latest,
        no_releases: false,
    }
}

/// Check the latest release of Blackbox Build on GitHub.
#[tauri::command]
pub async fn app_update_check() -> Result<AppUpdateCheck, String> {
    let current = env!("CARGO_PKG_VERSION");
    let client = crate::proxy::apply_to_reqwest(reqwest::Client::builder())
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .user_agent(format!("BlackboxBuild/{current}"))
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!("https://api.github.com/repos/{REPO_SLUG}/releases/latest");
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|e| format!("could not reach GitHub: {e}"))?;
    let status = resp.status();
    // No published (non-draft, non-prerelease) release yet.
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(AppUpdateCheck::none_published(current));
    }
    if !status.is_success() {
        return Err(format!("GitHub answered {status}"));
    }
    let body: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    Ok(parse_latest_release(current, &body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_release_is_offered_with_this_platforms_installer() {
        let body = serde_json::json!({
            "tag_name": "v0.4.0",
            "name": "Blackbox Build 0.4.0",
            "html_url": "https://github.com/BlackboxDesignsOfficial/Blackbox-Build-App/releases/tag/v0.4.0",
            "published_at": "2026-12-01T10:00:00Z",
            "body": "Chats, Chat settings and update checks.",
            "assets": [
                { "name": "Blackbox.Build_0.4.0_x64-setup.exe", "browser_download_url": "https://example.test/setup.exe", "size": 10 },
                { "name": "Blackbox.Build_0.4.0_x64_en-US.msi", "browser_download_url": "https://example.test/setup.msi", "size": 11 },
                { "name": "Blackbox.Build_0.4.0_aarch64.dmg", "browser_download_url": "https://example.test/app.dmg", "size": 12 },
                { "name": "blackbox-build_0.4.0_amd64.AppImage", "browser_download_url": "https://example.test/app.AppImage", "size": 13 }
            ]
        });
        let got = parse_latest_release("0.3.0", &body);
        assert!(got.update_available);
        assert_eq!(got.latest.as_deref(), Some("0.4.0"));
        assert_eq!(got.name.as_deref(), Some("Blackbox Build 0.4.0"));
        assert_eq!(got.assets.len(), 4);
        assert!(!got.no_releases);
        if cfg!(target_os = "windows") {
            assert_eq!(
                got.download_url.as_deref(),
                Some("https://example.test/setup.exe")
            );
        }
        // The same or an older release is not an update.
        assert!(!parse_latest_release("0.4.0", &body).update_available);
        assert!(!parse_latest_release("0.5.1", &body).update_available);
    }

    #[test]
    fn a_repository_without_releases_points_at_the_releases_page() {
        let none = AppUpdateCheck::none_published("0.3.0");
        assert!(none.no_releases);
        assert!(!none.update_available);
        assert_eq!(none.html_url, RELEASES_URL);
        // A release without usable fields still parses.
        let bare = parse_latest_release("0.3.0", &serde_json::json!({}));
        assert!(!bare.update_available);
        assert_eq!(bare.html_url, RELEASES_URL);
        assert!(bare.download_url.is_none());
    }
}
