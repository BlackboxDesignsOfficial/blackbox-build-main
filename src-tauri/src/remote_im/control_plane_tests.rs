use super::*;

fn proj(id: &str, name: &str, path: &str) -> TrustedProject {
    TrustedProject {
        id: id.into(),
        name: name.into(),
        path: path.into(),
    }
}

fn sess(id: &str, project_id: &str, title: &str, agent: Option<&str>) -> AppSessionEntry {
    AppSessionEntry {
        id: id.into(),
        project_id: Some(project_id.into()),
        title: title.into(),
        agent_session_id: agent.map(|s| s.into()),
        updated_at: "2026-01-01T00:00:00Z".into(),
    }
}

#[test]
fn app_session_move_retargets_matching_binding() {
    let mut b = ScopeBinding::fresh("/tmp/old");
    b.local_session_id = "app-1".into();
    b.project_id = Some("old".into());
    b.agent_session_id = Some("agent-old".into());
    b.pending_mode = PendingMode::Continue;
    b.turn_count = 4;
    let next =
        binding_after_app_session_move(&b, "app-1", Some("new".into()), "/tmp/new").expect("match");
    assert_eq!(next.project_id.as_deref(), Some("new"));
    assert_eq!(next.work_dir, "/tmp/new");
    assert!(next.agent_session_id.is_none());
    assert_eq!(next.pending_mode, PendingMode::New);
    assert!(binding_after_app_session_move(&b, "other", Some("new".into()), "/tmp/new").is_none());
}

#[test]
fn project_bind_clears_agent_session_next_is_new() {
    let mut b = ScopeBinding::fresh("/tmp/old");
    b.agent_session_id = Some("old-agent".into());
    b.pending_mode = PendingMode::Continue;
    b.turn_count = 3;
    let p = proj("p1", "Demo", "/Users/me/demo");
    let next = binding_after_project_select(&b, &p);
    assert_eq!(next.project_id.as_deref(), Some("p1"));
    assert_eq!(next.work_dir, "/Users/me/demo");
    assert!(next.agent_session_id.is_none());
    assert_eq!(next.pending_mode, PendingMode::New);
    assert_eq!(next.turn_count, 0);
    match resolve_turn_intent(&next) {
        TurnIntent::NewSession { work_dir } => assert_eq!(work_dir, "/Users/me/demo"),
        other => panic!("expected NewSession, got {other:?}"),
    }
}

#[test]
fn resume_pick_sets_agent_session_and_intent() {
    let b = ScopeBinding {
        project_id: Some("p1".into()),
        work_dir: "/Users/me/demo".into(),
        local_session_id: "local".into(),
        agent_session_id: None,
        pending_mode: PendingMode::New,
        turn_count: 0,
        context_usage: None,
        last_compact: None,
    };
    let s = sess("app-sess-1", "p1", "Prior chat", Some("grok-agent-99"));
    let next = binding_after_session_resume(&b, &s);
    assert_eq!(next.agent_session_id.as_deref(), Some("grok-agent-99"));
    assert_eq!(next.pending_mode, PendingMode::Resume);
    match resolve_turn_intent(&next) {
        TurnIntent::ResumeSession {
            agent_session_id,
            work_dir,
        } => {
            assert_eq!(agent_session_id, "grok-agent-99");
            assert_eq!(work_dir, "/Users/me/demo");
        }
        other => panic!("expected ResumeSession, got {other:?}"),
    }
    // After turn, continuity
    let cont = binding_after_agent_turn(&next, Some("grok-agent-99"));
    assert_eq!(cont.pending_mode, PendingMode::Continue);
    assert_eq!(cont.turn_count, 1);
    assert!(matches!(
        resolve_turn_intent(&cont),
        TurnIntent::ResumeSession { .. }
    ));
}

#[test]
fn list_and_pick_from_sessions_index_fixture() {
    let all = vec![
        sess("s1", "p1", "Alpha", Some("a1")),
        sess("s2", "p2", "Other", None),
        sess("s3", "p1", "Beta", Some("a3")),
    ];
    let listed = list_sessions_for_project(&all, Some("p1"));
    assert_eq!(listed.len(), 2);
    assert_eq!(
        pick_session(&listed, "2").map(|s| s.id.as_str()),
        Some("s3")
    );
    assert_eq!(
        pick_session(&listed, "a1").map(|s| s.id.as_str()),
        Some("s1")
    );
    let projects = vec![proj("p1", "One", "/a"), proj("p2", "Two", "/b")];
    assert_eq!(
        pick_project(&projects, "2").map(|p| p.id.as_str()),
        Some("p2")
    );
    let b = ScopeBinding::fresh("/tmp");
    let bound = apply_session_pick(&b, &listed, "1").unwrap();
    assert_eq!(bound.agent_session_id.as_deref(), Some("a1"));
    assert_eq!(bound.pending_mode, PendingMode::Resume);
}

