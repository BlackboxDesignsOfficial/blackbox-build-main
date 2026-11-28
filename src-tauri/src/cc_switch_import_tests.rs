use super::*;
use std::io::Write;

#[test]
fn parse_amux_style_toml() {
    let toml = r#"[models]
default = "grok-4.5"

[model."grok-4.5"]
model = "grok-4.5"
base_url = "https://api.amux.ai/v1"
name = "Amux"
api_backend = "responses"
context_window = 500000
api_key = "sk-testkey1234"
"#;
    let p = parse_grok_toml(toml, "fallback").expect("parse");
    assert_eq!(p.profile, "grok-4.5");
    assert_eq!(p.base_url, "https://api.amux.ai/v1");
    assert_eq!(p.name, "Amux");
    assert_eq!(p.api_backend, "responses");
    assert_eq!(p.api_key, "sk-testkey1234");
    assert_eq!(p.model, "grok-4.5");
    assert_eq!(p.provider_mode, None);
}

#[test]
fn parses_explicit_native_provider_mode() {
    let toml = r#"[models]
default = "grok-4.6"

[model."grok-4.6"]
model = "grok-4.6"
base_url = "https://relay.example/v1"
api_key = "runtime-key"
api_backend = "responses"
app_provider_mode = "grok_build_proxy"
"#;
    let parsed = parse_grok_toml(toml, "Relay").expect("parse");
    assert_eq!(
        parsed.provider_mode.as_deref(),
        Some(providers::PROVIDER_MODE_GROK_BUILD_PROXY)
    );
}

#[test]
fn cc_switch_import_auto_promotes_live_backend_search_capability() {
    let parsed = test_parsed_model(None);
    let mode = resolve_import_provider_mode_with(&parsed, |base, key| {
        assert_eq!(base, "https://relay.example/v1");
        assert_eq!(key, "runtime-key");
        Ok(providers::RemoteModelsResult {
            endpoint: "https://relay.example/v1/models".into(),
            models: vec![providers::RemoteModel {
                id: "grok-4.6".into(),
                owned_by: Some("grok_build".into()),
                supports_backend_search: Some(true),
                ..Default::default()
            }],
        })
    })
    .expect("classify");
    assert_eq!(mode, providers::PROVIDER_MODE_GROK_BUILD_PROXY);
}

#[test]
fn cc_switch_import_keeps_generic_without_capability_claim() {
    let parsed = test_parsed_model(None);
    let mode = resolve_import_provider_mode_with(&parsed, |_, _| {
        Ok(providers::RemoteModelsResult {
            endpoint: "https://relay.example/v1/models".into(),
            models: vec![providers::RemoteModel {
                id: "grok-4.6".into(),
                owned_by: None,
                supports_backend_search: None,
                ..Default::default()
            }],
        })
    })
    .expect("classify");
    assert_eq!(mode, providers::PROVIDER_MODE_GENERIC);
}

#[test]
fn cc_switch_import_honors_explicit_modes() {
    let explicit_generic = test_parsed_model(Some(providers::PROVIDER_MODE_GENERIC));
    let generic = resolve_import_provider_mode_with(&explicit_generic, |_, _| {
        panic!("explicit generic must not probe")
    })
    .expect("generic");
    assert_eq!(generic, providers::PROVIDER_MODE_GENERIC);

    let explicit_native = test_parsed_model(Some(providers::PROVIDER_MODE_GROK_BUILD_PROXY));
    let error = resolve_import_provider_mode_with(&explicit_native, |_, _| Err("offline".into()))
        .expect_err("explicit native must fail closed");
    assert!(error.contains("capability check failed"));
}

#[test]
fn slugify_and_unique() {
    assert_eq!(slugify_id("Amux", ""), "amux");
    assert_eq!(slugify_id("My Relay!", ""), "my-relay");
    let mut set = std::collections::HashSet::new();
    set.insert("amux".into());
    assert_eq!(unique_id("amux", &set), "amux-2");
}

