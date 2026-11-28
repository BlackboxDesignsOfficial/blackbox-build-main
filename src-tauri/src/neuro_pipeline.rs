//! The neurosymbolic / semantic pipeline wherever a prompt reaches the main AI
//! model. The app's composer and the Coding Agent pack their prompts in the
//! front end (`contextPackSend.ts`); everything else that prompts the model
//! (automations, the session API, voice, the phone mirror, Remote IM) goes
//! through `pack` here. A regular chat (the Chats section) is a conversation:
//! it gets memory from the user's earlier chats and the chat line, never a plan
//! or anything about workspaces; other sessions get memory for their folder, a
//! plan when the folder has code, and the memory line. Prompts the front end
//! already packed, and slash commands, pass through untouched.
//!
//! `remember_exchange` is cross-chat memory: a finished exchange is kept as one
//! insight in the Chats memory (the general workspace), so other chats recall it.
//! `CHAT_RULES` go to the CLI of every regular chat (`--rules`), so it talks
//! with the user instead of treating its folder as a project.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::neuro_memory::{project_key, with_memory, SearchOptions};

/// Markers the front end's pipeline leaves on a prompt it packed.
const PACKED_MARKS: [&str; 9] = [
    "=== NEUROSYMBOLIC",
    "=== CONTEXT PACK",
    "=== MEMORY",
    "=== PLAN",
    "=== RECALLED",
    "=== CHAT",
    "[symbolic side:",
    "[memory:",
    "[chat:",
];

/// Entries recalled onto one prompt at most.
const RECALL_LIMIT: usize = 6;
const RECALL_ENTRY_CHARS: usize = 500;
/// Packing never holds a prompt up longer than this; past it the prompt goes as it is.
pub const PACK_BUDGET: Duration = Duration::from_secs(12);

pub const PROTOCOL_LINE: &str = "[memory: what this app's pipeline recalled for this message is above; build on it, the user's words win when they differ. Record durable facts the user states (preferences, facts about them or their work, decisions) with neuro_record in one sentence when that tool is available.]";

/// A regular chat's line on a prompt packed here (the front end sends the full chat protocol).
pub const CHAT_LINE: &str = "[chat: a conversation in the app's Chats section, not a project; answer directly and build on MEMORY above when present, the user's words win. Record durable facts the user states with neuro_record when that tool is available.]";

/// Session rules (`grok --rules`) for every regular chat.
pub const CHAT_RULES: &str = "This session is a conversation in Blackbox Build's Chats section, not a coding session. Talk with the user and answer directly; write code in your replies when they ask for it. The working folder is only scratch space for this chat: do not explore, list or change files in it, run shell commands, or talk about workspaces, projects or the folder, unless the user asks for something that needs it. Use your other tools, this chat's plugins and skills, and connected tools whenever they help with what the user asks. Files and images the user attaches are theirs to show you: read them, and look at images with your own vision. If this chat has its own system prompt, it decides who you are here; these notes only describe the app.";

/// The header the user's own chat rules (Chat settings → rules) get after `CHAT_RULES`.
pub const USER_RULES_HEADER: &str =
    "The user's own rules for this chat follow; where they differ from the notes above, they win:";

/// A regular chat (the Chats section), as opposed to the Coding Agent's and
/// automations' sessions (created scheduled) and git-worktree sessions.
pub fn chat_session(meta: &crate::store::SessionMeta) -> bool {
    !meta.scheduled && !meta.is_worktree_session
}

/// A session's own rules, with the chat rules first for a regular chat (the
/// user's rules after them, and they win).
pub fn with_chat_rules(user: Option<&str>, chat: bool) -> Option<String> {
    let user = user.map(str::trim).filter(|s| !s.is_empty());
    match (chat, user) {
        (true, Some(u)) => Some(format!("{CHAT_RULES}\n\n{USER_RULES_HEADER}\n{u}")),
        (true, None) => Some(CHAT_RULES.to_string()),
        (false, u) => u.map(str::to_string),
    }
}

