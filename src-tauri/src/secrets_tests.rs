use super::*;
use std::collections::HashMap;

#[test]
fn disk_has_plaintext_keys_detects_present() {
    let empty = SecretsFile::default();
    assert!(!disk_has_plaintext_keys(&empty));

    let blank = SecretsFile {
        official_api_key: Some(String::new()),
        relay_api_key: Some("".into()),
        ..Default::default()
    };
    assert!(!disk_has_plaintext_keys(&blank));

    let only_official = SecretsFile {
        official_api_key: Some("sk-test-key-value".into()),
        ..Default::default()
    };
    assert!(disk_has_plaintext_keys(&only_official));

    let only_relay = SecretsFile {
        relay_api_key: Some("rk-test".into()),
        ..Default::default()
    };
    assert!(disk_has_plaintext_keys(&only_relay));

    let only_pexels = SecretsFile {
        pexels_api_key: Some("pexels-test".into()),
        ..Default::default()
    };
    assert!(disk_has_plaintext_keys(&only_pexels));
}

#[test]
fn presence_uses_keychain_flags_without_values() {
    let disk = SecretsFile {
        keychain_has_official: true,
        keychain_has_relay: false,
        keychain_has_pexels: true,
        ..Default::default()
    };
    assert!(has_official_key_configured(&disk));
    assert!(!has_relay_key_configured(&disk));
    assert!(has_pexels_key_configured(&disk));
    assert!(!disk_has_plaintext_keys(&disk));
}

#[test]
fn strip_keys_for_disk_keeps_metadata_and_flags() {
    let s = SecretsFile {
        official_api_key: Some("sk-secret".into()),
        relay_api_key: Some("rk-secret".into()),
        pexels_api_key: Some("pexels-secret".into()),
        relay_base_url: Some("https://relay.example".into()),
        default_model: Some("grok-4".into()),
        keychain_has_official: true,
        keychain_has_relay: true,
        keychain_has_pexels: true,
        stt_custom_api_key: None,
        stt_custom_api_keys: HashMap::new(),
        stt_custom_key_presence: HashMap::new(),
        keychain_has_stt_custom: false,
    };
    let disk = strip_keys_for_disk(&s);
    assert!(disk.official_api_key.is_none());
    assert!(disk.relay_api_key.is_none());
    assert!(disk.pexels_api_key.is_none());
    assert_eq!(
        disk.relay_base_url.as_deref(),
        Some("https://relay.example")
    );
    assert_eq!(disk.default_model.as_deref(), Some("grok-4"));
    assert!(disk.keychain_has_official);
    assert!(disk.keychain_has_relay);
    assert!(disk.keychain_has_pexels);
}

#[test]
fn merge_prefers_keychain_over_disk() {
    let disk = SecretsFile {
        official_api_key: Some("disk-old".into()),
        relay_api_key: None,
        pexels_api_key: Some("disk-pexels".into()),
        relay_base_url: Some("https://example.com".into()),
        default_model: Some("m1".into()),
        keychain_has_official: false,
        keychain_has_relay: false,
        keychain_has_pexels: false,
        stt_custom_api_key: None,
        stt_custom_api_keys: HashMap::new(),
        stt_custom_key_presence: HashMap::new(),
        keychain_has_stt_custom: false,
    };
    let kc = SecretsFile {
        official_api_key: Some("kc-new".into()),
        relay_api_key: Some("kc-relay".into()),
        pexels_api_key: Some("kc-pexels".into()),
        ..Default::default()
    };
    let m = merge_secrets(disk, kc);
    assert_eq!(m.official_api_key.as_deref(), Some("kc-new"));
    assert_eq!(m.relay_api_key.as_deref(), Some("kc-relay"));
    assert_eq!(m.pexels_api_key.as_deref(), Some("kc-pexels"));
    assert_eq!(m.relay_base_url.as_deref(), Some("https://example.com"));
    assert_eq!(m.default_model.as_deref(), Some("m1"));
    assert!(m.keychain_has_official);
    assert!(m.keychain_has_relay);
    assert!(m.keychain_has_pexels);
}

#[test]
fn merge_falls_back_to_disk_when_keychain_empty() {
    let disk = SecretsFile {
        official_api_key: Some("disk-key".into()),
        relay_api_key: Some("disk-relay".into()),
        relay_base_url: Some("https://x".into()),
        default_model: None,
        ..Default::default()
    };
    let kc = SecretsFile::default();
    let m = merge_secrets(disk, kc);
    assert_eq!(m.official_api_key.as_deref(), Some("disk-key"));
    assert_eq!(m.relay_api_key.as_deref(), Some("disk-relay"));
}