#[test]
fn proxy_managed_detected() {
    let p = ParsedModel {
        profile: "x".into(),
        model: "x".into(),
        base_url: "http://127.0.0.1:15721/grokbuild/v1".into(),
        name: "x".into(),
        api_key: "PROXY_MANAGED".into(),
        api_backend: "responses".into(),
        provider_mode: None,
    };
    assert!(is_proxy_managed(&p));
}

#[test]
fn key_hint_tail() {
    assert_eq!(key_hint("sk-abcdefgh").as_deref(), Some("…efgh"));
}

#[test]
fn candidate_dirs_include_default_dot_cc_switch() {
    let dirs = candidate_cc_switch_dirs();
    assert!(
        dirs.iter().any(|p| p.ends_with(".cc-switch")),
        "expected ~/.cc-switch among {dirs:?}"
    );
}

#[test]
fn parse_settings_json_wrapper() {
    let json = serde_json::json!({
            "config": "[models]\ndefault = \"m\"\n\n[model.\"m\"]\nmodel = \"m\"\nbase_url = \"https://ex.com/v1\"\nname = \"N\"\napi_key = \"k\"\napi_backend = \"responses\"\n"
        })
        .to_string();
    let p = parse_settings_config(&json, "N").expect("ok");
    assert_eq!(p.base_url, "https://ex.com/v1");
}

#[test]
fn scan_temp_db_with_amux_row() {
    let dir = tempfile_dir();
    let db = dir.join(DB_NAME);
    {
        let conn = Connection::open(&db).expect("create db");
        conn.execute_batch(
            "CREATE TABLE providers (
                    id TEXT NOT NULL,
                    app_type TEXT NOT NULL,
                    name TEXT NOT NULL,
                    settings_config TEXT NOT NULL,
                    website_url TEXT,
                    category TEXT,
                    sort_index INTEGER,
                    is_current BOOLEAN NOT NULL DEFAULT 0,
                    PRIMARY KEY (id, app_type)
                );",
        )
        .expect("schema");
        let cfg = serde_json::json!({
                "config": "[models]\ndefault = \"grok-4.5\"\n\n[model.\"grok-4.5\"]\nmodel = \"grok-4.5\"\nbase_url = \"https://api.amux.ai/v1\"\nname = \"Amux\"\napi_backend = \"responses\"\napi_key = \"sk-secretXXXX\"\n"
            })
            .to_string();
        conn.execute(
                "INSERT INTO providers (id, app_type, name, settings_config, website_url, category, is_current)
                 VALUES (?1, 'grokbuild', 'Amux', ?2, 'https://amux.ai', 'aggregator', 1)",
                rusqlite::params!["uuid-amux", cfg],
            )
            .expect("insert");
        conn.execute(
                "INSERT INTO providers (id, app_type, name, settings_config, website_url, category, is_current)
                 VALUES ('grokbuild-official', 'grokbuild', 'Grok Official', '{\"config\":\"\"}', 'https://x.ai/grok', 'official', 0)",
                [],
            )
            .expect("insert official");
    }

    let rows = read_grokbuild_rows(&db).expect("read");
    assert_eq!(rows.len(), 2);
    let existing = std::collections::HashSet::new();
    let previews: Vec<_> = rows
        .into_iter()
        .map(|r| row_to_preview(r, &existing))
        .collect();
    let amux = previews.iter().find(|p| p.name == "Amux").expect("amux");
    assert_eq!(amux.status, "importable");
    assert_eq!(amux.base_url, "https://api.amux.ai/v1");
    assert!(amux.has_api_key);
    let off = previews
        .iter()
        .find(|p| p.category.as_deref() == Some("official"));
    assert_eq!(off.map(|p| p.status.as_str()), Some("official"));
}

