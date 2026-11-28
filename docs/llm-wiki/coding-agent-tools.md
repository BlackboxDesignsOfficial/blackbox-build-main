# Coding Agent tools: jobs, tasks, code intelligence, installers

The Coding Agent's MCP server (`blackbox-neuro`, profile `coding`) carries six tools on top of the neurosymbolic ones. They port the parts of VS Code's agent tooling that matter to a CLI agent: the terminal tools and output monitor, the task system with problem matchers, the usages / rename / semantic-search tools. Packaging (Tauri installers) is Blackbox Build's own.

Read with [coding-agent.md](./coding-agent.md) (sessions, MCP split) and [neurosymbolic-pipeline.md](./neurosymbolic-pipeline.md) (VERIFY, memory).

## Who gets them

`neuro_mcp::inject(servers, cwd, coding)` adds `BLACKBOX_NEURO_PROFILE=coding` to the server's env for Coding Agent sessions (`acp_client.rs`, `open_session_at`). The main chat's `blackbox-neuro` has no profile and lists only the base tools, so its tool list (and its tokens) do not grow. A call to a coding tool from a non-coding server is `Unknown tool`.

Every MCP call still goes through the Grok Build CLI's permission layer: in Ask mode the user approves each `neuro_job` call and sees the command. An "Always allow" for `blackbox-neuro__neuro_job` allows every command it runs; a `[permission]` deny rule (`MCPTool(blackbox-neuro__neuro_job)`) turns it off.

## Server mechanics

- `tools/call` runs on its own thread (`neuro_mcp::run`); replies go out under one stdout lock, so a 10-minute build never blocks a lookup.
- File-writing tools are serialised: `neuro_apply`, `neuro_rename`, `neuro_record`, `neuro_forget`, `neuro_package` scaffold / icons.
- `notifications/cancelled` sets the call's flag; `neuro_jobs::wait` returns, no response is sent (MCP spec), the job keeps running.
- Windows: a coding server puts itself in a kill-on-close job object (`neuro_jobs::contain_children`), so jobs, type checkers and builds die with the session even when the CLI kills the server. Clean exit stops every job (`stop_all`).
- The CLI's MCP tool timeout defaults to 6000 s; a sync job's own timeout (600 s default, 3600 max) moves it to the background before that.

## `neuro_job` (VS Code `run_in_terminal`, `get_terminal_output`, `send_to_terminal`, `kill_terminal`)

`src-tauri/src/neuro_jobs.rs`. Shell: PowerShell on Windows (pwsh when present) with `-Command` (not `-EncodedCommand`: Windows PowerShell writes errors as CLIXML when an encoded command runs with redirected stderr); `$LASTEXITCODE` / `$?` become the exit code. Windows PowerShell 5 has no `&&` / `||`, so a top-level chain (outside quotes and brackets) is rewritten into `if` blocks with bash semantics (`a && b || c` is `(a && b) || c`). bash elsewhere. `shell` picks cmd (command passed verbatim with `/S /C "…"`) / bash / sh.

| Action | Does |
|--------|------|
| `run` sync (default) | Waits up to `timeout_s`; a prompt, a local server URL followed by 5 s of quiet (a dev server started without `background`), or the timeout returns early with the job still running. |
| `run` background | Returns when it settles: a local URL printed (dev server), `wait_for` regex, 3 s of quiet, exit, or `wait_s`. |
| `output` | New output since the model's last read (`since: start` for all); `wait_s` waits for more. |
| `input` | Writes one answer to stdin. Refused when the last line asks for a secret. |
| `stop` | Process tree (taskkill /T, or the Unix process group). `all: true` stops the session's jobs. |
| `list` | This session's jobs, plus other sessions' jobs in the workspace (read-only, via `jobs/index.json`). |

Output for the model goes through `neuro_output.rs`: ANSI and carriage-return redraws stripped, noise compressed by command family (VS Code `terminalOutputCompressor`), head + tail truncation that keeps error lines from the middle. Prompt detection follows VS Code's output monitor: high-confidence patterns at once, likely ones after 2.5 s of quiet, "press h for help" lines ignored, password / token / OTP prompts reported as secrets and never answered. Logs: `{data}/jobs/<workspace>-<hash>/<id>.log` (64 MB cap); memory keeps the last 4 MB.

## `neuro_task` (VS Code task providers, `run_task`, problem matchers)

`neuro_tasks.rs`. Detection order: `.vscode/tasks.json` (JSONC, `${workspaceFolder}` / `${env:X}`, platform overrides, `group` / `isDefault`, `problemMatcher`, `isBackground`, `dependsOn`), `package.json` scripts (package manager from the lockfile; `pre` / `post` hooks folded), Cargo (+ `tauri dev` / `tauri build` for a Tauri app), Go, Python, .NET, Makefile, Deno, bare `tsconfig.json`. The root and up to 12 first-level folders with a manifest. Dev / watch / start scripts run in the background.

Matchers (`neuro_matchers.rs`): `$tsc` (both formats), `$rustc` (header + `-->`), `$eslint-stylish`, `$eslint-compact`, `$msCompile`, `$gcc`, `$go`, Python tracebacks and pytest, Node stack traces. A job without a task picks matchers from its command.

## Problems (`neuro_problems.rs`)

