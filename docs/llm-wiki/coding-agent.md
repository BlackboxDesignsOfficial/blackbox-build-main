# Coding Agent (Blackbox Code)

The Neurosymbolic Workspace's own chat. An independent Grok Build CLI session, separate from the regular composer chats and from the app's agents feature. It has its own model, reasoning level, access level, provider, skills, and attached files. The pipeline never changes the model or the reasoning level. It only tells the model what the symbolic side already did.

Session module: `src/lib/neuroChat.ts`. UI: `src/components/NeuroWorkspace.tsx` (and `NeuroWorkspaceTools.tsx`). Pipeline details: [neurosymbolic-pipeline.md](./neurosymbolic-pipeline.md). Meaning and request rewrite: [semantic-pipeline.md](./semantic-pipeline.md).

## What "using the coding agent" means

A person opens a folder in the Neurosymbolic Workspace and sends from the Blackbox Code panel. The app then:

1. Creates (or resumes) one CLI session for that folder.
2. Marks it as a Coding Agent session so the host attaches the Coding MCP set, not the main chat's MCP set.
3. Optionally enhances and rewrites the request.
4. Packs memory, plan, workspace, and protocol around the text.
5. Sends that packed prompt to the CLI. The journal bubble keeps the short text the person typed.
6. After the turn, verifies edited files, then autopilot starts the next step or stops because the task is done.

The main composer is a different session. It receives the pack (preamble, meaning, plan, context pack, protocol) and the `blackbox-neuro` tools, and it does **not** receive Coding MCP servers, the workspace block, autopilot, enhancement, or the debate rewrite.

## Session lifecycle

`ensureSession` in `neuroChat.ts`:

- One CLI session per folder for this app run (`sessionsByFolder`, keyed by the normalised path). Reopening the workspace continues it.
- The app session is created with title `Blackbox Code · {folder name}` and `scheduled: true`, then **archived** so it stays out of the regular chat list. It still has a Blackbox Build session id and an agent session id. See [session-continuity.md](./session-continuity.md) for the two ids.
- `coding_session_register(sessionId, cwd)` runs **before** `sessionConnect` (`src-tauri/src/coding_mcp.rs`). That inserts the id and arms the folder for 90 seconds. `acp_client` `open_session_at` treats the open as a Coding Agent session when the resume id is in that set, or the folder was armed within 90 seconds.
- `newNeuroChat()` drops the folder's session id. The next send starts a fresh CLI session.
- Composer prefs written onto the session: model, effort, permission policy, provider id (`official` or a custom provider from Settings > Account).

Local keys (this machine only):

| Key | Meaning |
|-----|---------|
| `blackbox-build.code-model` | Grok Build model id. Empty = catalog default. |
| `blackbox-build.code-effort` | Reasoning level. Empty = the model's default. The old value `auto` is ignored. The pipeline does not pick a level. |
| `blackbox-build.code-policy` | Access / permission policy. Empty = app default. |
| `blackbox-build.code-enhance` | `"0"` off. Default **on**. Takes effect only when the Embed model is active. |
| `blackbox-build.code-provider` | `official` or a custom provider id. |
| `blackbox-build.queue:{folder}` | Prompt queue for that folder. |
| `blackbox-build.import-folder` | The folder (or file) last imported in the Training sets tab. |
| `blackbox-build.code-embed` | Embed model. See the semantic page. |
| `blackbox-build.swipl-path` | SWI-Prolog binary path override (empty: the default install folder, then `PATH`). |

## MCP split

Decided in `src-tauri/src/acp_client.rs` `open_session_at`.

| Session | MCP servers |
|---------|-------------|
| Coding Agent | Enabled rows of `{app data}/coding-mcp.json`, plus `blackbox-neuro` with `BLACKBOX_NEURO_PROFILE=coding` (adds `neuro_task`, `neuro_job`, `neuro_usages`, `neuro_rename`, `neuro_search`, `neuro_package`; see [coding-agent-tools.md](./coding-agent-tools.md)). |
| Main chat | The user's extension servers (atom and the rest), plus `blackbox-neuro`. |
| SSH remote, official-aux side channel | Empty. No neuro tools. |