#[test]
fn import_roundtrip_writes_resolved_native_mode() {
    let _lock = crate::paths::APP_HOME_ENV_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let app_home = tempfile_dir();
    let cc_home = tempfile_dir();
    let _restore = RestoreEnv::set(&[
        ("BLACKBOX_HOME", app_home.to_string_lossy().as_ref()),
        (ENV_DIR, cc_home.to_string_lossy().as_ref()),
    ]);

    let db = cc_home.join(DB_NAME);
    let conn = Connection::open(&db).expect("create db");
    conn.execute_batch(
        "CREATE TABLE providers (
                id TEXT NOT NULL,
                app_type TEXT NOT NULL,
                name TEXT NOT NULL,
                settings_config TEXT NOT NULL,
                website_url TEXT,
                category TEXT,
                sort_index INTEGER,
                is_current BOOLEAN NOT NULL DEFAULT 0,
                PRIMARY KEY (id, app_type)
            );",
    )
    .expect("schema");
    let config = "[models]\ndefault = \"grok-4.6\"\n\n[model.\"grok-4.6\"]\nmodel = \"grok-4.6\"\nbase_url = \"https://relay.example/v1\"\nname = \"Relay\"\napi_backend = \"responses\"\napi_key = \"runtime-key\"\n".to_string();
    let settings = serde_json::json!({ "config": config }).to_string();
    conn.execute(
        "INSERT INTO providers (id, app_type, name, settings_config, category, is_current)
             VALUES ('source-relay', 'grokbuild', 'Relay', ?1, 'aggregator', 1)",
        [settings],
    )
    .expect("insert");
    drop(conn);

    let result = import_cc_switch_providers_with(
        CcSwitchImportRequest {
            source_ids: vec!["source-relay".into()],
            on_conflict: Some("overwrite".into()),
            activate_id: None,
        },
        |parsed| {
            assert_eq!(parsed.model, "grok-4.6");
            assert_eq!(parsed.base_url, "https://relay.example/v1");
            Ok(providers::PROVIDER_MODE_GROK_BUILD_PROXY.into())
        },
    )
    .expect("import");
    assert_eq!(result.imported, 1);
    assert!(result.failed.is_empty());

    let written = fs::read_to_string(app_home.join("agent-home/config.toml")).expect("config");
    assert!(written.contains("app_provider_mode = \"grok_build_proxy\""));
    assert!(written.contains("model = \"grok-4.6\""));

    let _ = fs::remove_dir_all(&app_home);
    let _ = fs::remove_dir_all(&cc_home);
}

fn tempfile_dir() -> PathBuf {
    let mut d = std::env::temp_dir();
    d.push(format!(
        "blackbox-build-cc-switch-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&d).expect("mkdir");
    d
}

#[test]
fn expand_tilde() {
    let p = expand_user_path("~/foo/bar");
    assert!(p.ends_with("foo/bar") || p.ends_with(r"foo\bar"));
}

fn test_parsed_model(provider_mode: Option<&str>) -> ParsedModel {
    ParsedModel {
        profile: "grok-4.6".into(),
        model: "grok-4.6".into(),
        base_url: "https://relay.example/v1".into(),
        name: "Relay".into(),
        api_key: "runtime-key".into(),
        api_backend: "responses".into(),
        provider_mode: provider_mode.map(str::to_string),
    }
}

struct RestoreEnv(Vec<(&'static str, Option<String>)>);

impl RestoreEnv {
    fn set(values: &[(&'static str, &str)]) -> Self {
        let previous = values
            .iter()
            .map(|(key, value)| {
                let old = std::env::var(key).ok();
                std::env::set_var(key, value);
                (*key, old)
            })
            .collect();
        Self(previous)
    }
}

impl Drop for RestoreEnv {
    fn drop(&mut self) {
        for (key, value) in self.0.drain(..).rev() {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}

#[allow(dead_code)]
fn write_file(path: &Path, body: &str) {
    let mut f = fs::File::create(path).unwrap();
    f.write_all(body.as_bytes()).unwrap();
}
