use super::*;

#[test]
fn normalize_and_name() {
    assert!(!normalize_enabled(false));
    assert!(normalize_enabled(true));
    assert_eq!(
        workflow_name_from_file_name("review-changes.rhai").as_deref(),
        Some("review-changes")
    );
    assert_eq!(
        workflow_name_from_file_name("path/to/Foo.RHAI").as_deref(),
        Some("Foo")
    );
    assert!(workflow_name_from_file_name("notes.md").is_none());
    assert!(workflow_name_from_file_name(".hidden.rhai").is_none());
    assert!(workflow_name_from_file_name("README.rhai").is_none());
    assert!(workflow_name_from_file_name("").is_none());
}

#[test]
fn upserts_top_level_key() {
    let t = set_workflows_enabled_in_toml("", true);
    assert!(t.contains("workflows_enabled = true"));

    let existing = "[ui]\nyolo = false\n\n[subagents]\nenabled = true\n";
    let next = set_workflows_enabled_in_toml(existing, false);
    assert!(next.contains("workflows_enabled = false"));
    let ui_pos = next.find("[ui]").unwrap();
    let key_pos = next.find("workflows_enabled").unwrap();
    assert!(key_pos < ui_pos);
    assert!(next.contains("[subagents]"));
    assert!(next.contains("yolo = false"));

    let again = set_workflows_enabled_in_toml(&next, true);
    assert!(again.contains("workflows_enabled = true"));
    assert_eq!(again.matches("workflows_enabled").count(), 1);
}

#[test]
fn shared_mode_skips_write() {
    // Should not error and must not require a real agent-home path.
    assert!(sync_workflows_to_agent_profile("shared", true).is_ok());
}

#[test]
fn validates_workflow_names() {
    assert!(is_valid_workflow_name("review-changes"));
    assert!(is_valid_workflow_name("Foo_Bar1"));
    assert!(!is_valid_workflow_name(""));
    assert!(!is_valid_workflow_name("../evil"));
    assert!(!is_valid_workflow_name("a/b"));
    assert!(!is_valid_workflow_name("has space"));
    assert!(!is_valid_workflow_name(&"a".repeat(100)));
}

#[test]
fn sanitizes_and_templates() {
    assert_eq!(
        sanitize_workflow_name("  my workflow  ").as_deref(),
        Ok("my-workflow")
    );
    assert_eq!(
        sanitize_workflow_name("find.flaky.rhai").as_deref(),
        Ok("find-flaky")
    );
    assert!(sanitize_workflow_name("../evil").is_err());
    assert!(sanitize_workflow_name("README").is_err());
    let body = default_workflow_template("review-changes").unwrap();
    assert!(body.contains("let meta = #{"));
    assert!(body.contains("review-changes"));
    assert!(body.contains("create-workflow"));
    assert!(!body.contains("parallel("));
}

#[test]
fn create_workflow_template_project_idempotent() {
    let tmp = std::env::temp_dir().join(format!("grok-wf-create-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let r1 =
        create_workflow_template("demo-wf", "project", Some(tmp.to_str().unwrap()), false).unwrap();
    assert!(r1.created);
    assert!(!r1.overwritten);
    assert!(Path::new(&r1.path).is_file());
    let err = create_workflow_template("demo-wf", "project", Some(tmp.to_str().unwrap()), false);
    assert!(err.is_err());
    let r2 =
        create_workflow_template("demo-wf", "project", Some(tmp.to_str().unwrap()), true).unwrap();
    assert!(r2.overwritten);
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn run_mode_and_prompt() {
    assert_eq!(normalize_run_mode("validate"), "validate");
    assert_eq!(normalize_run_mode("launch"), "launch");
    assert_eq!(normalize_run_mode("run"), "launch");
    assert_eq!(normalize_run_mode("nope"), "validate");

    let v = build_workflow_run_prompt("review-changes", "validate");
    assert!(v.contains("validate_only: true"));
    assert!(v.contains("review-changes"));
    let l = build_workflow_run_prompt("review-changes", "launch");
    assert!(l.contains("agent_budget: 8"));
    assert!(!l.contains("validate_only"));
}

#[test]
fn run_args_include_plain_and_approve() {
    let a = workflow_run_args("hello", "validate");
    assert!(a.contains(&"-p".into()));
    assert!(a.contains(&"hello".into()));
    assert!(a.contains(&"--always-approve".into()));
    assert!(a.contains(&"plain".into()));
    assert!(a.contains(&"4".into()));
    let b = workflow_run_args("hello", "launch");
    assert!(b.contains(&"8".into()));
}

#[test]
fn invalid_name_soft_fails_without_spawn() {
    let r = run_workflow("../evil", None, Some("validate"), Some(5_000));
    assert!(!r.ok);
    assert_eq!(r.reason, "invalid_name");
    assert_eq!(r.invoke_path, "headless_workflow_tool");
}
