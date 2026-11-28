use super::*;

#[test]
fn user_home_nonempty() {
    assert!(!user_home().as_os_str().is_empty());
}

#[cfg(windows)]
#[test]
fn windows_process_group_flags_or_both_bits() {
    let flags = windows_process_group_flags();
    assert_eq!(flags, CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    assert_ne!(flags & CREATE_NEW_PROCESS_GROUP, 0);
    assert_ne!(flags & CREATE_NO_WINDOW, 0);
    // CREATE_NO_WINDOW alone must not include the process-group bit.
    assert_eq!(CREATE_NO_WINDOW & CREATE_NEW_PROCESS_GROUP, 0);
}

#[cfg(windows)]
#[test]
fn kill_process_tree_missing_pid_completes_bounded() {
    // Extremely unlikely live PID; taskkill should fail fast / non-zero.
    let started = std::time::Instant::now();
    let _ok = kill_process_tree(u32::MAX - 7);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(6),
        "kill_process_tree must stay within the bounded timeout"
    );
}

#[cfg(not(windows))]
#[test]
fn kill_process_tree_noop_off_windows() {
    assert!(!kill_process_tree(1));
}

#[test]
fn acp_and_bounded_kill_use_async_process_tree_helper() {
    let acp = include_str!("acp_client.rs");
    assert!(
        acp.contains("kill_process_tree_async(pid).await"),
        "AcpClient::kill must await kill_process_tree_async"
    );
    assert!(
        !acp.contains("process_util::kill_process_tree(pid)"),
        "AcpClient::kill must not call sync kill_process_tree on the worker"
    );

    let process = include_str!("session_manager/process.rs");
    assert!(
        process.contains("kill_process_tree_async(pid).await"),
        "kill_acp_bounded fallback must await kill_process_tree_async"
    );
    assert!(
        !process.contains("process_util::kill_process_tree(pid)"),
        "session_manager must not call sync kill_process_tree on the worker"
    );
}

#[test]
fn strip_extended_path_prefix_windows_style() {
    assert_eq!(
        strip_extended_path_prefix(r"\\?\C:\Users\a\b.png"),
        r"C:\Users\a\b.png"
    );
    assert_eq!(
        strip_extended_path_prefix(r"\\?\UNC\server\share\f.png"),
        r"\\server\share\f.png"
    );
    assert_eq!(
        strip_extended_path_prefix(r"C:\Users\a\b.png"),
        r"C:\Users\a\b.png"
    );
    assert_eq!(strip_extended_path_prefix("/Users/a/b"), "/Users/a/b");
    assert_eq!(
        strip_extended_path_prefix("//?/D:/Work/MyProject"),
        r"D:\Work\MyProject"
    );
}

#[test]
fn path_for_editor_strips_windows_extended_prefix() {
    use std::path::Path;
    // Non-existent Windows extended paths still strip — editors must never
    // receive `\\?\` (#928). Host OS does not matter.
    assert_eq!(
        path_for_editor(Path::new(r"\\?\D:\Work\MyProject")),
        r"D:\Work\MyProject"
    );
    assert_eq!(
        path_for_editor(Path::new(r"\\?\UNC\server\share\repo")),
        r"\\server\share\repo"
    );
    assert_eq!(
        path_for_editor(Path::new("//?/D:/Work/MyProject")),
        r"D:\Work\MyProject"
    );
    assert_eq!(
        path_for_editor(Path::new(r"D:\Work\MyProject")),
        r"D:\Work\MyProject"
    );
}

