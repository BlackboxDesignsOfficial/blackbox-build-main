# Neurosymbolic pipeline

Symbolic half of Blackbox Build. It runs in the app (TypeScript) and in Rust before and after every coding send. It never calls the chat model, never changes the selected model, and never changes the reasoning level. The Grok Build CLI stays the neural half: it judges and writes code. The symbolic half recalls, plans, packs, and verifies so the model does not redo that work.

The journal stores the user's text. Only the model sees the blocks this pipeline appends.

Pair with [semantic-pipeline.md](./semantic-pipeline.md) (meaning) and [coding-agent.md](./coding-agent.md) (Blackbox Code, the session that uses the full path).

## Where it runs

| Surface | Entry | What it adds |
|---------|--------|----------------|
| Chats (main composer) | `src/hooks/useComposerSend.ts` → `buildPackedAgentPrompt` → `packChatPrompt` | Chats memory (words and meaning, this section's own memory only), the chat's Chat settings block, the chat protocol. No plan, context pack, tool help or verify: Chats is for conversations. Its CLI gets `CHAT_RULES` via `--rules`. |
| Queued / guided send | `src/app/AppWorkbench.tsx` | Same as the composer. |
| Everything else (automations, session API, voice, mirror, Remote IM) | `neuro_pipeline::pack` in Rust | Chats: Chats memory + chat settings + chat line; other sessions: folder memory, plan, memory line. |
| Blackbox Code | `src/lib/neuroChat.ts` → `packAgentPrompt` | Full pack, plus workspace, tooling, autopilot, and (when embeddings are on) request enhancement. |

`packAgentPrompt` (`src/lib/contextPackSend.ts`) is the assembler. A memory miss, a plan timeout, or a failed file read never blocks the send. The user's text still goes out.

## Prompt the model actually sees

Order, top to bottom. A section is omitted when it is empty or the delivery ledger still holds the same text from earlier in the session (`src/lib/contextPack.ts`). Edit-resend passes `force` and sends held items again.

1. **User text** — skills, the (possibly rewritten) request, `@path` attachments. Blackbox Code adds `=== CODING AGENT TOOLS ===` once per session.
2. **`=== NEUROSYMBOLIC (memory + verify for this turn) ===`** — `buildNeuroPreamble` in `src/lib/neuroRecall.ts`.
3. **`=== RECALLED BY MEANING ===`** — embedding fusion. See [semantic-pipeline.md](./semantic-pipeline.md).
4. **`=== WORKSPACE ===`** — Blackbox Code only. Active tab, other tabs, selection (up to 80 lines), unsaved editor buffers.
5. **`=== TOOLING FOR THIS FILE ===`** — Blackbox Code only, once per file type per session. Tells the model which check applies (HTML lint, `neuro_check` for TypeScript, `py` / `node` / `lua` / `cargo check`).
6. **`=== PLAN ===`** — symbolic propose → critique. Advisory. File:line targets are the place to start.
7. **`=== CONTEXT PACK ===`** — skeleton plus matched symbol bodies for attached text files.
8. **`=== NEUROSYMBOLIC DIVISION OF LABOUR ===`** — once per session, then a one-line reminder with this turn's thinking budget (`src/lib/neuroProtocol.ts`).

## Memory

Store: `{app data}/neurosymbolic-memory.json` (`src-tauri/src/neuro_memory.rs`). One flat JSON file. The same sentence recorded again **confirms** the entry (raises standing) and does not duplicate it. Cap 20,000 entries, 4000 characters each. **Rules are never evicted.**

Six kinds, recalled with these weights:

| Kind | Weight | Use |
|------|--------|-----|
| `rule` | 1.35 | Must or must not hold. A `pattern` plus `files` glob is machine-checked. |
| `failure` | 1.25 | An approach that was tried and broke. |
| `lesson` | 1.15 | Learned the hard way. |
| `solution` | 1.10 | A problem that was solved, and how. The planner prefers these. |
| `pattern` | 1.05 | How this codebase does a thing. |
| `insight` | 1.00 | An observation worth keeping. |

BM25 score is then multiplied by coverage, matched tags, the project weight below, and standing (confirmed or used before). Tags are counted twice. Query filler (`please`, `fix`, `file`, path noise such as `src` / `components`) is stripped so a chatty prompt does not recall everything.

Project key is the workspace folder's name. Every project's entries and the global ones (training sets, core lessons) are recalled together, weighted by how much their project resembles this one:

| Entry from | Weight |
|------|--------|
| This project | ×1.2 |
| Another project | `solution` / `failure`: 0.7 + 0.5 · resemblance; other kinds: 0.85 + 0.35 · resemblance |
| A training set | 0.85 + 0.35 · resemblance of the set's source folder |
| A project or set with no profile yet, or global entries | ×1 |

Resemblance (0–1) comes from **project profiles** (`src-tauri/src/neuro_profile.rs`, `{app data}/project-profiles.json`): a fingerprint of each folder (languages by share of the code files, frameworks and engines from `package.json` / `Cargo.toml` / `pyproject.toml` / `requirements.txt` / `go.mod` and marker files such as `project.godot`, `default.project.json`, `.uproject`, `*.ct`, `*.user.js`, browser-extension manifests; build tools; dependencies; top-level folders), compared by weighted Jaccard. A project is profiled when its index warms and when recall runs for it (at most every ten minutes); a trained set's source folder when it is taught (`pack:<name>`). Hits from a project at least 50% alike say so in `why` ("similar project shop-admin (82%)", "training set fits this project (75%)"). The Overview tab lists the closest projects and sets (`neuro_project_similar`).

### How a rule becomes machine-checked

On `neuro_record` or a `NEURO-RULE` line:

- `forbid` → metadata `pattern` + `polarity: absent` (the regex must not appear).
- `require` → metadata `pattern` + `polarity: present` (the regex must appear).
- `files` → glob, for example `*.rs` or `src/**/*.{ts,tsx}`.

A rule with a pattern and no file glob is stored as unenforced (`neuro_packs.rs` `scope_rule_files`). Scoped rules are always included in the preamble when an attached path matches the glob, even if BM25 would have ranked them out. Unscoped rules are applied at turn end only when recall hits them for that file.

### How memory is written

| Source | When |
|--------|------|
| Turn-end verify | Each **new** failure on a file this turn edited. Breaking a rule again confirms the rule. |
| Reply markers | `NEURO-RULE:`, `NEURO-FAILURE:`, `NEURO-LESSON:`, `NEURO-SOLUTION:`, `NEURO-PATTERN:`, `NEURO-INSIGHT:`. Fenced code is ignored. Optional `[forbid: /re/]` `[require: /re/]` `[files: glob]` `[tags: a, b]`. |
| `neuro_record` | MCP, any time. Same sentence confirms. |
| Training sets | Teach writes entries into this store. Teaching again only confirms. |
| Autopilot outcome | A finished run records a `solution`. A paused run (not a user Stop) records a `failure`. |

`neuro_forget` deletes by id. Ids come back from `neuro_recall`.

### Preamble budget

`src/lib/neuroRecall.ts`: at most 6 entries, 500 characters each, about 860 tokens. Kinds in the preamble are `rule` and `failure` only. Meaning-recall (the semantic page) can surface the other kinds. The VERIFY note from the previous turn is prepended when files are still failing, and it is paid for once per distinct note.

## Context pack

`src/lib/contextPack.ts`. Attached **text** files only (directories, images, and video stay as `@path`). At most 8 files.

- A file under ~500 tokens is sent whole.
- Larger files send a skeleton (every symbol signature, capped ~1200 tokens) plus the symbol bodies BM25 ranks for the task.
- A single body over ~900 tokens stays a line range, not an inline paste.
- Default pack budget is ~12000 tokens (code estimated at 3.5 characters per token).
- A range whose exact text this session already delivered is refused.

Line numbers are 1-based. The protocol tells the model to read only ranges the pack did not already include.

## Plan

Two planners. Neither writes code and neither calls the chat model.

**Attached files** — `runMicroAgents` in `src/lib/neuroAgents.ts` (a few milliseconds):

- Agent A proposes up to 3 approaches from a strategy catalogue. A word in the task is a weak signal. A real symbol that ranks for the task is strong. A recalled `solution` is strongest.
- Agent B critiques against the files: call sites, verify health, size, duplication, failures already on record. A blocker rules an approach out.
- Rendered under `=== PLAN (symbolic propose → critique · advisory, check before acting) ===`, about 360 tokens.

**No attachments, and the task has at least 3 words** — workspace plan, 6 second budget:

1. `prologPlan` (`src/lib/prologPlanner.ts`), the planner, on SWI-Prolog. Its facts come from three stages: the words (locate hits), the meaning (the request and each of its parts grounded in the code by the embedding model, see [semantic-pipeline.md](./semantic-pipeline.md#grounding-the-request-the-semantic-stage)) and the call graph (edges and definitions), plus memory of files similar tasks solved or broke. The program is `src/lib/prolog/plan.pl`.
2. Only in a degraded setup without SWI-Prolog: `neuro_workspace_plan` (`src-tauri/src/neuro_agents.rs`) over the workspace index: duplicate definitions anywhere in the project, call counts, parse health, and the request grounded by meaning when an embedding model is set up. Returns `None` when nothing in the project matches by words or clearly by meaning (chit-chat, or the thing is not in this tree).

In `plan.pl`, a candidate is a target when it is in the top three, when its name shares a word with the task, or when the request means it (`meant/2`: some `grounds/6` links a part to it). Each step says how it was found (`via/3`: words, meaning, or both, with its strength), and each part of the request is either covered by the symbol it means most (`covered/6`) or uncovered (`uncovered/2`): nothing in the code stands out for it, so it is likely new code. The rendered plan:

```
=== PLAN (logic planner) ===
Confidence: high 0.83 · start at the first target (words and meaning agree on restoreWorkspace)
Meaning: qwen3-embedding grounded the request and its 2 parts in the code (812 of 812 symbols embedded).
Edit, in this order:
1. src/session.ts:12-40 restoreWorkspace (words + meaning 0.90)
2. src/tabs.ts:3-9 renderTabs
The request, part by part:
- "bring the tabs back after a crash" → src/session.ts:12 restoreWorkspace (meaning 0.90)
- "tell the user when it worked" → nothing in the code stands out: likely new code
Then re-check these callers: …
```

The index (`src-tauri/src/neuro_index.rs`) is one cache per workspace root, refreshed by mtime at most every 3 seconds, skipping `node_modules`, `target`, `dist`, and the usual generated dirs. Stage 1 is file-level BM25 (path ×3, symbol names ×2, vocabulary). Stage 2 scores symbols inside the best files. Outline is regex-based (JS/TS, Rust, Python/GDScript, C-family/Go/Java/C#, Lua, CSS). `neuro_workspace_warm` builds it in the background on every coding send so the plan fits the budget.

Blackbox Code passes the focused tab as a hint path.

### Plan confidence

Every plan carries a `Confidence:` line right under its header, scored symbolically from the evidence behind it (`src/lib/planConfidence.ts`, mirrored by `score_plan` in `neuro_agents.rs`):

```
0.10 + 0.45 · match + 0.25 · margin + 0.20 · focus
     + 0.08 a similar task was solved before   + 0.06 words and meaning agree
     − 0.12 a similar attempt failed at a target
     − 0.08 a target name defined in several files   − 0.10 a candidate file does not parse
     − 0.06 per serious critic concern (up to 2)     capped at 0.40 when the planner says "investigate"
```

- **match**: 1 when the task names the first target, else the share of the task's terms (six at most count) the target matches, or its meaning strength when that is higher.
- **agree** (+0.06): the words and the meaning both point at the first target.
- **margin**: how far the best candidate's score leads the runner-up (0.5 with a single candidate).
- **focus**: 1 for one or two targets, 0.75 for three or four, 0.55 for five or six, 0.4 beyond.

The score is clamped to 0.05–0.95. **High** (≥ 0.70): start at the first target. **Medium** (≥ 0.45): read the first target before editing and adjust if it does not fit. **Low**: a hint only, locate the code first. The line names up to three reasons, for example `Confidence: high 0.86 · start at the first target (applyBonus is named in the task; clear best candidate; a similar solved task changed src/shop.ts)`.

`targetsKnown` (protocol shape `targeted`) is true when a pack was built, or the plan contains a `file.ext:line` target and its confidence is not low. The turn's protocol line repeats a medium or low plan's advice.

## Turn-end verify

`neuroFinishTurn` in `src/lib/neuroTurn.ts`, after the host reports the turn's edits. At most a bounded number of files. A file over the size cap is skipped.

Checks (`src/lib/neuroVerify.ts`, Rust twin `src-tauri/src/neuro_verify.rs`):

- JSON is parsed (JSONC comments and trailing commas stripped first).
- JS/TS/TSX, Rust, Python, C-family, CSS/SCSS, Lua, and HTML `<script>` get a lexer-aware bracket, string, and comment scan. Strings, templates, regex literals, Rust lifetimes and raw strings, Python triple quotes, and Lua long brackets are skipped.
- Markdown and plain text are prose: no bracket verdict.
- Machine-checkable memory rules that apply to the path.
- HTML/CSS markup issues (document structure, tags closed in order, duplicate ids, `img` alt, form names, inline script parse, CSS braces).
- Datalog rules over the syntax tree (SWI-Prolog).

A failure is blamed on this turn only when an edit changed the file's bracket shape, or the file was written whole. A file that was already broken, edited somewhere harmless, is **pre-existing** and is not listed in the next VERIFY note. Files that failed earlier and were not fixed stay blamed.

The note is `=== VERIFY (deterministic checks on files the last turn edited) ===`. It is injected at the top of the **next** preamble. The workspace listens for `bb:neuro-turn` and marks the gutter. Introduced issues are also written into memory (see above).

Build, test and lint runs the Coding Agent made during the turn (`neuro_task`, `neuro_job`) join the note as `=== BUILD / TEST (task and job runs that failed) ===`, with the first file:line errors of each failed run. They stay until a later run of the same task is clean. Those errors are recorded in memory by the MCP server, not again here. See [coding-agent-tools.md](./coding-agent-tools.md).

Rust is bracket-and-string only here. The protocol tells the model that `cargo check` is the type check. TypeScript types are the `neuro_check` tool (`types: true`), which runs the project's tsserver. Do not run a full project build just to see if brackets balance.

## Five checks before a write (`neuro_check`)

`src-tauri/src/neuro_checks.rs`. This is the pre-write tool, separate from turn-end verify:

| Check | What it refuses |
|-------|-----------------|
| parse | The file as the change would leave it. |
| types | Project TypeScript diagnostics, only when `types: true`. |
| duplication | Definitions the change **adds** a second copy of (qualified names; `UI.render` ≠ `Match.render`). CSS rules ignored. Also "this block is already in the file". Pre-existing duplicates do not block later edits. |
| constraints | One per line: a bare identifier must appear; `must not: name`; `must match: /re/`; `max lines: N`. |
| rules | Enforceable memory rules. Other recalled rules come back as advice, not a verdict. |

`neuro_apply` writes many edits as one atomic change and runs the same guards (duplicate definition, block already present, edit already landed, file would not parse). `force: true` overrides the guards. Own file tools remain valid for a single ordinary edit.

## Training sets

A training set (a knowledge pack in the code: `neuro_pack_*`, `neuro_packs.rs`) is a JSON file in `{app data}/knowledge-packs/`: `{name, title, source, version, entries: [{id, type, content, tags, metadata}]}`. Teach copies the entries into symbolic memory in one pass (`replace_pack`), tagged with the set's name: unchanged entries stay, an entry whose `id` was taught before replaces its old wording, and entries the set no longer has are removed.

Sets come from two places:

- **Built in** (`src/lib/builtinPacks.ts`), written once per version and taught through the same pipeline: `web-dev-fundamentals`, `responsive-web-design-2025`, `html5-drawing`, and the core lessons.
- **Imported** from your documentation and examples: a folder comes in directly, one set per subfolder, every file as passages (prose by section, code blocks and example files as patterns); a single document or a set's JSON works too. Each set is taught in one pass, its folder is profiled for resemblance, and its passages are embedded in the background so recall finds them by meaning. See [coding-agent.md](./coding-agent.md#training-sets).

A set's rule with a pattern is machine-checked on the files its scope names (`html` → `*.html`, `css` → `*.css`, …); without a scope it maps, it stays advice.

## Protocol and task shape

`classifyTask` in `src/lib/neuroProtocol.ts` picks the one-line budget:

| Shape | When | Budget line |
|-------|------|-------------|
| `quick` | A short question, no change verb | Answer directly. |
| `build` | Create/scaffold language, or the Coding Agent folder is empty (`greenfield`) | Create the first files early, then extend. |
| `targeted` | A pack or a `file:line` plan is present | Go straight to the targets. |
| `open` | Refactor, migrate, whole-tree, investigate | Think as needed, act early. |
| `explore` | A change whose location is not yet known | One search, then act. |

Autopilot adds the status-line contract. See [coding-agent.md](./coding-agent.md).

## MCP tools (server `blackbox-neuro`)

Spawn: `blackbox-build --neuro-mcp` (stdio JSON-RPC). Injected into every ACP `session/new`, `session/load`, and fork unless `BLACKBOX_NEURO_MCP=0`, the exe path is unknown, the session is SSH, or the official-aux side channel asked for empty servers. Env: `BLACKBOX_NEURO_CWD`, `BLACKBOX_HOME` (so this process shares `neurosymbolic-memory.json` with the app and re-reads it when the other side writes).

| Tool | Role |
|------|------|
| `neuro_recall` | BM25 memory search. The app already did this for sends that carry ACTIVE RULES. |
| `neuro_record` | Write one sentence. `rule` + `forbid`/`require` + `files` is machine-checked. |
| `neuro_forget` | Delete by id. |
| `neuro_verify` | Mid-turn twin of the turn-end checks. Omit paths to scan source files changed in the last 30 minutes. |
| `neuro_plan` | Workspace propose → critique. The app already did this when a PLAN block is present. |
| `neuro_locate` | Ranked symbols with line ranges. Identifier parts, stems, code synonyms. |
| `neuro_graph` | Callers of a name, and (given its file) callees defined in the project. |
| `neuro_check` | Five checks on a proposed edit. |
| `neuro_apply` | Atomic multi-file edit with the guards above. |
| `neuro_snapshot` | Render a workspace HTML page the way the live preview does, and return the image. |
| `neuro_status` | Workspace, memory counts, how many rules are machine-checked. |

Coding Agent sessions only (`BLACKBOX_NEURO_PROFILE=coding`), see [coding-agent-tools.md](./coding-agent-tools.md):

| Tool | Role |
|------|------|
| `neuro_task` | The workspace's build / test / lint / run tasks (tasks.json, package.json, Cargo/Tauri, Go, Python, .NET, Makefile, Deno) with problem matchers. |
| `neuro_job` | Shell commands as jobs: sync or background, output deltas, prompt answers (never secrets), stop, list. |
| `neuro_usages` | Every usage of a symbol (tsserver for TS/JS, a code-only lexer elsewhere). |
| `neuro_rename` | Atomic workspace rename with name, ambiguity and parse guards. |
| `neuro_search` | Code search by meaning: BM25 + call graph + Embed model vectors. |
| `neuro_package` | Tauri 2 installers for the web app: check, plan, scaffold, icons, build, status. |

Instructions on the server tell the model: when the app's blocks are present, do not call `neuro_plan` or `neuro_recall` to confirm them, and do not let the tools delay the first edit. On a bare CLI with no blocks, those two tools are the right start for non-trivial work on existing code. An empty project is created with ordinary file tools.

Tool names may show up as `blackbox-neuro__neuro_check` in the client. Call them directly.

## SWI-Prolog

Required: the logic half of the pipeline. Path override: localStorage `blackbox-build.swipl-path` (Settings > Account > Embed model); empty means the default install folder, then `PATH`. Used for `prologPlan` and for datalog issues joined into turn-end verify. If it is missing, the app degrades (the Rust planner, no datalog) rather than blocking a send, and the Embed model tab shows *Logic planner* as not found.

## Memory facts for the planner

Memory is used two ways. Its prose is recalled (BM25, concept expansion, embeddings when on, graph). Its structured part becomes Prolog facts: `memoryFacts(task, root, paths, byMeaning)` in `prologPlanner.ts` recalls with BM25 + graph, and by meaning too once grounding has embedded the request (the vector is cached, so this adds no embedding call to the planner's budget), reads the files named in "(changed …)" of `solution` and `failure` entries, and emits `solved_file/1` and `failed_file/1` for the candidate paths. In `plan.pl`, `rank_key/3` moves a solved file's targets up (rank − 1.5), and the JSON output carries `prior` and `avoid`, rendered as "Changed before by a similar solved task" and "A similar attempt failed in … (try a different approach there)".

## Live HTML preview server

The preview window does not inline assets into a `srcdoc` page (the app's CSP blocks inline scripts there). `html_preview_window.rs` registers the `bbpreview` protocol (`http://bbpreview.localhost/<token>/<path>` on Windows, `bbpreview://localhost/…` elsewhere) and serves registered workspace folders: `html_preview_register(root)` returns the token, `html_preview_override(path, text|null)` serves unsaved editor text, and `html_preview_poll(token)` returns a stamp (served files' modification times plus the override version) that the preview window polls to reload. Paths cannot leave the registered folder. `tauri.conf.json` allows only this origin in `frame-src`. The inline-asset code in `htmlPreviewBridge.ts` (`inlineLocalAssets`) remains as a fallback for content without a folder.

## Development notes

`src/lib/scrollPerfDebug.ts` (the main chat's scroll profiler) is opt-in: `VITE_SCROLL_PERF_DEBUG=true` or `localStorage["blackbox-build.scroll-perf-debug"] = "1"`. Left on, its per-frame loop and console tables cost memory and frames while chats stream.

With `NODE_ENV=production` in the environment, `pnpm install` prunes devDependencies (TypeScript, Vite, Vitest): use `--production=false`. A project under OneDrive can lose pnpm's junctions inside `node_modules` (symptom: missing packages or `"blur2" is not exported` from d3); `pnpm install --frozen-lockfile --prefer-offline --production=false --force` relinks from the store.

## Do not

- Shell out to run user-supplied commands as part of this pipeline. Verify and plan stay in-process. The failure on record is: passing user input to `exec` / `system` / `shell_exec` / backticks lets anyone run commands on the server. Commands run only through the Coding Agent's `neuro_job` / `neuro_task` / `neuro_package`, when the model calls them under the CLI's approval rules.
- Treat a VERIFY note as optional. The next turn fixes those files first.
- Re-scan the repo to rediscover a PLAN target or a CONTEXT PACK range.
- Record a rule with a pattern and no `files` glob and expect it to be enforced.
- Change the model or the reasoning level from the pipeline. Both are the user's settings.

## Source map

- Assemble: `src/lib/contextPackSend.ts`, `src/lib/contextPack.ts`, `src/lib/neuroRecall.ts`, `src/lib/neuroProtocol.ts`
- Turn state and markers: `src/lib/neuroTurn.ts`
- Verify: `src/lib/neuroVerify.ts`, `src-tauri/src/neuro_verify.rs`, `src-tauri/src/neuro_checks.rs`
- Memory, index, packs, MCP: `src-tauri/src/neuro_memory.rs`, `neuro_index.rs`, `neuro_bm25.rs`, `neuro_packs.rs`, `neuro_mcp.rs`, `neuro_agents.rs`
- Prolog: `src/lib/prologPlanner.ts`, `src/lib/prolog/plan.pl`, `src-tauri/src/neuro_prolog.rs`
- Grounding (the semantic stage): `src/lib/semanticGrounding.ts`, `src-tauri/src/neuro_intel.rs` (`ground`)
- API wrappers: `src/lib/api/neuroMemory.ts`, `src/lib/api/neuroWorkspace.ts`
