use super::*;

#[test]
fn scope_key_shell_uses_executable_name() {
    assert_eq!(scope_key("shell", "npm install foo"), "shell:npm");
    assert_eq!(scope_key("shell", "cargo test"), "shell:cargo");
}

#[test]
fn scope_key_fs_write_normalizes_path() {
    let k = scope_key("fs.write", "/Users/me/proj//src/a.rs");
    assert_eq!(k, "fs.write:/Users/me/proj/src/a.rs");
}

#[test]
fn default_policy_is_ask_not_always() {
    assert_eq!(PermissionPolicy::default(), PermissionPolicy::Ask);
}

#[test]
fn effective_permission_defaults_to_ask() {
    assert_eq!(
        effective_permission_policy("", None, None, None),
        PermissionPolicy::Ask
    );
    assert_eq!(
        effective_permission_policy("always_approve", None, None, None),
        PermissionPolicy::AlwaysApprove
    );
}

#[test]
fn effective_permission_cascades_session_over_project_over_global() {
    assert_eq!(
        effective_permission_policy(
            "ask",
            Some(true),
            Some("accept_edits"),
            Some("always_approve"),
        ),
        PermissionPolicy::AlwaysApprove
    );
    assert_eq!(
        effective_permission_policy("ask", Some(true), Some("accept_edits"), None),
        PermissionPolicy::AcceptEdits
    );
    assert_eq!(
        effective_permission_policy("dont_ask", Some(true), None, None),
        PermissionPolicy::DontAsk
    );
}

#[test]
fn untrusted_project_forces_ask_despite_relaxed_tiers() {
    assert_eq!(
        effective_permission_policy(
            "always_approve",
            Some(false),
            Some("always_approve"),
            Some("always_approve"),
        ),
        PermissionPolicy::Ask
    );
    assert_eq!(
        effective_permission_policy("accept_edits", Some(false), Some("accept_edits"), None),
        PermissionPolicy::Ask
    );
}

#[test]
fn empty_session_or_project_tier_falls_through() {
    assert_eq!(
        effective_permission_policy("ask", Some(true), Some(""), Some("  ")),
        PermissionPolicy::Ask
    );
    assert_eq!(
        effective_permission_policy("accept_edits", Some(true), Some(""), None),
        PermissionPolicy::AcceptEdits
    );
}

#[test]
fn session_cache_roundtrip() {
    let mut c = SessionAllowCache::default();
    c.allow("shell:npm".into());
    assert!(c.is_allowed("shell:npm"));
    assert!(!c.is_allowed("shell:rm"));
}

#[test]
fn ask_with_session_cache_auto_allows_in_project() {
    // H05: Allow for session under default Ask chip
    let mut c = SessionAllowCache::default();
    let root = std::env::temp_dir().join("blackbox-build-perm-ask-cache");
    let _ = std::fs::create_dir_all(root.join("src"));
    let inside = root.join("src/a.rs");
    let _ = std::fs::write(&inside, "x");
    let sk = scope_key("fs.write", &inside.to_string_lossy());
    c.allow(sk.clone());

    assert!(
        may_auto_allow(
            PermissionPolicy::Ask,
            &c,
            &sk,
            Some(&root),
            &inside.to_string_lossy(),
            "write",
            "",
        ),
        "Ask + session cache hit + in-project must auto-allow (H05)"
    );
}

#[test]
fn ask_with_session_cache_never_outside() {
    let mut c = SessionAllowCache::default();
    let root = std::env::temp_dir().join("blackbox-build-perm-ask-out");
    let _ = std::fs::create_dir_all(&root);
    let outside = "/etc/passwd";
    let sk_out = scope_key("fs.write", outside);
    c.allow(sk_out.clone());
    assert!(!may_auto_allow(
        PermissionPolicy::Ask,
        &c,
        &sk_out,
        Some(&root),
        outside,
        "write",
        "",
    ));
}

#[test]
fn ask_without_cache_does_not_auto() {
    let c = SessionAllowCache::default();
    let root = std::env::temp_dir().join("blackbox-build-perm-ask-empty");
    let _ = std::fs::create_dir_all(&root);
    let inside = root.join("f.txt");
    assert!(!may_auto_allow(
        PermissionPolicy::Ask,
        &c,
        "fs.write:/x",
        Some(&root),
        &inside.to_string_lossy(),
        "write",
        "",
    ));
}

