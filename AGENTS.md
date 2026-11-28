# Agent notes — Blackbox Build

## Read first

1. **`docs/llm-wiki/`** — product rules for agents (i18n, Grok Build catalog).  
   - [media-delivery.md](docs/llm-wiki/media-delivery.md) — local file previews: loopback HTTP + path resolve (not raw `media://` in product paths)  
   - [i18n.md](docs/llm-wiki/i18n.md) — all UI strings via `src/i18n/`  
   - [settings-ia.md](docs/llm-wiki/settings-ia.md) — **settings IA**: tabs, search registry (`settingsCatalog`), deep links; every new setting must be registered  
   - [ssh-remote.md](docs/llm-wiki/ssh-remote.md) — **SSH remote hosts** (wave 1: list/test/probe; no tmux; later waves open folders / remote agent)  
   - [dialogs.md](docs/llm-wiki/dialogs.md) — **no `window.confirm` / `prompt` / `alert`**; **no OS-default controls**; reuse `Select` / `ContextMenu` / panel CSS; **no transparent menus**; **no stacking bugs**
   - [catalog.md](docs/llm-wiki/catalog.md) — models / effort / YOLO  
   - [automations.md](docs/llm-wiki/automations.md) — automation design (Build `/loop` / scheduler; non-blocking)  
   - [account.md](docs/llm-wiki/account.md) — official login, membership, quota, heatmap  
   - [providers.md](docs/llm-wiki/providers.md) — custom relays, agent `GROK_HOME`, editors  
   - [model-routing.md](docs/llm-wiki/model-routing.md) — **official tool inject for custom main only** (never official subscription; MCP `official-aux` tools-first; Host vision for text-only custom)
   - [session-continuity.md](docs/llm-wiki/session-continuity.md) — load/bootstrap; **pasted UUIDs default to Blackbox Build session ids** (not CLI agent ids)
   - [session-api.md](docs/llm-wiki/session-api.md) — **local session API**: list + continue-by-id (#626 first slice)
   - [setup.md](docs/llm-wiki/setup.md) — first-run gate (CLI required, account optional)  
   - [icons.md](docs/llm-wiki/icons.md) — app dock icons vs tray/status-bar icons (never mix)  
   - [remote-im.md](docs/llm-wiki/remote-im.md) — **Remote IM** GUI 配置全渠道 · Bridge · Grok Build；goal 见 `docs/plans/GOAL-remote-im.md`  
   - [maintain.md](docs/llm-wiki/maintain.md) — **open-source maintenance**: Issues triage, PR review, community intake, ship loop, **branch hygiene**, commit-then-push, **no remote-ahead after merge**, local CI before PR
   - [chatcut.md](docs/llm-wiki/chatcut.md) — **ChatCut Codex plugin**: adapter, MCP surface header, Resources browser handoff, re-pull migration
   - [appearance-skins.md](docs/llm-wiki/appearance-skins.md) — **appearance packs**: `.bbskin` layout (legacy `.grokskin` opens), K19 allowlist, `blackbox-build://` (legacy `grok://`), never auto-apply
   - [coding-agent.md](docs/llm-wiki/coding-agent.md) · [coding-agent-tools.md](docs/llm-wiki/coding-agent-tools.md) · [neurosymbolic-pipeline.md](docs/llm-wiki/neurosymbolic-pipeline.md) · [semantic-pipeline.md](docs/llm-wiki/semantic-pipeline.md) — **Coding Agent** (Blackbox Code): sessions and the MCP split; jobs, tasks, code intelligence and Tauri installers (`neuro_job` / `neuro_task` / `neuro_usages` / `neuro_rename` / `neuro_search` / `neuro_package`); recall, plan, verify and embeddings

1b. **Releases** — Blackbox Build is published in the GitHub releases of [BlackboxDesignsOfficial/Blackbox-Build-App](https://github.com/BlackboxDesignsOfficial/Blackbox-Build-App) (the former `RongleCat/grok-app` home no longer applies; the MIT `LICENSE` copyright line stays). The app checks the latest release once a day and in Settings → About (`app_update.rs` → `app_update_check`, `useAppUpdateCheck`, `AppUpdateRow`) and only offers the download: no silent updater, nothing replaces an installed build on its own. Installers are built with `pnpm tauri build` / `pnpm build` (see [docs/BUILD.md](docs/BUILD.md)); `docs/INSTALLER-README.md` (the short install guide: app, pipeline, embedding model, SWI-Prolog, unfinished provider setups) goes next to every installer as `README.md` (`scripts/place-installer-readme.mjs`). The project folder is `blackbox-build-main`. Window chrome: `tauri.macos.conf.json` (Overlay) vs `tauri.windows.conf.json` (frameless).  
   - Bump `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json` together, and add a `## [X.Y.Z]` section to `CHANGELOG.md`.  
   - **What's New popup / CHANGELOG copy**: popup shows **one short sentence per bullet** (added / fixed / improved — no paths, no implementation, no issue piles). **First sentence ≤ 90 characters** (`src/lib/whatsNew.test.ts`). CHANGELOG may add **at most one extra sentence**. Do **not** rewrite already-shipped `## [X.Y.Z]` sections.  
   - **Identity**: the app is Blackbox Build (identifier `com.blackboxbuild.desktop`, binary `blackbox-build`, data root `BLACKBOX_HOME`, deep links `blackbox-build://`, skin packs `.bbskin`). The Grok Build CLI, Grok models and the xAI account are the engine it drives and keep their names. Legacy ids are only read by `src-tauri/src/identity_migrate.rs`, `secrets.rs` (keychain), `skin_deeplink.rs` and `src/lib/storageMigration.ts`.

1c. **Open-source surface** — public docs: `README.md`, `LICENSE`, `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `CHANGELOG.md`. Do not commit secrets, `auth.json`, or local agent homes.

1d. **The pipeline drives the whole app** — the neurosymbolic / semantic pipeline runs wherever a main AI model is used: the main chat (`buildPackedAgentPrompt` → `packChatPrompt`: the Chats section is for chatting only, so it gets memory across the user's chats and the chat protocol, never plans, packs or project framing; its CLI gets `CHAT_RULES` via `--rules`; every Chat setting — note, rules, system prompt, max turns, plugin folders — reaches it through `chatSettings.ts` / `chat_settings_block`, and the user's own rules and system prompt win) and the Coding Agent (`packAgentPrompt`, `surface: "coding"`: all project and code work), each with what applies to it; any other prompt to the model is packed in Rust (`neuro_pipeline::pack` in `SessionManager::send_message`, Remote IM `run_turn`). New features that prompt the model must go through one of these, never around them. One embedding model (Settings → Account → Embed model) serves the pipeline everywhere and the CLI's own memory. Vision is on by default for every model family that sees images (`looks_vision_model` / `looksVisionModel`); the pipeline leaves image attachments to the model's own vision. The pipeline never picks the model or reasoning level. See [semantic-pipeline.md](docs/llm-wiki/semantic-pipeline.md#one-embedding-model-every-chat).

2. Do **not** hardcode user-facing copy in any language. Use `createT(locale)` / `t()`. Fifteen locales ship (`de` `en` `es` `fil` `fr` `id` `it` `ja` `ko` `pt-BR` `ru` `ta` `uk` `zh` `zh-TW`); `en` is the key authority. Complete catalogs must stay in lockstep with `en`. Never fork a date or number format on `locale === "zh"` — use `intlLocale()` / `isTightScript()`. See [i18n.md](docs/llm-wiki/i18n.md).

2b. **Dialogs & overlays** — never use `window.confirm` / `window.prompt` / `window.alert` in Tauri UI. Use App `setAppDialog`, `GlassModal`, or the same in-app portal + modal/menu CSS. Prefer existing panel styles (`.cmm__pop`, solid context `.menu-panel`, `.modal`); frosted glass is **not** required. Details: [docs/llm-wiki/dialogs.md](docs/llm-wiki/dialogs.md).

2c. **No system-default UI chrome** — do **not** ship native `<select>`, OS-default dropdowns, or browser context menus for product actions. Reuse project components: `Select`, `ContextMenu`, `Composer*Menu`, `OpenLocationButton`, existing `.cmm__pop` / glass / context surfaces. Bare `.menu-panel` has **layout only and no background** — always attach a solid context class, a glass-listed class, or an already-styled panel variant. **Forbidden**: fully transparent dropdown/context panels; content stacking bugs (missing portal, wrong z-index, click-through, clipped menus). See [docs/llm-wiki/dialogs.md](docs/llm-wiki/dialogs.md).

3. When adding models or permission modes, update `src/lib/grokCatalog.ts` **and** `docs/llm-wiki/catalog.md`.

3b. Default `session_data_mode` is **shared** (`GROK_HOME=~/.grok`, same as terminal Grok Build). **Independent** mode uses `~/.blackbox-build/agent-home` and is where App rewrites agent `config.toml` (custom providers, privacy, workflows, …). Shared mode refuses rewriting `~/.grok`. Do not leave relay keys only in App secrets.

4. Prefer real Grok Build CLI behavior (`grok models`, `--always-approve`, `--effort`).

5. Assistant messages: render markdown (`MarkdownBody`); user messages: gray bubble, no role labels.

6. **Branch hygiene** — after work lands on `main` (merge, squash, or batch integrate), promptly and safely delete finished remote/local branches and idle worktrees. Confirm with `git fetch --prune`, ancestor / `gh pr` / feature-on-main checks; never delete open-PR heads, unique WIP, or worktree-checked-out branches without removing the worktree first. Details: [docs/llm-wiki/maintain.md](docs/llm-wiki/maintain.md#branch-hygiene-merged--finished-work).

6b. **No remote-ahead** — `gh pr merge` is not done until local `main` fast-forwards to `origin/main` in the same turn. Ending with `origin/main` ahead of local `main` is forbidden. `git rev-list --count main..origin/main` must be 0. Details: [docs/llm-wiki/maintain.md](docs/llm-wiki/maintain.md#merge-then-match-local-to-remote).

7. **App shell + AppWorkbench growth freeze** — do **not** add new `useState` / large feature blocks to `src/App.tsx` or `src/app/AppWorkbench.tsx`. Combined line count of App shell + AppWorkbench may only decrease (see `docs/plans/CODE-QUALITY-PROGRESS.md` and `docs/plans/HANDOFF-appworkbench-decomposition.md`). New product state and UI must land in domain modules (`src/providers/`, `src/hooks/`, `src/components/`, `src/lib/`).

8. **Change / new-feature bar** — when asked to add or change product behavior, finish all three. Shipping a button or a stub that does not actually work is not done.

   1. **Interaction Logic** — the full click/keyboard/busy/error/empty path, not only the visible control.
   2. **Visual Consistency** — same chrome, spacing, menus, and states as the rest of the app. Do not invent a parallel skin.
   3. **Feature Parity** — same capability as the existing product surface it sits next to (local session, CLI, the other row in the same list). A control that looks like rewind/rollback/fork but does nothing is a Feature Parity miss — same class as the current rewind bug.