Coding MCP rules (`coding_mcp.rs`):

- Every server needs a name and a command.
- The name `neuro` is reserved.
- Names are unique, case-insensitive.
- Disabled rows are stored and not injected.
- These servers are never offered to the main chat. The main chat's servers are never offered to Blackbox Code.

`BLACKBOX_NEURO_MCP=0` drops `blackbox-neuro` everywhere.

Once per Coding Agent session the prompt starts with `=== CODING AGENT TOOLS ===`: use the built-in file and shell tools, the `neuro_*` tools, and whatever Coding MCP servers this session listed. Do not call `atom__*` or other editor-bridge tools. To look at an HTML page, call `neuro_snapshot` (same render as the workspace live preview). The person is watching that preview. The same block points builds, tests and lint at `neuro_task`, long-running commands at `neuro_job` (background), names `neuro_usages` / `neuro_rename` / `neuro_search`, and `neuro_package` for desktop installers.

`search_tool` against editor bridges is out of scope for this session. The neuro tools are already connected.

## One user send

`sendNeuroChat` → `sendPrompt` (`auto: false`).

1. The run starts (`status: running`, the draft is the task). Every send is a run.
2. Empty folder → `greenfield`. The protocol tells the model to create files now.
3. Skills on the draft become skill segments. Attached files become `@path` attachments. The bubble shows the short form (`/skill`, text, file names).
4. If the draft mentions outline / problems / diagnostics / lint / errors, the editor's Problems list for open files is appended (up to 40 lines).
5. Enhancement and debate, when the semantic page's gate passes.
6. `packAgentPrompt({ includeWorkspace: true, greenfield, autopilot: true })`.
7. `sessionSend(packed, shown, sessionId, files)`. `shown` is the journal text. `packed` is what the model reads.

Autopilot continuation sends (`auto: true`) skip enhancement, debate, skill chips, and the draft's file chips. They send the next-step sentence through the same pack, with the workspace still included.

A prompt that already contains `=== NEUROSYMBOLIC` or `=== CONTEXT PACK` is not packed again.

## Workspace facts the model is given

`includeWorkspace: true` only from this chat.

- Active file path (absolute).
- Other open tabs (up to 8).
- The current selection, fenced, up to 80 lines.
- Unsaved editor buffers. The model is told those are newer than disk and to ask before editing them.
- "this file" and "the selection" in the message refer to that block.
- Tooling for the active file's extension, once per type per session (HTML live preview and VERIFY, CSS pack rules, `neuro_check` for TypeScript, `node` / `py` / `lua` / `cargo check` for the others).

The panel can also hand the agent a check failure in prose: "The symbolic checks found problems in {path}… Fix them, then run `neuro_check`." A dirty buffer is called out so the agent asks before overwriting it.

## Autopilot

Every send starts an autopilot run. The model ends **every** reply with one status line, alone on the last line:

```
DONE
NEXT: <next concrete step>
```

`parseStatus` (`src/lib/neuroProtocol.ts`) also accepts `NEURO-DONE`, `NEURO-NEXT:`, `complete`, `Next step:`, and a leading `Status:` label. `DONE` only counts in the last three non-empty lines, so a "Done" heading higher up does not stop the run. `impliesDone` catches a final sentence that says the task is finished when the status line is missing and nothing was edited.

**Turn end.** The host does not always send a bare `done`: it folds the final `done` into the last text or thought emit, and a deferred finish may emit none. So a turn ends on any `done` (text or thought, once per message id), on a `session://state` / `session://runtime` snapshot that says `ready` or `idle`, or, after 15 s without events, when `session_turn_busy` (Rust, `SessionManager::session_turn_busy_known`) says the CLI is no longer working on it. All three count only once the prompt has actually gone to the CLI (`promptSentAt`), so a step never halts after a `NEXT` waiting for a signal that does not come.