#[test]
fn accept_edits_auto_allows_edit_tools() {
    let c = SessionAllowCache::default();
    let root = std::env::temp_dir().join("blackbox-build-perm-accept");
    let _ = std::fs::create_dir_all(&root);
    let inside = root.join("f.txt");
    let _ = std::fs::write(&inside, "x");
    assert!(may_auto_allow(
        PermissionPolicy::AcceptEdits,
        &c,
        "write:x",
        Some(&root),
        &inside.to_string_lossy(),
        "search_replace",
        "",
    ));
    assert!(!may_auto_allow(
        PermissionPolicy::AcceptEdits,
        &c,
        "bash:x",
        Some(&root),
        "ls",
        "run_terminal_command",
        "ls -la",
    ));
}

#[test]
fn download_into_project_is_auto_allowed() {
    let c = SessionAllowCache::default();
    let root = std::env::temp_dir().join("blackbox-build-perm-dl");
    let _ = std::fs::create_dir_all(root.join("outputs"));
    let dest = root.join("outputs/kitten.png");
    let cmd = format!(
        "mkdir -p {}/outputs && curl -sL -o {} \"https://example.com/a.png\"",
        root.display(),
        dest.display()
    );
    assert!(is_download_command(&cmd));
    assert!(may_auto_allow(
        PermissionPolicy::AllowForSession,
        &c,
        "execute:run_terminal_command",
        Some(&root),
        "",
        "run_terminal_command",
        &cmd,
    ));
    assert!(may_auto_allow(
        PermissionPolicy::Ask,
        &c,
        "execute:run_terminal_command",
        Some(&root),
        "",
        "run_terminal_command",
        &cmd,
    ));
}

#[test]
fn download_without_dest_not_auto_allowed() {
    let c = SessionAllowCache::default();
    let root = std::env::temp_dir().join("blackbox-build-perm-dl-cwd");
    let _ = std::fs::create_dir_all(&root);
    let cmd = "curl -sL -O https://example.com/a.png";
    assert!(is_download_command(cmd));
    assert!(!may_auto_allow(
        PermissionPolicy::Ask,
        &c,
        "execute:run_terminal_command",
        Some(&root),
        "",
        "run_terminal_command",
        cmd,
    ));
    assert!(may_auto_allow(
        PermissionPolicy::AlwaysApprove,
        &c,
        "execute:run_terminal_command",
        Some(&root),
        "",
        "run_terminal_command",
        cmd,
    ));
}

#[test]
fn download_outside_project_not_auto_allowed() {
    let c = SessionAllowCache::default();
    let root = std::env::temp_dir().join("blackbox-build-perm-dl-out");
    let _ = std::fs::create_dir_all(&root);
    let cmd = "curl -sL -o /etc/passwd https://example.com/x";
    assert!(is_download_command(cmd));
    assert!(!may_auto_allow(
        PermissionPolicy::AllowForSession,
        &c,
        "execute:run_terminal_command",
        Some(&root),
        "",
        "run_terminal_command",
        cmd,
    ));
}

#[test]
fn extract_shell_command_from_raw() {
    let raw = serde_json::json!({
        "toolCall": {
            "rawInput": { "command": "curl -o out.png https://x" }
        }
    });
    assert_eq!(extract_shell_command(&raw), "curl -o out.png https://x");
}

#[test]
fn permission_preview_prefers_command_not_raw_json() {
    let raw = serde_json::json!({
        "sessionId": "01aa",
        "options": [
            {"kind": "allow_once", "optionId": "allow-once"},
            {"kind": "reject_once", "optionId": "reject-once"}
        ],
        "toolCall": {
            "title": "Execute `python ./get_context.py`",
            "rawInput": { "command": "python ./get_context.py" }
        }
    });
    assert_eq!(
        permission_preview_text(&raw, "Execute `python ./get_context.py`"),
        "python ./get_context.py"
    );
    let options_only = serde_json::json!({
        "options": [{"kind": "allow_once", "optionId": "allow-once"}],
        "sessionId": "01aa"
    });
    assert_eq!(
        permission_preview_text(&options_only, "Execute `python ./get_context.py`"),
        "Execute `python ./get_context.py`"
    );
    assert!(!permission_preview_text(&options_only, "Tool permission").contains('{'));
}

#[test]
fn relative_traversal_is_outside_project() {
    let root = std::env::temp_dir().join("blackbox-build-perm-trav");
    let _ = std::fs::create_dir_all(&root);
    // Non-existent relative escape
    assert!(
        is_outside_project(&root, "../../.ssh/id_rsa"),
        "relative .. escape must be outside"
    );
    assert!(is_outside_project(
        &root,
        &format!("{}/../../.ssh/id_rsa", root.display())
    ));
    // Inside relative
    let _ = std::fs::create_dir_all(root.join("src"));
    assert!(!is_outside_project(&root, "src/a.rs"));
}

