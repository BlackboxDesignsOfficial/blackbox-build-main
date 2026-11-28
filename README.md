<p align="center">
  <img src="assets/logo.png" alt="Blackbox Build logo" width="128" height="128" />
</p>

<h1 align="center">Blackbox Build</h1>

<p align="center"><strong>A neurosymbolic workbench for the Grok Build CLI</strong></p>
<p align="center"><em>Chats with memory · Coding Agent · Neurosymbolic pipeline · Builds, tests and installers · Remote IM · Personalization</em></p>
<p align="center"><a href="https://github.com/BlackboxDesignsOfficial/Blackbox-Build-App">github.com/BlackboxDesignsOfficial/Blackbox-Build-App</a> · <a href="https://github.com/BlackboxDesignsOfficial/Blackbox-Build-App/releases">Releases</a></p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT License" /></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey" alt="Platforms" />
  <img src="https://img.shields.io/badge/Tauri-2-orange" alt="Tauri 2" />
  <img src="https://img.shields.io/badge/note-unofficial-yellow" alt="Unofficial" />
</p>

---

> [!NOTE]
> Blackbox Build is a desktop workbench for the local [Grok Build](https://x.ai) CLI (`grok agent stdio`). It is **not an official xAI product** and bundles no model backend: every model call, tool run and permission goes through the `grok` CLI you installed and signed in to. The app adds the workbench around it and a symbolic layer (memory, planning, checks) that makes the CLI's coding work more reliable.
>
> Grok models are not the only choice: other providers (Venice, OpenRouter, DeepSeek, Requesty, Zhipu or any OpenAI-compatible relay) can be chosen in **Settings → Account → Custom providers**, and the CLI runs them the same way.
>
> Blackbox Build was built using [RongleCat's grok-app](https://github.com/RongleCat/grok-app) as its template (see [Credits](#credits)).

## Contents

- [Highlights](#highlights)
- [The Coding Agent](#the-coding-agent)
- [Workbench features](#workbench-features)
- [Install](#install)
- [First run](#first-run)
- [Platform notes](#platform-notes)
- [Data folders](#data-folders)
- [Development](#development)
- [Documentation](#documentation)
- [Credits](#credits)
- [License](#license)

## Highlights

- 🧠 **Coding Agent with a neurosymbolic pipeline** — an editor on your real folders beside its own Grok Build chat. Before each message the app recalls what the project and your training sets taught it, grounds the request in the code by meaning, plans the edits with SWI-Prolog over a workspace index and packs the right context; after each turn it verifies every changed file and learns from the result. Every message is a task the agent carries through until it is done.
- 📚 **Training sets from your documentation** — import a folder of docs and examples and each subfolder becomes a training set; every passage is recalled by words and by meaning whenever a request needs it.
- 🛠️ **Builds, tests and commands** — the agent runs your project's own tasks (package.json, tasks.json, Cargo, Go, Python, .NET, Makefile, Deno) and gets errors back as file and line; long commands and dev servers run as background jobs.
- 🔎 **Code intelligence** — find every usage of a symbol, rename it safely across the workspace, and search code by meaning.
- 📦 **Desktop apps and installers** — turn a web app into a Tauri desktop app and build an NSIS setup and an MSI (Windows), an app and DMG (macOS) or a .deb and AppImage (Linux).
- 🔌 **Your choice of provider** — Grok models with your xAI account, or other providers added in Settings (Venice, OpenRouter, DeepSeek and more). Choose the provider in Settings (**Use**); the model menus of Chats and the Coding Agent then list only that provider's models, the ones you picked for it.
- 💬 **Chats with memory** — the Chats section is for conversations: every message recalls what your earlier chats established, by words and by meaning, finished exchanges are remembered for your other chats, attached images go to the model's own vision, and each chat's **Chat settings** (note, rules, system prompt, max turns, plugin folders) work with the pipeline. Project and code work belongs to the Coding Agent.
- 🗂️ **Workbench** — parallel sessions with background streaming, session forks, a CodeMirror editor, diffs and rich media previews.
- 📲 **Remote IM and APIs** — reach your local agent from Telegram, Discord, Slack, Feishu/Lark and more, a token-gated mobile mirror, and a loopback session API.
- 🎨 **Personalization** — themes, skins (`.bbskin`), wallpapers, fonts, a desktop companion, and 15 interface languages.

## The Coding Agent

The **Coding Agent** tab pairs an editor with the **Blackbox Code** chat, a Grok Build CLI session of its own. The model (the neural half) reads and writes the code; the app's pipeline (the symbolic half) works around every message:

- **Recall** of rules, lessons, solutions and failures from this project, structurally similar projects and your training sets, ranked by words with code-aware synonyms, by the call graph and by meaning over all of memory (vectors cached per model and filled in incrementally).
- **Grounding** of each request, and each of its parts, in the code by meaning: the functions that do what was asked are found whatever words they use, and a part nothing stands out for is marked as new code.
- **Planning** by SWI-Prolog over the word matches, those meaning links and the call graph: which code to touch, in what order, which callers to re-check, with a confidence score that tells the model whether to go straight to the targets or locate the code first.
- **Verification** after each turn: parse checks, duplicate definitions, machine-checked rules, the HTML/CSS linter, Datalog rules over the syntax tree, and failed builds or tests. Problems go back to the model at the start of its next turn and into memory.
- **Agent tools** (`neuro_*` over MCP): plan, locate, check, apply multi-file edits atomically, snapshot HTML pages, run tasks and background jobs, find usages, rename, search by meaning, and package desktop installers.
- **Training sets** built in (web development, responsive design, drawing quality) or imported straight from your own documentation and examples: each subfolder of a folder becomes a set, recalled by words and by meaning.
- **Autopilot** carries every message through as a task until it is done, and the **prompt queue** lines up the next tasks, each with the skills and files attached to it; the agent can also have MCP servers of its own (Settings → Account → Coding MCP).

The pipeline runs on three parts, and the app is built to have all of them: the Grok Build CLI (the model), an embedding model (meaning) and SWI-Prolog (logic). It never picks a model or a reasoning level for you and never limits how much code the model writes. Requirements, setup, best practices and troubleshooting: [docs/CODING-AGENT-GUIDE.md](docs/CODING-AGENT-GUIDE.md).

## Workbench features

**Sessions and agents**
- Native Grok Build sessions over ACP with permission tiers (Ask, allow once, allow for the session, always-approve) and model / reasoning selection.
- A structured timeline of reasoning, tool calls and answers, streamed live; queue follow-ups while the agent works, steer the active turn, prompt history.
- Plan and goal tracking, session forks from any reply, attaching other sessions as context, archive and search.

**Files and media**
- CodeMirror 6 editor with two-way sync, visual diffs with accept / reject / revert, previews for images, video, audio, PDF and Office documents, share-card export.
- Image and video generation from the composer, and a side browser for local web previews.

**Extensions and automation**
- Slash commands and skills aligned with Grok Build, MCP servers, plugins, agents and hooks, scheduled automations with execution logs.

**Remote access**
- Bridges for Feishu/Lark, Telegram, Discord, Slack, DingTalk, WeCom, WeChat, QQ, Matrix, LINE and Weibo; a token-gated mobile web mirror; loopback REST endpoints (`GET /v1/sessions`, `POST /v1/sessions/{id}/turns`).

**Accounts and providers**
- Official sign-in, account switching, SuperGrok quota and usage heatmaps, shared or independent agent home.
- Other providers next to Grok: custom provider relays (Venice, OpenRouter, OrcaRouter, Requesty, DeepSeek, Zhipu, OpenCode Go, Volcengine Ark or any OpenAI-compatible endpoint) set up in **Settings → Account → Custom providers**, each with the request models you choose for it. Custom providers need **Settings → General → App → Session data** set to **Independent**; the install guide lists which provider setups are not finished yet.

## Install

Download the installer from the [Releases](https://github.com/BlackboxDesignsOfficial/Blackbox-Build-App/releases) page; the short guide next to it ([docs/INSTALLER-README.md](docs/INSTALLER-README.md)) lists what the app and the pipeline need (the Grok Build CLI, an embedding model such as Ollama with `nomic-embed-text`, and SWI-Prolog) and which provider setups are not finished yet. The app checks the releases once a day and in **Settings → About → Check for updates**, and only offers the download: nothing replaces an installed build behind your back.

To build it yourself:

1. Install **Node.js 22+**, **pnpm 9+** and a stable **Rust** toolchain ([rustup](https://rustup.rs)), plus the platform build tools: on Windows the [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) (WebView2 ships with Windows 11), on macOS `xcode-select --install`, on Linux the WebKitGTK 4.1 development packages (see [docs/BUILD.md](docs/BUILD.md)).
2. In the project folder:
   ```bash
   pnpm install
   pnpm tauri build   # Windows (PowerShell or cmd)
   pnpm build         # macOS / Linux (picks the target for this machine)
   ```
3. Run the installer: on Windows `src-tauri\target\release\bundle\nsis\Blackbox Build_<version>_x64-setup.exe`; on macOS and Linux the script prints the paths under `src-tauri/target/<target>/release/bundle/` (`dmg/`, `appimage/`, `deb/`, `rpm/`).

`pnpm build:help` lists every target, including cross-builds. `pnpm build` also puts the install guide next to each installer (`node scripts/place-installer-readme.mjs` after a plain `pnpm tauri build`). To upgrade, install the newer release or pull the new source and build again; settings, sessions and memory stay in the data folder.

## First run

1. Open Blackbox Build. The setup wizard checks for the Grok Build CLI and can install it.
2. Sign in with your official account, add an API key, configure a custom relay, or choose **Use existing CLI sign-in** if your `grok` CLI is already authenticated.
3. Start a conversation in **Chats**. For coding work, open the **Coding Agent** tab and pick a folder.
4. Complete the pipeline: an embedding model in **Settings → Account → Embed model** (for example Ollama with `ollama pull nomic-embed-text`, then **Test**) and [SWI-Prolog](https://www.swi-prolog.org/download/stable) for the logic planner and the Datalog rules. The Embed model tab shows both as ready.

Requirements: the local **Grok Build CLI** (`grok`) 0.2.112 or newer (`grok update` upgrades it), an embedding model and SWI-Prolog. Behind a proxy, set it under **Settings → Runtime → Network** and press **Test connection**; the app passes it to every agent process.

Data from builds made under the app's earlier name (data folder, WebView storage, saved keys, deep links and skin packs) moves over automatically on first launch, and `.grokskin` skin packs open as well.

## Platform notes

**Windows SmartScreen.** Builds you make yourself are not code-signed, so SmartScreen may warn on first launch: choose **More info → Run anyway**. Antivirus heuristics can flag unsigned Tauri apps too; exclude the install folder if you trust your build.

**macOS Gatekeeper.** Self-built apps are not notarized. If macOS refuses to open the app: `xattr -cr "/Applications/Blackbox Build.app"`, or **System Settings → Privacy & Security → Open Anyway**.

**Linux libraries.** The AppImage uses the host's EGL and WebKitGTK. On a clean Debian/Ubuntu: `sudo apt-get install -y libegl1 libgles2 libwebkit2gtk-4.1-0 libayatana-appindicator3-1`. On some Wayland setups (for example Hyprland with AMD GPUs) prefer the `.deb` / `.rpm`, or run the AppImage with `WEBKIT_DISABLE_DMABUF_RENDERER=1`; `scripts/run-linux-appimage-system-webkit.sh` runs an extracted AppImage against the system WebKit (`GROK_SKIP_SYSTEM_WEBKIT=1` keeps the bundled one).

**Linux sandbox (Ubuntu 24.04+).** If the agent sandbox cannot start, allow unprivileged user namespaces (`sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0`, persisted in `/etc/sysctl.d/99-userns.conf`) or turn the sandbox off in **Settings → Runtime → Sandbox**.

## Data folders

Override the location with the `BLACKBOX_HOME` environment variable.

| System | Default |
|:--|:--|
| Windows | `%APPDATA%\blackboxbuild\blackbox-build\data` |
| macOS | `~/Library/Application Support/com.blackboxbuild.blackbox-build/` |
| Linux | `~/.local/share/blackbox-build/` |

```text
<app data>/
  settings.json            preferences
  secrets.json             key metadata (keys in the OS keychain when enabled)
  projects.json            project registry
  sessions_index.json      session index
  sessions/                session history
  neurosymbolic-memory.json  the pipeline's memory
  coding-mcp.json          the Coding Agent's MCP servers
  coding-embed.json        the embedding model as the agent's tools see it (no key)
  jobs/                    the agent's job logs and build / test problems
  embeddings/              vectors for code search by meaning
  knowledge-packs/         training sets (built in, imported and trained)
  agent-home/              independent-mode GROK_HOME
  logs/                    diagnostics
```

## Development

```bash
pnpm install
pnpm dev                    # desktop app with hot reload (runs beside an installed build)
pnpm dev:ui                 # web UI only
BLACKBOX_ACP=mock pnpm dev  # no CLI needed
pnpm typecheck && pnpm lint && pnpm test
cd src-tauri && cargo test
```

`pnpm dev` uses `src-tauri/tauri.dev.conf.json` (identifier `com.blackboxbuild.desktop.dev`, product **Blackbox Build Dev**) so it can run next to an installed build; both share the data folder unless `BLACKBOX_HOME` is set. Packaging, cross-compiling and troubleshooting: [docs/BUILD.md](docs/BUILD.md).

## Documentation

| | |
|:--|:--|
| Install guide (next to each installer) | [docs/INSTALLER-README.md](docs/INSTALLER-README.md) |
| Coding Agent user guide | [docs/CODING-AGENT-GUIDE.md](docs/CODING-AGENT-GUIDE.md) |
| Rules for contributors and agents | [AGENTS.md](AGENTS.md), [docs/llm-wiki/](docs/llm-wiki/) |
| Building and packaging | [docs/BUILD.md](docs/BUILD.md) |
| Changes | [CHANGELOG.md](CHANGELOG.md) |
| Contributing | [CONTRIBUTING.md](CONTRIBUTING.md) |
| Code of conduct | [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) |
| Security | [SECURITY.md](SECURITY.md) |

## Credits

Blackbox Build was built using **RongleCat's grok-app**, an open-source desktop app for the Grok Build CLI, as its template: [github.com/RongleCat/grok-app](https://github.com/RongleCat/grok-app). Its workbench, session handling and much of the interface are the base this project grew from. Thanks to RongleCat and its contributors.

## License

MIT. See [LICENSE](LICENSE), which keeps the copyright notice of RongleCat's grok-app, the open-source project Blackbox Build grew from, as the MIT license requires. Grok, Grok Build and xAI and respective providers are trademarks of their owners; Blackbox Build is not affiliated with them.