After the turn ends, the panel waits for `bb:neuro-turn` (verify finished) or 4 seconds, then `nextAutopilotStep`:

| Outcome | What happens |
|---------|----------------|
| Status says done | Stop. Record a `solution`. If verify is still red, the notice names the files. A queue item is marked done. |
| Same failing-file set after two fix attempts | Pause. Ask the person to look. |
| Two turns with no edits, no `NEXT`, and no failing files | Pause. "Two turns without progress." |
| Otherwise (not done) | Send `Continue the task. First fix what verify reported in …. Next step: …`. A run continues for as many turns as the task takes; only the two stuck checks above pause it. |
| User Stop | Pause. Do not record a failure. Do not start the next queue item. |

While a turn is still running:

- A long thought with no tool call (`LONG_THINK_CHARS` = 16000 characters of thought since the last tool call) is steered: stop designing and write the first files.
- Tool-call checkpoints: at 60 calls ask to wrap up; at 100 stop and continue in the same session (the app's own stop is passed on as `app_stop`, never as the user's cancel).

Transient CLI trouble (rate limit, stall, empty run, network) retries at 5s, 15s, 40s. Auth, quota, billing, unknown model, and permission errors do not retry.

The view keeps the newest ~250 items (cap 400). The CLI session keeps the full transcript.

## Prompt queue

Per folder. Each item runs as its own run, in order, in the same session, through the same send path with `queue: true`. **+ Queue** shows once the draft has text; while a turn runs, Enter queues the draft instead of sending. The skills and files attached to the draft go with every prompt made from it (`QueueItem.skills` / `files`, shown as chips on the item, sent by `runNextQueueItem` → `sendPrompt` and saved with the queue), and the composer starts clean. Stop always puts the running item back to `pending`, paused queue or not (`stopNeuroChat`), and a prompt still being packed when Stop comes is never sent (`userStops`). A paused queue's item that ends is recorded (`settleQueueItem`: done, failed, or pending after a Stop) and the queue stays paused. Only the item the agent is working on (`inProgress`: running while the queue runs or a turn is busy) is locked against removal and edits. A non-user autopilot stop marks the item failed and the queue continues. A clean `DONE` marks it done and starts the next.

## Permissions and providers

Tool permission prompts use the session's policy. Choices come from the host payload (`allow_once`, `allow_session`, `deny`). The panel does not invent a broader allow.

Provider `official` uses the signed-in Grok Build account. Any other id is a custom provider from Settings > Account. Switching provider rewrites composer prefs on the live session.

## Recording from the panel

The person can save the last outcome as a `solution` (the planner will reuse it) or a `failure` (the critic will warn). That calls `neuro_memory_add` with the project set to the folder. Autopilot writes the same two kinds on its own when a run finishes or pauses, as listed above.

Reply markers (`NEURO-RULE:` and the other five) are mined from the turn transcript by `neuroFinishTurn`, for this session and for the main composer. Lines inside fences are not memories.

## Session length and chat view limits

A session lasts as long as its tasks need: the CLI manages its own context window and compacts it when it has to. The panel header shows the folder, whether a turn is running, and ✓ when a task is done; the steps of the current run are listed above the chat.

The chat view is bounded so long autopilot runs and queues do not grow the WebView: past 400 items it keeps the newest 250 plus one "cleared from this view" notice, and the last item's text is capped at 80,000 characters (`boundItems`, applied in `set()`). The CLI session keeps the full history. Turn-end state in `neuroTurn.ts` is likewise bounded to the 24 most recently used sessions, 40 messages each.

## Tool Dock

Check, Graph, Memory, Training sets, Overview (`NeuroWorkspaceTools.tsx`; store tab ids `check`, `graph`, `memory`, `packs`, `overview`, default `check`). The dock opens with no project: Memory, Training sets and Overview (memory and training-set cards; `neuro_ws_overview` with an empty project) work without one, Check and Graph (`project: true` in `DOCK`) are dimmed and explain that they need a project.