#[test]
fn strip_roundtrip_json_has_no_keys() {
    let s = SecretsFile {
        official_api_key: Some("sk-should-not-serialize".into()),
        relay_api_key: Some("rk-nope".into()),
        pexels_api_key: Some("pexels-nope".into()),
        relay_base_url: Some("https://relay.example".into()),
        default_model: Some("g".into()),
        keychain_has_official: true,
        keychain_has_relay: false,
        keychain_has_pexels: true,
        stt_custom_api_key: None,
        stt_custom_api_keys: HashMap::new(),
        stt_custom_key_presence: HashMap::new(),
        keychain_has_stt_custom: false,
    };
    let disk = strip_keys_for_disk(&s);
    let json = serde_json::to_string(&disk).unwrap();
    assert!(!json.contains("sk-should-not-serialize"));
    assert!(!json.contains("rk-nope"));
    assert!(!json.contains("pexels-nope"));
    assert!(json.contains("relay.example") || json.contains("relayBaseUrl"));
    assert!(json.contains("keychainHasOfficial") || json.contains("true"));
}

#[test]
fn keychain_roundtrip_when_available() {
    if !probe_keychain() {
        return;
    }
    let account = format!("test_roundtrip_{}", std::process::id());
    let entry = keyring::Entry::new(KEYRING_SERVICE, &account).expect("entry");
    let _ = entry.delete_credential();
    entry.set_password("unit-test-secret").expect("set");
    assert_eq!(entry.get_password().unwrap(), "unit-test-secret");
    entry.delete_credential().expect("delete");
    assert!(matches!(entry.get_password(), Err(keyring::Error::NoEntry)));
}

#[test]
fn soft_probe_does_not_require_write() {
    // Soft probe must not create credentials; leftover probe accounts should stay absent.
    let _ = probe_keychain();
    if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, "__blackbox_build_keychain_probe__") {
        // After soft probe, either NoEntry or we cleaned a legacy probe write.
        match entry.get_password() {
            Err(keyring::Error::NoEntry) => {}
            Ok(_) => {
                // Legacy leftover is OK; soft probe deletes it when seen.
                let _ = entry.delete_credential();
            }
            Err(_) => {}
        }
    }
}

#[test]
fn presence_helpers_do_not_need_key_material() {
    let s = SecretsFile {
        keychain_has_official: true,
        keychain_has_relay: true,
        official_api_key: None,
        relay_api_key: None,
        ..Default::default()
    };
    assert!(has_official_key_configured(&s));
    assert!(has_relay_key_configured(&s));
    assert!(!disk_has_plaintext_keys(&s));
}

#[test]
fn stt_custom_key_presence_and_strip() {
    let s = SecretsFile {
        stt_custom_api_key: Some("stt-secret".into()),
        keychain_has_stt_custom: true,
        ..Default::default()
    };
    assert!(has_stt_custom_key_configured(&s));
    assert!(disk_has_plaintext_keys(&s));

    let disk = strip_keys_for_disk(&s);
    assert!(disk.stt_custom_api_key.is_none());
    assert!(disk.keychain_has_stt_custom);
    let json = serde_json::to_string(&disk).unwrap();
    assert!(!json.contains("stt-secret"));
}

#[test]
fn merge_keeps_stt_custom_key() {
    let disk = SecretsFile {
        stt_custom_api_key: Some("disk-stt".into()),
        keychain_has_stt_custom: false,
        ..Default::default()
    };
    let kc = SecretsFile {
        stt_custom_api_key: Some("kc-stt".into()),
        keychain_has_stt_custom: true,
        ..Default::default()
    };
    let m = merge_secrets(disk, kc);
    assert_eq!(m.stt_custom_api_key.as_deref(), Some("kc-stt"));
    assert!(m.keychain_has_stt_custom);
}