After every run: `{data}/jobs/problems.json` holds the latest problems per workspace and slot (task id, or the command's program). A clean run of the slot removes it. Failed runs also write up to two `failure` memories (normalised, so a repeat confirms). The app reads them with `neuro_task_problems(root)`:

- the workspace Problems list shows them per file (`NeuroWorkspace.tsx`, refreshed on turn end and every 15 s),
- `neuroFinishTurn` adds failed runs from this turn to the VERIFY note under `=== BUILD / TEST (task and job runs that failed) ===`, and keeps them there until a clean run of the same slot (`renderTaskNote`, `neuroNoteTurnStart` marks the turn start).

## Code intelligence (`neuro_intel.rs`)

- `neuro_usages`: TS/JS uses the project's tsserver (`references`); other languages use `classify()`, a lexer that marks every byte as code / comment / string (template and f-string interpolations are code; Rust raw strings and lifetimes, Python prefixes and triple quotes, Lua long brackets, C# verbatim, C++ raw strings, Go raw strings, JS regex literals; HTML / Vue / Svelte: only `<script>` / `<style>` bodies are code). Mentions in strings, comments and other languages are listed separately (Tauri command names inside `invoke("…")`).
- `neuro_rename`: TS/JS through tsserver `rename` (prefix / suffix text for shorthand properties, `providePrefixAndSuffixTextForRename`). Elsewhere code occurrences in same-language files; member accesses are skipped unless the target is a method. Refused with nothing written: invalid or reserved name, the new name already defined, several definitions without `path` (or, lexically, without `scope=file` / `force`), a file that would stop parsing, a location outside the workspace or in a dependency. Atomic write with restore. Uses `with_fresh_index` (no 3 s refresh throttle).
- `neuro_search`: weighted reciprocal-rank fusion (k = 60) of BM25 + concepts (`WorkspaceIndex::locate`), call-graph neighbours of the top three hits (weight 0.5) and, when the Embed model is set up, cosine similarity over symbol embeddings. Chunks are index symbols (files without symbols as a whole), keyed by model + path + range + file stamp, so a lookup needs no file read. Each search embeds up to 256 missing chunks (25 s budget), so coverage grows; vectors live in `{data}/embeddings/<model hash>.bin` (`neuro_vectors.rs`: int8 + scale, append-only, fs2 locks, shared by sessions, reset past 256 MB).

The Embed model setting lives in the WebView; `embeddings.ts` mirrors it with `coding_embed_sync` (debounced, and once at start): URL and model to `{data}/coding-embed.json`, the API key through `secrets::coding_embed_key_set` (OS keychain when the user keeps keys there, else `coding-embed.key`, 0600). The key never goes into the JSON, logs, packs or docs.

## `neuro_package` (Tauri 2 installers)

`neuro_package.rs`. Actions `check`, `plan`, `scaffold`, `icons`, `build`, `status`.

- Detection: an existing Tauri app (`src-tauri/tauri.conf.json`, `.json5`, `Tauri.toml`), a bundled web app (Vite `outDir` and `server.port`, CRA, Angular `outputPath`/`browser`, Next `output: 'export'`, SvelteKit + adapter-static, Nuxt generate, Astro, Parcel, webpack), or a static site (`index.html` in the folder or in public / www / web / site / app / src / docs / html / static).
- Scaffold writes `src-tauri/` (Cargo.toml with Tauri's size profile and `[workspace]` when an enclosing Cargo workspace exists, build.rs, main.rs, lib.rs `<slug>_lib`, tauri.conf.json, capabilities/default.json, .gitignore, .taurignore) and the icon set. Identifier default `com.<slug>.desktop`; version made MSI-safe. Nothing is overwritten without `force`.
- A static site in the project folder itself is copied by the generated build.rs into `.tauri-web/` (frontendDist), because Tauri embeds a whole folder and the project folder also holds `src-tauri/target`.
- Icons: from `icon=<image>`, a ≥ 256 px image in the project, or a generated tile; PNG 32 / 128 / 256 / 512, ICO (DIB 16–64 + PNG 256, like Tauri's generator), ICNS (ic07–ic10).
- Build: `<cli> build --ci --bundles nsis,msi` (macOS app,dmg; Linux deb,appimage) as a background job with Rustc / Tsc / MsCompile matchers. CLI: the project's own, then `cargo tauri`, then `npx --yes @tauri-apps/cli@2`. Preflight refuses a missing icon.ico or frontendDist (force overrides) and warns on an MSI-incompatible version. `status` lists installers under `target/{release,debug}/bundle` (and `CARGO_TARGET_DIR`) and maps known failures to fixes (WiX light.exe → VBSCRIPT feature, missing MSVC linker, first-build NSIS / WiX download, icons, web assets).

## Do not

- Expose the coding tools to the main chat's server, or to SSH / side-channel sessions.
- Send a password, token or key through `neuro_job` input, or log the Embed model key.
- Let a job outlive its session, or reuse another session's job ids for input.
- Overwrite a user's `src-tauri/` files without `force`, or modify `package.json` during scaffold.
- Treat lexical rename as exact: it reports what it skipped (member accesses, strings, comments, other languages) for the model to review.

## Source map

- Server, profile, threading, cancellation: `src-tauri/src/neuro_mcp.rs`
- Jobs: `neuro_jobs.rs`; output: `neuro_output.rs`; matchers: `neuro_matchers.rs`; tasks: `neuro_tasks.rs`; problems: `neuro_problems.rs`
- Code intelligence: `neuro_intel.rs`, `neuro_tsserver.rs` (`references`, `rename_locations`), `neuro_vectors.rs`, `neuro_index.rs` (`chunks`, `with_fresh_index`)
- Embedding mirror: `neuro_embed.rs` (`coding_embed_sync`, `embed_blocking`), `secrets.rs` (`coding_embed_key_*`), `src/lib/embeddings.ts`
- Packaging: `neuro_package.rs`
- App side: `src/lib/api/neuroTasks.ts`, `src/lib/neuroTurn.ts` (task note), `src/components/NeuroWorkspace.tsx` (Problems), `src/lib/neuroChat.ts` (`CODING_TOOLS_RULE`)