/// What a regular chat's Chat settings mean for the conversation, for prompts
/// packed here (the front end also sends the chat's note). None when nothing is set.
pub fn chat_settings_block(meta: &crate::store::SessionMeta) -> Option<String> {
    let set = |v: &Option<String>| v.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
    let mut lines: Vec<String> = Vec::new();
    if set(&meta.system_prompt_override) {
        lines.push("• This chat has its own system prompt: it decides who you are here; the app's chat notes only describe the app.".into());
    }
    if set(&meta.extra_rules) {
        lines.push("• This chat has its own rules (in your instructions): follow them; where they differ from the app's chat notes, they win.".into());
    }
    if let Some(n) = meta.max_agent_turns.filter(|n| *n > 0) {
        lines.push(format!(
            "• Tool steps per message in this chat: up to {n}. Answer within them."
        ));
    }
    let plugins = meta.plugin_dirs.len();
    if plugins > 0 {
        let what = if plugins == 1 {
            "plugin folder is"
        } else {
            "plugin folders are"
        };
        lines.push(format!("• {plugins} {what} loaded for this chat: use their skills and commands when they help with what the user asks."));
    }
    if lines.is_empty() {
        return None;
    }
    Some(format!(
        "=== THIS CHAT'S SETTINGS (Chat settings, set by the user) ===\n{}",
        lines.join("\n")
    ))
}

/// A prompt the front end already packed, or a slash command (never packed).
pub fn passes_through(text: &str) -> bool {
    let t = text.trim_start();
    t.is_empty() || t.starts_with('/') || PACKED_MARKS.iter().any(|m| text.contains(m))
}

fn clip(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// Memory for a prompt: words (BM25 with code synonyms) and meaning (the
/// embedding model), this workspace's entries and resembling ones first.
/// `only`: keep this folder's entries alone (a chat recalls its own chats).
fn recall(task: &str, project: Option<&str>, only: bool) -> Vec<String> {
    let key = project.and_then(project_key);
    // A scoped recall looks further down the ranking, then keeps one folder's entries.
    let depth = if only {
        RECALL_LIMIT * 20
    } else {
        RECALL_LIMIT
    };
    let similar = project
        .map(crate::neuro_profile::similarities_for_path)
        .unwrap_or_default();
    let words = with_memory(|m| {
        m.search(
            task,
            depth,
            &SearchOptions {
                types: Vec::new(),
                project: key.clone(),
                min_score: None,
                min_matched: 2,
                mark_used: false,
                include_core: false,
                similar: similar.clone(),
            },
        )
    });
    let meaning =
        crate::neuro_meaning::search(task, project, depth, crate::neuro_meaning::MIN_SIMILARITY)
            .map(|r| r.hits)
            .unwrap_or_default();
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    let both = words
        .into_iter()
        .map(|h| h.entry)
        .chain(meaning.into_iter().map(|h| h.entry));
    for entry in both {
        if only && entry.project != key {
            continue;
        }
        if out.len() >= RECALL_LIMIT || !seen.insert(entry.id.clone()) {
            continue;
        }
        out.push(format!(
            "• [{}] {}",
            entry.kind,
            clip(&entry.content, RECALL_ENTRY_CHARS)
        ));
    }
    out
}

/// The prompt with what the pipeline knows for it (blocking: memory, the
/// embedding model and the planner). `cwd` is the session's folder; for a
/// regular chat (`chat`) it is the Chats folder, and no plan is made.
pub fn pack(text: &str, cwd: Option<&Path>, chat: bool, settings: Option<&str>) -> String {
    if passes_through(text) {
        return text.to_string();
    }
    let task = text.trim();
    let project = cwd.map(|p| p.to_string_lossy().into_owned());
    let mut blocks: Vec<String> = Vec::new();
    let memory = recall(task, project.as_deref(), chat);
    if !memory.is_empty() {
        let title = if chat {
            "=== MEMORY (from your earlier chats: words and meaning) ==="
        } else {
            "=== MEMORY (recalled by this app's pipeline for this message: words and meaning, this workspace first) ==="
        };
        blocks.push(format!("{title}\n{}", memory.join("\n")));
    }
    if chat {
        if let Some(s) = settings.map(str::trim).filter(|s| !s.is_empty()) {
            blocks.push(s.to_string());
        }
        blocks.push(CHAT_LINE.to_string());
        return format!("{text}\n\n{}", blocks.join("\n\n"));
    }
    if let Some(root) = cwd.filter(|p| p.is_dir()) {
        let prefer: Vec<String> = Vec::new();
        if let Some(plan) = crate::neuro_agents::plan(crate::neuro_agents::PlanInput {
            root,
            task,
            prefer: &prefer,
        }) {
            blocks.push(plan);
        }
    }
    blocks.push(PROTOCOL_LINE.to_string());
    format!("{text}\n\n{}", blocks.join("\n\n"))
}

/// `pack` from async code: on a plain thread (the embedding client runs its own
/// runtime), within `PACK_BUDGET`; the prompt goes as it is when that runs out.
pub async fn pack_async(
    text: String,
    cwd: Option<PathBuf>,
    chat: bool,
    settings: Option<String>,
) -> String {
    if passes_through(&text) {
        return text;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    let input = text.clone();
    let spawned = std::thread::Builder::new()
        .name("neuro-pipeline".into())
        .spawn(move || {
            let _ = tx.send(pack(&input, cwd.as_deref(), chat, settings.as_deref()));
        });
    if spawned.is_err() {
        return text;
    }
    match tokio::time::timeout(PACK_BUDGET, rx).await {
        Ok(Ok(packed)) => packed,
        _ => text,
    }
}

/// The gist of an answer: prose only (code blocks and markdown dropped), its first sentences.
fn gist(answer: &str, max: usize) -> String {
    let mut prose = String::new();
    let mut in_code = false;
    for line in answer.lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_code = !in_code;
            continue;
        }
        // Code and headings are not what was said.
        if in_code || t.is_empty() || t.starts_with('#') {
            continue;
        }
        let t = t
            .trim_start_matches(['#', '>', '-', '*', '•', ' '])
            .replace("**", "")
            .replace('`', "");
        if !prose.is_empty() {
            prose.push(' ');
        }
        prose.push_str(&t);
        if prose.chars().count() > max * 2 {
            break;
        }
    }
    let mut out = String::new();
    for sentence in prose.split_inclusive(['.', '!', '?']) {
        if !out.is_empty() && out.chars().count() + sentence.chars().count() > max {
            break;
        }
        out.push_str(sentence);
    }
    clip(if out.trim().is_empty() { &prose } else { &out }, max)
}