#[test]
fn invalid_session_pick_errors_not_fake_keep() {
    let b = ScopeBinding::fresh("/tmp");
    let sessions = vec![sess("s1", "p1", "Only", Some("a1"))];
    let err = apply_session_pick(&b, &sessions, "99").unwrap_err();
    assert!(err.contains("session_not_found"));
    // binding unchanged if caller keeps old
    assert!(b.agent_session_id.is_none());
}

#[test]
fn card_action_roundtrip_project_session_and_account() {
    let a = CardAction::Project { id: "p1".into() };
    let enc = encode_card_action(&a);
    assert_eq!(parse_card_action(&enc), Some(a));
    let b = CardAction::Session { id: "s9".into() };
    assert_eq!(parse_card_action(&encode_card_action(&b)), Some(b));
    assert_eq!(
        parse_card_action(r#"{"value":"{\"kind\":\"project\",\"id\":\"px\"}"}"#),
        Some(CardAction::Project { id: "px".into() })
    );
    assert_eq!(
        parse_card_action("project:abc"),
        Some(CardAction::Project { id: "abc".into() })
    );
    assert_eq!(
        parse_card_action("account:user-1"),
        Some(CardAction::Account {
            id: "user-1".into()
        })
    );
    assert_eq!(
        parse_card_action("page:session:3"),
        Some(CardAction::Page {
            menu: "session".into(),
            page: 3,
        })
    );
}

#[test]
fn interactive_channels_use_cards_weixin_does_not() {
    assert!(channel_uses_cards("feishu"));
    assert!(channel_uses_cards("lark"));
    assert!(channel_uses_cards("dingtalk"));
    assert!(channel_uses_cards("telegram"));
    assert!(!channel_uses_cards("weixin"));
    assert!(channel_uses_cards_with_options(
        "weixin",
        Some(&serde_json::json!({ "enable_card": true })),
    ));
    assert!(!channel_uses_cards_with_options(
        "feishu",
        Some(&serde_json::json!({ "presenter": "text" })),
    ));
}

#[test]
fn card_builders_emit_button_values_that_parse() {
    let projects = vec![proj("p1", "Demo", "/d")];
    let card = build_feishu_project_card(&projects, "zh");
    let actions = &card["elements"][1]["actions"];
    // Feishu value is object with action key (cc-connect style)
    let val = &actions[0]["value"];
    assert!(val.is_object(), "feishu button value must be object: {val}");
    assert_eq!(
        val.get("action").and_then(|x| x.as_str()),
        Some("project:p1")
    );
    assert_eq!(
        parse_card_action_value(val),
        Some(CardAction::Project { id: "p1".into() })
    );
    // Simulated Feishu callback envelope
    let envelope = serde_json::json!({
        "header": { "event_type": "card.action.trigger" },
        "event": { "action": { "value": val.clone() } }
    });
    let content = crate::remote_im::channels::feishu::card_action_to_content(&envelope)
        .expect("card action content");
    assert!(content.starts_with("__card_action__:"));
    let rest = content.strip_prefix("__card_action__:").unwrap();
    assert_eq!(
        parse_card_action(rest),
        Some(CardAction::Project { id: "p1".into() })
    );

    let sessions = vec![sess("s1", "p1", "T", Some("ag"))];
    let sc = build_feishu_session_card(&sessions, "zh");
    let val2 = &sc["elements"][1]["actions"][0]["value"];
    assert_eq!(
        parse_card_action_value(val2),
        Some(CardAction::Session { id: "s1".into() })
    );
    let dc = build_dingtalk_project_card(&projects, "zh");
    let aid = dc["contents"][1]["actions"][0]["actionId"]
        .as_str()
        .unwrap();
    assert_eq!(
        parse_card_action(aid),
        Some(CardAction::Project { id: "p1".into() })
    );

    let tc = build_telegram_project_card(&projects, "zh", 0);
    let callback = tc["reply_markup"]["inline_keyboard"][0][0]["callback_data"]
        .as_str()
        .unwrap();
    assert_eq!(callback, "project:p1");
    assert!(callback.len() <= 64);
}

#[test]
fn telegram_project_card_paginates_and_keeps_global_actions() {
    let projects: Vec<TrustedProject> = (1..=25)
        .map(|i| proj(&format!("p{i}"), &format!("Project {i}"), "/tmp"))
        .collect();
    let card = build_telegram_project_card(&projects, "en", 1);
    let keyboard = card["reply_markup"]["inline_keyboard"].as_array().unwrap();
    assert_eq!(
        keyboard[0][0]["callback_data"].as_str(),
        Some("project:p21")
    );
    assert!(keyboard.iter().any(|row| {
        row[0]["callback_data"]
            .as_str()
            .map(|value| value == "page:project:0")
            .unwrap_or(false)
    }));
    assert!(card["text"].as_str().unwrap().contains("Page 2 / 2"));
}

#[test]
fn pick_project_accepts_feishu_button_label() {
    let projects = vec![proj("p1", "塔家军", "/a"), proj("p2", "cc-workspace", "/b")];
    assert_eq!(
        pick_project(&projects, "2. cc-workspace").map(|p| p.id.as_str()),
        Some("p2")
    );
    assert_eq!(
        pick_project(&projects, "2").map(|p| p.id.as_str()),
        Some("p2")
    );
    assert_eq!(
        apply_project_pick(&ScopeBinding::fresh("/tmp"), &projects, "2. cc-workspace")
            .unwrap()
            .project_id
            .as_deref(),
        Some("p2")
    );
}

#[test]
fn card_action_applies_same_as_text_pick() {
    let projects = vec![proj("p1", "A", "/a"), proj("p2", "B", "/b")];
    let b = ScopeBinding::fresh("/tmp");
    let via_text = apply_project_pick(&b, &projects, "2").unwrap();
    let via_card = apply_project_pick(&b, &projects, "p2").unwrap();
    assert_eq!(via_text.work_dir, via_card.work_dir);
    assert_eq!(via_text.project_id, via_card.project_id);
    assert_eq!(via_text.pending_mode, PendingMode::New);

    let sessions = vec![
        sess("s1", "p2", "One", Some("ag1")),
        sess("s2", "p2", "Two", Some("ag2")),
    ];
    let t = apply_session_pick(&via_text, &sessions, "1").unwrap();
    let c = apply_session_pick(&via_text, &sessions, "s1").unwrap();
    assert_eq!(t.agent_session_id, c.agent_session_id);
    assert_eq!(t.pending_mode, PendingMode::Resume);
}

#[test]
fn grok_cli_args_include_resume_when_set() {
    let with = grok_turn_cli_args("hi", Some("sess-1"), true);
    assert!(with
        .windows(2)
        .any(|w| w[0] == "--resume" && w[1] == "sess-1"));
    let without = grok_turn_cli_args("hi", None, false);
    assert!(!without.iter().any(|a| a == "--resume"));
}

#[test]
fn grok_cli_args_default_streaming_json() {
    let args = grok_turn_cli_args("hi", None, false);
    assert!(args
        .windows(2)
        .any(|w| { w[0] == "--output-format" && w[1] == "streaming-json" }));
    assert!(!args.iter().any(|a| a == "--include-partial-messages"));
}

#[test]
fn grok_cli_args_partial_with_messages_format() {
    let args = grok_turn_cli_args_with_stream(
        "hi",
        None,
        false,
        "streaming-messages-json",
        &["--include-partial-messages"],
    );
    assert!(args
        .windows(2)
        .any(|w| { w[0] == "--output-format" && w[1] == "streaming-messages-json" }));
    assert!(args.iter().any(|a| a == "--include-partial-messages"));
}

#[test]
fn multi_turn_resume_id_propagates() {
    // Simulates: resume pick → turn1 returns sid → turn2 still resumes
    let b0 = ScopeBinding {
        project_id: Some("p1".into()),
        work_dir: "/w".into(),
        local_session_id: "l".into(),
        agent_session_id: None,
        pending_mode: PendingMode::New,
        turn_count: 0,
        context_usage: None,
        last_compact: None,
    };
    let s = sess("app1", "p1", "Chat", Some("agent-xyz"));
    let b1 = binding_after_session_resume(&b0, &s);
    let intent1 = resolve_turn_intent(&b1);
    assert!(matches!(
        intent1,
        TurnIntent::ResumeSession {
            agent_session_id: ref id,
            ..
        } if id == "agent-xyz"
    ));
    let b2 = binding_after_agent_turn(&b1, Some("agent-xyz"));
    let intent2 = resolve_turn_intent(&b2);
    match intent2 {
        TurnIntent::ResumeSession {
            agent_session_id, ..
        } => assert_eq!(agent_session_id, "agent-xyz"),
        _ => panic!("second turn must resume"),
    }
    // CLI path for turn 2
    let args = grok_turn_cli_args("follow up", Some("agent-xyz"), false);
    assert!(args.contains(&"--resume".into()));
}

#[test]
fn old_scope_binding_json_defaults_context_fields() {
    let binding: ScopeBinding = serde_json::from_value(serde_json::json!({
        "projectId": "p1",
        "workDir": "/tmp/project",
        "localSessionId": "local-1",
        "agentSessionId": "agent-1",
        "pendingMode": "continue",
        "turnCount": 2
    }))
    .expect("old persisted binding should still deserialize");
    assert!(binding.context_usage.is_none());
    assert!(binding.last_compact.is_none());
}