**New Project** (header) creates an empty folder named by the user in `Documents/Blackbox Code Projects` (`neuro_fs_new_project` → `neuro_fs::create_project_in`; the name must be a valid folder name on every system and an existing folder is never reused) and adds it to the workspace. There is no Open file button: files open from a project folder, Search, a plan link or the path bar. Planning runs on every send (`contextPackSend` → `prologPlan`, falling back to `neuroWorkspacePlan`, within a 6 s budget), so it has no tab.

## Training sets

A training set is a knowledge pack (`{app data}/knowledge-packs/*.json`, see [neurosymbolic-pipeline.md](./neurosymbolic-pipeline.md#training-sets)): entries of the memory kinds, taught into memory and recalled like any other entry. The *Training sets* tab lists, views and re-teaches them, and imports documentation and examples straight into them (`neuro_pack_import_docs`, `neuro_packs::import_docs`; no AI call):

1. **Sets.** Each subfolder of the chosen folder is a set named after it (`slug`, never `core`); files next to the subfolders form a set named after the folder; a folder without subfolders is one set. A single document gives one set, and a training-set `.json` (a file, or one found in a folder) comes in as it is.
2. **Files.** The walk goes 8 levels deep and skips dot-folders, build folders (`node_modules`, `dist`, `build`, `target`, `out`, `bin`, `obj`, `__pycache__`, `venv`), lockfiles, minified files, media, archives, binaries, fonts, office files, PDFs and files over 2 MB.
3. **Passages.** Markdown, text and HTML (converted: scripts and styles dropped, headings, lists and `pre` code kept) become one passage per paragraph, at most 900 characters, prefixed with their heading (`insight`; `rule` only when it opens with never / always / must / do not / avoid). Code blocks become `pattern` passages labelled with their heading; example and source files become up to 8 `pattern` pieces each, labelled `Example <file>`. Duplicates are dropped, ids are `<set>-<hash of the text>` (stable across imports), metadata `file` and `section`, at most 2,500 per set.
4. **Teach.** The set is saved and taught in one pass (`SymbolicMemory::replace_pack`): unchanged entries stay, reworded ones (same id) are replaced in place, new ones are added, and entries the set no longer has are removed; one save. The set's folder is profiled (`pack:<name>`) so recall weighs it by resemblance, and `neuro_meaning::prime` fills the new passages' vectors in the background, after which recall finds them by meaning.

The memory store holds 20,000 entries (rules are never evicted), and the Memory tab lists the newest 600 (search reaches all).

## Do not

- Offer atom-mcp, or any main-chat MCP server, to a Coding Agent session. Add a server in Settings > Account > Coding MCP if this session should have it.
- Offer `coding-mcp.json` servers to the main composer.
- Name a Coding MCP server `neuro`.
- Treat an archived Blackbox Code row as deleted. Archive only hides it from the regular list. Delete is a different operation. See [session-continuity.md](./session-continuity.md).
- Continue an autopilot run that has paused for repeated verify failures by silently clearing the failures. The next user message is the resume.

## Source map

- Chat, autopilot, queue: `src/lib/neuroChat.ts`
- Training sets and the import: `src-tauri/src/neuro_packs.rs` (one-pass teach: `replace_pack` in `neuro_memory.rs`); tab: `PacksTab` in `src/components/NeuroWorkspaceTools.tsx`, summary `src/lib/trainingSetImport.ts`
- Session flag and Coding MCP file: `src-tauri/src/coding_mcp.rs`
- Which servers an ACP open gets: `src-tauri/src/acp_client.rs` (`open_session_at`)
- Neuro tools: `src-tauri/src/neuro_mcp.rs`; the Coding Agent's jobs, tasks, code intelligence and packaging: [coding-agent-tools.md](./coding-agent-tools.md)
- Pack the send: `src/lib/contextPackSend.ts`
- Status line: `src/lib/neuroProtocol.ts` (`parseStatus`, `impliesDone`, `AUTOPILOT_NOTE`)
- Panel: `src/components/NeuroWorkspace.tsx`