/// What the user typed: a prompt the pipeline packed ends where its first block starts.
fn user_words(prompt: &str) -> &str {
    let cut = PACKED_MARKS
        .iter()
        .chain(std::iter::once(&"\n=== "))
        .filter_map(|m| prompt.find(m))
        .min()
        .unwrap_or(prompt.len());
    prompt[..cut].trim()
}

/// One exchange as a memory sentence, or None when it is not worth keeping
/// (a greeting, a slash command, an empty or trivial answer).
pub fn exchange_note(prompt: &str, answer: &str, title: Option<&str>) -> Option<String> {
    let prompt = user_words(prompt);
    if prompt.starts_with('/') || prompt.split_whitespace().count() < 3 {
        return None;
    }
    let answer = gist(answer, 360);
    if answer.chars().count() < 40 {
        return None;
    }
    let asked = clip(prompt, 200);
    let note = match title.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => format!(
            "In the chat \"{}\", asked \"{asked}\"; answered: {answer}",
            clip(t, 60)
        ),
        None => format!("Asked \"{asked}\"; answered: {answer}"),
    };
    Some(note)
}

/// Cross-chat memory: keep a finished exchange, scoped to its workspace folder,
/// so the other chats there recall it (by words now, by meaning once its vector
/// is filled in the background). Blocking. True when something was kept.
pub fn remember_exchange(
    project: Option<&str>,
    prompt: &str,
    answer: &str,
    title: Option<&str>,
    source: &str,
    session: Option<&str>,
) -> bool {
    let Some(note) = exchange_note(prompt, answer, title) else {
        return false;
    };
    let mut tags: Vec<String> = vec!["chat".into()];
    tags.extend(
        crate::neuro_memory::query_terms(prompt)
            .into_iter()
            .filter(|w| w.len() >= 4)
            .take(6),
    );
    let mut meta = serde_json::Map::new();
    meta.insert(
        "source".into(),
        serde_json::Value::String(source.to_string()),
    );
    if let Some(s) = session {
        meta.insert("session".into(), serde_json::Value::String(s.to_string()));
    }
    let key = project.and_then(project_key);
    let kept = with_memory(|m| m.add("insight", &note, &tags, Some(meta), key)).is_ok();
    if kept {
        crate::neuro_meaning::prime(project.map(str::to_string));
    }
    kept
}