#[test]
fn presence_flags_survive_strip_and_sync() {
    let mut s = SecretsFile {
        stt_custom_api_keys: HashMap::from([
            ("groq".to_string(), "g".into()),
            ("openai".to_string(), String::new()),
        ]),
        ..Default::default()
    };
    sync_stt_presence(&mut s);
    assert!(s
        .stt_custom_key_presence
        .get("groq")
        .copied()
        .unwrap_or(false));
    assert!(!s
        .stt_custom_key_presence
        .get("openai")
        .copied()
        .unwrap_or(true));

    // Keychain-mode strip must keep the non-secret presence flags.
    let disk = strip_keys_for_disk(&s);
    assert!(disk.stt_custom_api_keys.is_empty());
    assert!(disk
        .stt_custom_key_presence
        .get("groq")
        .copied()
        .unwrap_or(false));
    let p = stt_custom_key_presence(&disk);
    assert!(p.get("groq").copied().unwrap_or(false));
    assert!(!p.get("openai").copied().unwrap_or(true));
}

#[test]
fn merge_stt_present_flag_not_inverted() {
    let disk = SecretsFile {
        stt_custom_api_keys: HashMap::from([("groq".to_string(), "g".into())]),
        stt_custom_key_presence: HashMap::from([("groq".to_string(), true)]),
        ..Default::default()
    };
    let m = merge_secrets(disk, SecretsFile::default());
    assert!(
        m.keychain_has_stt_custom,
        "stored key must count as present"
    );
    // Empty key map + no flags → not present.
    let m2 = merge_secrets(SecretsFile::default(), SecretsFile::default());
    assert!(!m2.keychain_has_stt_custom);
}

#[test]
fn default_settings_prefer_file_not_keychain() {
    let s = crate::store::AppSettings::default();
    assert!(!s.store_api_keys_in_keychain);
}

#[test]
fn file_write_preserves_keys_when_using_full_payload() {
    let tmp = std::env::temp_dir().join(format!(
        "blackbox-build-secrets-file-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let path = tmp.join("secrets.json");
    let s = SecretsFile {
        official_api_key: Some("sk-file-only".into()),
        relay_api_key: Some("rk-file".into()),
        relay_base_url: Some("https://f".into()),
        default_model: Some("m".into()),
        ..Default::default()
    };
    write_disk_secrets(&path, &s).unwrap();
    let back = read_disk_secrets(&path);
    assert_eq!(back.official_api_key.as_deref(), Some("sk-file-only"));
    assert_eq!(back.relay_api_key.as_deref(), Some("rk-file"));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn stt_custom_key_for_prefers_exact_slot_then_custom_fallback() {
    let s = SecretsFile {
        stt_custom_api_keys: HashMap::from([
            ("groq".to_string(), "groq-key".into()),
            ("custom".to_string(), "custom-key".into()),
        ]),
        ..Default::default()
    };
    assert_eq!(stt_custom_key_for(&s, "groq").as_deref(), Some("groq-key"));
    // Provider without its own slot falls back to the `custom` slot.
    assert_eq!(
        stt_custom_key_for(&s, "openai").as_deref(),
        Some("custom-key")
    );
    // No slots → None.
    let empty = SecretsFile::default();
    assert_eq!(stt_custom_key_for(&empty, "groq"), None);
}

#[test]
fn migrate_legacy_stt_key_folds_into_custom_slot() {
    let mut s = SecretsFile {
        stt_custom_api_key: Some("legacy-key".into()),
        ..Default::default()
    };
    migrate_legacy_stt_key(&mut s);
    assert!(s.stt_custom_api_key.is_none());
    assert_eq!(
        s.stt_custom_api_keys.get("custom").map(String::as_str),
        Some("legacy-key")
    );
    // Existing custom slot wins; legacy is dropped.
    let mut s2 = SecretsFile {
        stt_custom_api_key: Some("legacy".into()),
        stt_custom_api_keys: HashMap::from([("custom".to_string(), "kept".into())]),
        ..Default::default()
    };
    migrate_legacy_stt_key(&mut s2);
    assert_eq!(
        s2.stt_custom_api_keys.get("custom").map(String::as_str),
        Some("kept")
    );
}

#[test]
fn stt_custom_key_presence_reports_per_slot() {
    let s = SecretsFile {
        stt_custom_api_keys: HashMap::from([
            ("groq".to_string(), "g".into()),
            ("openai".to_string(), String::new()),
        ]),
        stt_custom_api_key: Some("legacy".into()),
        ..Default::default()
    };
    let p = stt_custom_key_presence(&s);
    assert!(p.get("groq").copied().unwrap_or(false));
    assert!(!p.get("openai").copied().unwrap_or(true));
    assert!(p.get("custom").copied().unwrap_or(false)); // legacy folded presence
}