#[test]
fn path_for_editor_keeps_unix_paths() {
    let p = std::env::current_dir().expect("cwd");
    let got = path_for_editor(&p);
    assert!(
        !got.starts_with(r"\\?\"),
        "unix/editor path leaked extended prefix: {got}"
    );
    #[cfg(not(target_os = "windows"))]
    {
        assert!(
            got.starts_with('/'),
            "expected absolute unix path, got {got}"
        );
        assert!(!got.contains('\\'));
    }
}

#[test]
fn ensure_home_env_uses_userprofile_fallback_when_home_absent() {
    // Serialise against other env-mutating tests in this crate.
    let _lock = crate::paths::APP_HOME_ENV_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let prev_home = std::env::var_os("HOME");
    let prev_profile = std::env::var_os("USERPROFILE");
    // Simulate Windows GUI: no HOME, only USERPROFILE (Unix falls back the same way).
    std::env::remove_var("HOME");
    std::env::set_var("USERPROFILE", "/tmp/blackbox-build-win-home-sim");
    assert!(!home_env_present());
    let home = user_home();
    assert_eq!(home, PathBuf::from("/tmp/blackbox-build-win-home-sim"));
    // Must not panic; Command env is opaque so we only assert resolution path.
    let mut cmd = StdCommand::new("true");
    ensure_home_env_std(&mut cmd);
    match prev_home {
        Some(v) => std::env::set_var("HOME", v),
        None => std::env::remove_var("HOME"),
    }
    match prev_profile {
        Some(v) => std::env::set_var("USERPROFILE", v),
        None => std::env::remove_var("USERPROFILE"),
    }
}

#[test]
fn ensure_home_env_skips_when_home_already_set() {
    let _lock = crate::paths::APP_HOME_ENV_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let prev_home = std::env::var_os("HOME");
    std::env::set_var("HOME", "/tmp/blackbox-build-home-test");
    assert!(home_env_present());
    // Should not panic / should be a no-op path.
    let mut cmd = StdCommand::new("true");
    ensure_home_env_std(&mut cmd);
    match prev_home {
        Some(v) => std::env::set_var("HOME", v),
        None => std::env::remove_var("HOME"),
    }
}

#[test]
fn enriched_path_has_separator() {
    if let Some(p) = enriched_path_env() {
        assert!(!p.is_empty());
        #[cfg(target_os = "windows")]
        assert!(p.contains(';') || !p.contains(':'));
    }
}

#[test]
fn user_tool_path_dirs_only_existing() {
    let tmp = std::env::temp_dir().join(format!(
        "blackbox-build-path-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    // Missing install → empty extras from home scan (env may still add some).
    let missing = user_tool_path_dirs(&tmp);
    // No conda under empty temp home; env-based entries may exist.
    for d in &missing {
        assert!(d.is_dir(), "returned non-dir {}", d.display());
    }
    // Create a fake miniconda3/bin → must appear.
    let bin = tmp.join("miniconda3").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let found = user_tool_path_dirs(&tmp);
    assert!(
        found.iter().any(|p| p == &bin),
        "expected {:?} in {:?}",
        bin,
        found
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn nvm_resolves_major_alias_default_to_installed_bin() {
    let tmp = std::env::temp_dir().join(format!(
        "blackbox-build-nvm-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    // Real-world shape: alias/default = "22", install at versions/node/v22.22.0
    let bin = tmp
        .join(".nvm")
        .join("versions")
        .join("node")
        .join("v22.22.0")
        .join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    // Older patch also present — must pick highest.
    let older = tmp
        .join(".nvm")
        .join("versions")
        .join("node")
        .join("v22.9.0")
        .join("bin");
    std::fs::create_dir_all(&older).unwrap();
    let alias_dir = tmp.join(".nvm").join("alias");
    std::fs::create_dir_all(&alias_dir).unwrap();
    std::fs::write(alias_dir.join("default"), "22\n").unwrap();

    let dirs = nvm_node_bin_dirs(&tmp);
    assert_eq!(dirs, vec![bin.clone()], "got {dirs:?}");

    // Also exposed via user_tool_path_dirs.
    let tools = user_tool_path_dirs(&tmp);
    assert!(
        tools.iter().any(|p| p == &bin),
        "expected nvm bin in user_tool_path_dirs: {tools:?}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn nvm_resolves_nested_lts_alias() {
    let tmp = std::env::temp_dir().join(format!(
        "blackbox-build-nvm-lts-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    let bin = tmp
        .join(".nvm")
        .join("versions")
        .join("node")
        .join("v20.18.1")
        .join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let alias = tmp.join(".nvm").join("alias");
    std::fs::create_dir_all(alias.join("lts")).unwrap();
    std::fs::write(alias.join("default"), "lts/iron\n").unwrap();
    std::fs::write(alias.join("lts").join("iron"), "v20.18.1\n").unwrap();

    let dirs = nvm_node_bin_dirs(&tmp);
    assert_eq!(dirs, vec![bin]);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn nvm_falls_back_to_newest_when_default_missing() {
    let tmp = std::env::temp_dir().join(format!(
        "blackbox-build-nvm-fallback-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    let v18 = tmp
        .join(".nvm")
        .join("versions")
        .join("node")
        .join("v18.20.0")
        .join("bin");
    let v22 = tmp
        .join(".nvm")
        .join("versions")
        .join("node")
        .join("v22.22.0")
        .join("bin");
    std::fs::create_dir_all(&v18).unwrap();
    std::fs::create_dir_all(&v22).unwrap();
    // No alias/default
    let dirs = nvm_node_bin_dirs(&tmp);
    assert_eq!(dirs, vec![v22]);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn cmp_loose_semver_orders_patch_and_minor() {
    assert_eq!(
        cmp_loose_semver("22.9.0", "22.22.0"),
        std::cmp::Ordering::Less
    );
    assert_eq!(
        cmp_loose_semver("22.22.0", "22.22.0"),
        std::cmp::Ordering::Equal
    );
    assert_eq!(
        cmp_loose_semver("23.0.0", "22.99.0"),
        std::cmp::Ordering::Greater
    );
}

#[test]
fn enriched_path_includes_existing_tool_dirs() {
    let Some(path) = enriched_path_env() else {
        return;
    };
    let sep = path_list_separator();
    let parts: Vec<&str> = path.split(sep).filter(|s| !s.is_empty()).collect();
    assert!(!parts.is_empty());
    // Dedup preserved: no consecutive identical empties; unique membership.
    let mut seen = std::collections::HashSet::new();
    for p in &parts {
        assert!(seen.insert(*p), "duplicate PATH entry: {p}");
    }
}

#[test]
fn spawn_named_catch_swallows_panic() {
    let (tx, rx) = std::sync::mpsc::channel();
    spawn_named_catch("test-panic-catch", move || {
        let _ = tx.send(());
        panic!("expected test panic");
    });
    // Task should start; panic must not kill the test process.
    let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
    std::thread::sleep(std::time::Duration::from_millis(50));
}