/// The front end's half of cross-chat memory (a regular chat's turn ended).
/// Without a project the session's own folder is used (the general workspace
/// for chats without a project).
#[tauri::command]
pub async fn neuro_chat_remember(
    mgr: tauri::State<'_, std::sync::Arc<crate::session_manager::SessionManager>>,
    project: Option<String>,
    prompt: String,
    answer: String,
    title: Option<String>,
    session_id: Option<String>,
) -> Result<bool, String> {
    let project = project.filter(|p| !p.trim().is_empty()).or_else(|| {
        mgr.turn_cwd(session_id.as_deref())
            .map(|p| p.to_string_lossy().into_owned())
    });
    tauri::async_runtime::spawn_blocking(move || {
        remember_exchange(
            project.as_deref(),
            &prompt,
            &answer,
            title.as_deref(),
            "chat",
            session_id.as_deref(),
        )
    })
    .await
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_prompts_and_slash_commands_pass_through() {
        assert!(passes_through("/compact"));
        assert!(passes_through(
            "fix it\n\n[symbolic side: recall/plan done]"
        ));
        assert!(passes_through(
            "hello\n\n=== MEMORY (from this workspace's chats) ===\n• x"
        ));
        assert!(passes_through(
            "hello\n\n=== CHAT (this app's Chats section) ===\n..."
        ));
        assert!(passes_through(
            "and a dog?\n\n[chat: a conversation, not a project]"
        ));
        assert!(!passes_through(
            "What did we decide about the release date?"
        ));
    }

    #[test]
    fn regular_chats_get_the_chat_rules_and_other_sessions_keep_their_own() {
        let mut meta = crate::store::SessionMeta {
            id: "s".into(),
            project_id: None,
            title: "Chat".into(),
            agent_session_id: None,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
            model_id: None,
            archived: false,
            pinned: false,
            effort: None,
            mode: None,
            permission_policy: None,
            json_schema: None,
            scheduled: false,
            worktree_path: None,
            worktree_branch: None,
            is_worktree_session: false,
            plugin_dirs: Vec::new(),
            extra_rules: None,
            max_agent_turns: None,
            system_prompt_override: None,
            fork_agent_session: false,
            fork_rewind_prompt_index: None,
            no_ask_user: None,
            workspace_id: None,
            workspace_root_snapshot: None,
            workspace_capability: None,
            provider_id: None,
        };
        assert!(chat_session(&meta));
        assert_eq!(with_chat_rules(None, true).as_deref(), Some(CHAT_RULES));
        assert_eq!(
            with_chat_rules(Some("  Reply in German  "), true).unwrap(),
            format!("{CHAT_RULES}\n\n{USER_RULES_HEADER}\nReply in German")
        );
        // Chat settings reach prompts packed here too (the note stays on the device side).
        assert_eq!(chat_settings_block(&meta), None);
        meta.extra_rules = Some("Reply in German".into());
        meta.max_agent_turns = Some(8);
        meta.plugin_dirs = vec!["C:/plugins/a".into(), "C:/plugins/b".into()];
        let block = chat_settings_block(&meta).unwrap();
        assert!(block.starts_with("=== THIS CHAT'S SETTINGS"));
        assert!(block.contains("own rules"));
        assert!(block.contains("up to 8"));
        assert!(block.contains("2 plugin folders are loaded"));
        assert!(!block.contains("system prompt"));
        // The Coding Agent and automations are created scheduled: their rules stay their own.
        meta.scheduled = true;
        assert!(!chat_session(&meta));
        assert_eq!(with_chat_rules(Some("x"), false).as_deref(), Some("x"));
        assert_eq!(with_chat_rules(None, false), None);
    }

    #[test]
    fn an_exchange_becomes_one_sentence_worth_recalling() {
        let note = exchange_note(
            "what should the release date of the mod be",
            "## Release\nWe settled on **March 3** so the beta testers get two weeks.\n```js\nconst release = '2027-03-03';\n```\nAnything else can move later.",
            Some("Mod planning"),
        )
        .unwrap();
        assert_eq!(
            note,
            "In the chat \"Mod planning\", asked \"what should the release date of the mod be\"; answered: We settled on March 3 so the beta testers get two weeks. Anything else can move later."
        );
        assert!(exchange_note(
            "hi there",
            "Hello! How can I help you today with anything at all?",
            None
        )
        .is_none());
        assert!(exchange_note(
            "/compact now please",
            "Compacted the conversation history successfully.",
            None
        )
        .is_none());
        assert!(exchange_note("tell me the plan", "Ok.", None).is_none());
        // A packed prompt is kept as what the user typed.
        let packed = "which port does the dev server use\n\n=== MEMORY (from this workspace's chats) ===\n• [insight] port 1420\n\n[memory: recalled above]";
        let note = exchange_note(
            packed,
            "The dev server listens on port 1420, set in vite.config.ts.",
            None,
        )
        .unwrap();
        assert_eq!(note, "Asked \"which port does the dev server use\"; answered: The dev server listens on port 1420, set in vite.config.ts.");
    }
}