#[test]
fn lexical_normalize_pops_parent() {
    let p = PathBuf::from("/Users/me/proj/src/../../.ssh/id_rsa");
    let n = lexical_normalize(&p);
    assert_eq!(n, PathBuf::from("/Users/me/.ssh/id_rsa"));
}

#[test]
fn outside_project_never_auto_via_session_cache() {
    let mut c = SessionAllowCache::default();
    let root = std::env::temp_dir().join("blackbox-build-perm-proj");
    let _ = std::fs::create_dir_all(&root);
    let inside = root.join("src/a.rs");
    let _ = std::fs::create_dir_all(inside.parent().unwrap());
    let _ = std::fs::write(&inside, "x");
    let sk = scope_key("fs.write", &inside.to_string_lossy());
    c.allow(sk.clone());
    assert!(may_auto_allow(
        PermissionPolicy::AllowForSession,
        &c,
        &sk,
        Some(&root),
        &inside.to_string_lossy(),
        "write",
        "",
    ));
    let outside = "/etc/passwd";
    let sk_out = scope_key("fs.write", outside);
    c.allow(sk_out.clone());
    assert!(!may_auto_allow(
        PermissionPolicy::AllowForSession,
        &c,
        &sk_out,
        Some(&root),
        outside,
        "write",
        "",
    ));
}

#[test]
fn pick_option_id_prefers_kind() {
    let opts = serde_json::json!([
        {"optionId": "allow-once", "name": "Allow once", "kind": "allow_once"},
        {"optionId": "always-allow", "name": "Allow always", "kind": "allow_always"},
        {"optionId": "reject-once", "name": "Reject", "kind": "reject_once"}
    ]);
    assert_eq!(
        pick_option_id(&opts, "allow_once").as_deref(),
        Some("allow-once")
    );
    assert_eq!(
        pick_option_id(&opts, "reject_once").as_deref(),
        Some("reject-once")
    );
    assert_eq!(
        pick_option_id(&opts, "allow_always").as_deref(),
        Some("always-allow")
    );
}

#[test]
fn fallback_wire_ids_are_hyphenated_cli_tokens() {
    let empty = serde_json::json!([]);
    assert_eq!(resolve_allow_once_option_id(&empty), "allow-once");
    assert_eq!(resolve_always_allow_option_id(&empty), "always-allow");
    assert_eq!(resolve_reject_option_id(&empty), "reject-once");
    // Bash session-scoped id from CLI options list
    let bash = serde_json::json!([
        {"optionId": "allow-once", "kind": "allow_once"},
        {"optionId": "allow-always-command", "kind": "allow_always"},
        {"optionId": "reject-once", "kind": "reject_once"}
    ]);
    assert_eq!(
        resolve_always_allow_option_id(&bash),
        "allow-always-command"
    );
}

#[test]
fn resolve_always_allow_matches_allow_always_bash_kind() {
    let bash = serde_json::json!([
        {"optionId": "allow-once", "kind": "allow_once"},
        {"optionId": "allow-always-command", "kind": "allow_always_bash"},
        {"optionId": "reject-once", "kind": "reject_once"}
    ]);
    assert_eq!(
        resolve_always_allow_option_id(&bash),
        "allow-always-command"
    );
}

#[test]
fn coerce_rewrites_generic_always_allow_to_shell_command_id() {
    // UI fallback when options were empty/missing → always-allow, but CLI
    // shell only lists allow-always-command → unknown permission option.
    let bash = serde_json::json!([
        {"optionId": "allow-once", "kind": "allow_once"},
        {"optionId": "allow-always-command", "kind": "allow_always"},
        {"optionId": "reject-once", "kind": "reject_once"}
    ]);
    assert_eq!(
        coerce_wire_option_id("allow_session", Some("always-allow"), &bash),
        "allow-always-command"
    );
    assert_eq!(
        coerce_wire_option_id("allow_session", Some("allow-always"), &bash),
        "allow-always-command"
    );
    // Valid client id passes through as the wire form from the list.
    assert_eq!(
        coerce_wire_option_id("allow_session", Some("allow-always-command"), &bash),
        "allow-always-command"
    );
    assert_eq!(
        coerce_wire_option_id("allow_once", Some("allow-once"), &bash),
        "allow-once"
    );
    assert_eq!(
        coerce_wire_option_id("deny", Some("reject-once"), &bash),
        "reject-once"
    );
}

#[test]
fn empty_options_session_fallback_is_tool_scoped() {
    let empty = serde_json::json!([]);
    // #542: shell + empty options must not send generic always-allow.
    assert_eq!(
        coerce_wire_option_id_for_tool(
            "allow_session",
            Some("always-allow"),
            &empty,
            "run_terminal_command",
        ),
        "allow-always-command"
    );
    assert_eq!(
        coerce_wire_option_id_for_tool("allow_session", Some("always-allow"), &empty, "web_fetch",),
        "allow-always-domain"
    );
    assert_eq!(
        coerce_wire_option_id_for_tool("allow_session", Some("always-allow"), &empty, "use_tool",),
        "allow-always-mcp"
    );
    assert_eq!(
        fallback_always_allow_for_tool("execute"),
        "allow-always-command"
    );
    // Unknown tools still use the generic CLI session id.
    assert_eq!(
        coerce_wire_option_id_for_tool(
            "allow_session",
            Some("always-allow"),
            &empty,
            "search_replace",
        ),
        "allow-always"
    );
    assert_eq!(
        coerce_wire_option_id_for_tool("allow_session", Some("always-allow"), &empty, "write",),
        "allow-always"
    );
}

#[test]
fn session_allow_without_session_option_uses_allow_once() {
    // #600: write/edit tools list allow-once + reject only. Sending
    // always-allow cancels the turn with "unknown permission option".
    let write = serde_json::json!([
        {"optionId": "allow-once", "kind": "allow_once"},
        {"optionId": "reject-once", "kind": "reject_once"}
    ]);
    assert_eq!(
        coerce_wire_option_id("allow_session", Some("always-allow"), &write),
        "allow-once"
    );
    // Write fixture publishes `allow-always`; client always-allow must alias.
    let write_session = serde_json::json!([
        {"optionId": "allow-once", "kind": "allow_once"},
        {"optionId": "allow-always", "kind": "allow_always"},
        {"optionId": "reject-once", "kind": "reject_once"}
    ]);
    assert_eq!(
        coerce_wire_option_id("allow_session", Some("always-allow"), &write_session),
        "allow-always"
    );
    assert_eq!(
        coerce_wire_option_id_for_tool(
            "allow_session",
            Some("always-allow"),
            &write,
            "search_replace",
        ),
        "allow-once"
    );
}

#[test]
fn extract_path_from_tool_call_payload() {
    let raw = serde_json::json!({
        "toolCall": {
            "toolCallId": "c1",
            "title": "Write file",
            "locations": [{"path": "/Users/me/proj/a.txt"}]
        }
    });
    assert_eq!(extract_path_target(&raw), "/Users/me/proj/a.txt");
}

#[test]
fn shell_execute_title_with_windows_path_is_not_path_target() {
    let raw = serde_json::json!({
        "toolCall": {
            "title": "Execute `Get-ChildItem 'F:\\AppData\\SogouInput'`",
            "rawInput": { "command": "Get-ChildItem 'F:\\AppData\\SogouInput'" }
        }
    });
    assert_eq!(
        permission_path_target(&raw, "run_terminal_command"),
        "",
        "Windows shell titles contain '\\' but are not fs paths"
    );
    assert_eq!(permission_path_target(&raw, "execute"), "",);
}

#[test]
fn session_family_allow_covers_other_commands_same_tool() {
    let mut c = SessionAllowCache::default();
    c.allow("run_terminal_command:Write-Host".into());
    c.allow_tool_family("run_terminal_command");
    assert!(c.is_allowed("run_terminal_command:Write-Host"));
    assert!(c.is_allowed("run_terminal_command:Get-Process"));
    assert!(!c.is_allowed("web_fetch:https://example.com"));
}

#[test]
fn allow_for_session_family_cache_auto_allows_other_shell() {
    let mut c = SessionAllowCache::default();
    c.allow("run_terminal_command:Write-Host".into());
    c.allow_tool_family("run_terminal_command");
    assert!(may_auto_allow(
        PermissionPolicy::AllowForSession,
        &c,
        "run_terminal_command:Get-ChildItem",
        None,
        "",
        "run_terminal_command",
        "Get-ChildItem F:\\AppData\\SogouInput",
    ));
    let ask_only = SessionAllowCache::default();
    assert!(!may_auto_allow(
        PermissionPolicy::Ask,
        &ask_only,
        "run_terminal_command:Get-ChildItem",
        None,
        "",
        "run_terminal_command",
        "Get-ChildItem F:\\AppData\\SogouInput",
    ));
}

#[test]
fn ask_chip_session_allow_stays_command_scoped() {
    let mut c = SessionAllowCache::default();
    c.allow("run_terminal_command:Write-Host".into());
    assert!(may_auto_allow(
        PermissionPolicy::Ask,
        &c,
        "run_terminal_command:Write-Host",
        None,
        "",
        "run_terminal_command",
        "Write-Host hi",
    ));
    assert!(!may_auto_allow(
        PermissionPolicy::Ask,
        &c,
        "run_terminal_command:Get-Process",
        None,
        "",
        "run_terminal_command",
        "Get-Process",
    ));
}
