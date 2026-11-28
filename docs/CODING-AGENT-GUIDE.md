# Blackbox Build: Coding Agent guide

This guide introduces the **Coding Agent** tab: what it is, what to install, how to set it up, how to teach it your own documentation, how to get the best results from it, and what to do when something does not work. For how the pipeline is built internally, see the developer pages in [docs/llm-wiki](./llm-wiki/): [coding-agent.md](./llm-wiki/coding-agent.md), [neurosymbolic-pipeline.md](./llm-wiki/neurosymbolic-pipeline.md) and [semantic-pipeline.md](./llm-wiki/semantic-pipeline.md).

## What the Coding Agent is

The Coding Agent is a code editor and an AI coding chat side by side, working on real folders on your PC. The left side is an editor in the style of Pulsar or Atom (explorer, tabs, syntax checking, a live HTML preview, a Run button). The right side is the **Blackbox Code** chat, a Grok Build CLI session that is separate from your regular chats.

Two halves work together on every message. The **neural** half is the Grok Build CLI model you pick: it reads, decides and writes the code. The **symbolic** half is the app's pipeline: before a message goes out, it recalls relevant knowledge (what the project taught it and the training sets made from your documentation), plans which code to touch and packs the right context; after each turn, it checks every file the model changed and learns from the outcome. Every message is a task the agent carries through until it is done. The pipeline never picks a model or a reasoning level for you, never limits how much code the model writes, and never calls any chat model other than the Grok Build CLI.

## Requirements

The Coding Agent is built around its full pipeline, and the pipeline needs all of its parts:

| Component | Its part in the pipeline |
|---|---|
| Blackbox Build and a signed-in Grok Build CLI | The model that reads, decides and writes the code (the neural half) |
| An embedding model (Ollama, LM Studio or an OpenAI-compatible API) | Meaning: recall by meaning, grounding each request in the code that does what it asks, the agent's code search by meaning, and Enhance |
| SWI-Prolog 10 | Logic: the planner that decides what to edit, in what order and what to re-check, and the Datalog rules checked after every turn |
| Microsoft Edge or Google Chrome | `neuro_snapshot`, the agent's way to look at an HTML page it built |

Microsoft Edge comes with Windows 10 and 11, so on Windows you install an embedding model and SWI-Prolog, and the pipeline is complete. For desktop apps and installers built from your web projects, the agent also needs Rust (from rustup) and, on Windows, the Microsoft C++ Build Tools.

To build the app from source you also need Node.js 20 or newer, pnpm 9, a stable Rust toolchain and the Tauri 2 prerequisites for your platform (on Windows: WebView2, which ships with Windows, and the Microsoft C++ Build Tools). See the [build notes](#building-from-source) below.

## Setting up

### SWI-Prolog

Download SWI-Prolog 10 from [swi-prolog.org](https://www.swi-prolog.org/download/stable) and install it with the default options. There is nothing to start or keep running: the app launches `swipl.exe` itself for each plan or rule check, without a console window, and each run takes well under a second.

The app finds SWI-Prolog automatically in its default folder (`C:\Program Files\swipl\bin\swipl.exe` on Windows) or on your `PATH`. If you installed it somewhere else, open **Settings → Account → Embed model** and enter the path to `swipl.exe` under *Logic engine*. The **Test** button there runs a real query through it. The same tab shows a *Pipeline status* list where *Logic planner* and *Datalog rules* turn green once SWI-Prolog is found.

### An embedding model

An embedding model is what makes the pipeline semantic: with it, each request is linked to the code that does what it asks, and to the knowledge that fits it, by meaning, not only by matching words. It is also what **Enhance** runs on. The model runs on your own machine (or behind any OpenAI-compatible API) and is configured separately from your chat providers.

With Ollama, install it from [ollama.com](https://ollama.com) and download an embedding model once, for example `ollama pull nomic-embed-text`. `qwen3-embedding:0.6b` is another light, good choice; `qwen3-embedding:latest` (8B) gives stronger results but uses about 6 GB of VRAM. Then open **Settings → Account → Embed model**, pick the *Ollama (local)* preset, check that the model name matches the one you pulled, and press **Test**. A successful test switches embeddings on and starts embedding your memory and your code in the background. If Ollama is not running when the app needs it, the app starts it (hidden), so you do not have to keep its window or tray app open. The model is loaded as soon as the Coding Agent opens and kept loaded while it stays open; if it is still loading when you send a message, the message waits for it (the chat says so), so every request gets the whole pipeline, recall and grounding by meaning included.

LM Studio works the same way: load an embedding model, start its local server, and use the *LM Studio (local)* preset. For a hosted service, choose *OpenAI* or *Custom* and enter the base URL, model name and API key. The API key is stored in the app's local storage on this PC, and a copy is kept where your other API keys are (the OS keychain, if you chose to store keys there) so the agent's code search can use the same model. It is never written into a project, a log or a training set.

With a model set up, every function and class in the open folder is embedded once, in the background, while you work (a large project takes a few minutes the first time; after that only changed code is embedded again). Planning uses these vectors on every message, and the agent's `neuro_search` tool uses them to find code by meaning.

Every piece of memory is embedded once per model and the vectors are kept on disk, one set per model. Recall by meaning compares your request with all of memory, not a sample of it, and only new or changed entries are ever embedded again. Switching to another model fills that model's vectors in the background (this project's entries first, then the most used), while recall keeps working with word matching; switching back costs nothing, because the earlier model's vectors are still there.

The same model serves the whole app: the pipeline in the main chat and the Coding Agent, and the Grok Build CLI's own memory (when the app runs the CLI with its own data folder; in shared mode the CLI keeps its own setting). There is no separate embedding setting for the main chat any more.

The Embed model tab shows whether the model's server answers, when the embedding model was last used, how many texts it has embedded and how many came from the cache, how much of memory has vectors for the current model (and whether they are still filling in), and the last error, so you can confirm it is being used without opening developer tools.

### Coding MCP servers (optional)

The Coding Agent deliberately does not see the MCP servers you connected to the main chat (for example an editor bridge such as atom-mcp). It gets its built-in file and shell tools, the app's own `neuro_*` tools, and only the servers you add under **Settings → Account → Coding MCP**. Each server needs a name, a command, its arguments (one per line) and, if needed, environment variables (`KEY=value`, one per line), and can be switched on or off. These servers are never offered to the main chat. A session's servers are fixed when it opens, so start a new Coding Agent chat (**New**) after changing them.

## Working in the Coding Agent

### The workspace

**New Project** asks for a name and creates an empty project folder in *Documents › Blackbox Code Projects*, then opens it; **Add folder** opens any existing folder. The app remembers both. The explorer lists the real files on disk, and new files, folders and renames happen on disk. *Remove from workspace* only hides an entry, as in Pulsar. Edits are saved with Ctrl+S, which also runs the save checks (syntax, duplicate definitions, constraints and learned rules, plus the HTML and CSS linter for markup). When the agent edits a file you have open, an unmodified tab reloads at once; if you have unsaved changes in it, a banner lets you choose which version to keep.

The editor's side rail shows the **Outline** of the current file and its **Problems**. The **Run** button runs the current file with its own interpreter (Node, TypeScript, Python, Lua, Ruby, Go, shell, PowerShell or batch, if installed) and shows its output, with a shortcut to ask the agent about a failure.

The **Tools** dock below the editor holds *Check* (run the checks on any file), *Graph* (who calls what), *Memory* (what the pipeline has learned, and adding your own rules), *Training sets* (the knowledge the pipeline recalls, and importing your own documentation into it, see [Training sets](#training-sets)) and *Overview* (the index, memory and the pipeline at a glance). The dock opens without a project too: *Memory*, *Training sets* and *Overview* work on their own, while *Check* and *Graph* need a project open and say so. Planning needs no tab of its own: it runs in the background on every message.

### The live HTML preview

For an HTML file, **Preview ↗** opens the live preview in its own window, which you can resize, maximise or move to another screen. The app serves the page's whole workspace folder to that window, so linked stylesheets, scripts, ES modules, images, fonts, `fetch` calls and links to other pages all work as they would on a web server. Unsaved editor changes appear immediately, and the page reloads by itself whenever any file it loaded changes, including files the agent edits. The toolbar offers fixed device widths (phone, tablet, laptop, desktop) and Reload.

The agent cannot see your preview window, so it has its own tool, `neuro_snapshot`, which renders the page with the same browser engine (Microsoft Edge) and returns a screenshot. Asking it to "take a snapshot of index.html and check the layout" uses that tool.

### The chat

Above the chat you choose the provider, the model, the reasoning level and the access level (how much the agent may do without asking). The provider list holds Grok Build and every custom provider you set up in **Settings → Account → Custom providers** (Venice, DeepSeek, OpenRouter and others). The model list shows only the selected provider's models, and the app remembers the model you last used with each provider. You can change the model in the middle of a task: during a turn the change is queued and applied before the next step.

The header shows the folder and whether the agent is working, and marks a finished task with ✓. **New** starts a clean session and **Stop** ends the current turn. Attach files with the file picker and add skills with **Skills**.

### Writing requests that work well

The pipeline already finds the relevant files, plans the order of edits and recalls past solutions, so you do not need to list everything yourself. What helps most is saying what you want to happen and how you will know it is done: "the start menu opens on click and closes when clicking outside it" gives the agent a clear finish line, where "fix the menu" does not. One goal per message works better than several unrelated ones; for a list of separate tasks, use the prompt queue.

A few phrases map to specific behaviour. Mentioning the *outline*, *problems*, *errors*, *warnings* or *lint* sends the editor's current Problems list with your message, so "fix the problems in the outline" works as you would expect. Asking for a *snapshot* or to *look at* a page makes the agent use `neuro_snapshot`. Saying *this* or *it* while a file is open (and with Enhance on) points the agent at that file, or at your selection.

### Builds, tests and commands

The agent runs your project's own tasks with `neuro_task`: the scripts in `package.json`, the tasks in `.vscode/tasks.json`, `cargo check` / `build` / `test`, Go, Python, .NET, Makefile and Deno tasks, and `tauri dev` / `tauri build` for a Tauri app. Compiler and linter errors come back as file and line, appear in the editor's **Problems** list for the open file, and are handed to the agent at the start of its next turn until a later run of the same task passes. You can ask for this directly ("run the tests and fix what fails"); the agent is also told to run the build or type check before it says a change is done.

Any other command goes through `neuro_job` (PowerShell on Windows, where `&&` and `||` chains work too; bash elsewhere). Short commands run to the end. Dev servers, file watchers and long builds run in the background: the agent gets a job id, checks the output when it needs to, and stops the job when it is done. A server started without background mode is noticed once it is serving, so the call does not hang. When a command asks a question (y/n, a menu, "press any key"), the agent can answer it, but it never types a password, token or key: it stops and asks you to run that command yourself. Jobs belong to the chat session and end when the session ends. Your access level applies: in *Ask* mode you approve each job and see its command first; choosing *Always allow* for `neuro_job` allows every command it runs from then on.

### Finding, renaming and searching code

Ask "where is X used?" or "rename X to Y" and the agent uses `neuro_usages` and `neuro_rename`. For TypeScript and JavaScript they use your project's own TypeScript language service, so imports, aliases and shorthand properties are followed exactly. For other languages they look at code only, never at strings or comments, and list anything they left alone (a name inside a string, a member of another object) for the agent to review. A rename changes every file at once or nothing: it refuses a name that is already taken, an ambiguous name defined in several places, or a change that would leave a file unparseable. "Find the code that …" uses `neuro_search`, which combines word matching, the call graph and meaning.

### Desktop apps and installers

Ask the agent to turn your web project into a desktop app or to make an installer, and it uses `neuro_package` with [Tauri](https://tauri.app). It works with Vite, React, Vue, Svelte, Angular and Next.js (static export) projects and with plain HTML/JavaScript folders, and builds existing Tauri apps as they are. The steps are: *check* (which tools this PC has), *plan* (what it would add, without writing anything), *scaffold* (adds a `src-tauri` folder with the app's settings and icons, never overwriting your files), and *build*. On Windows a build produces an NSIS setup program (`…-setup.exe`) and an MSI installer; on macOS an app and a disk image; on Linux a .deb and an AppImage. Pass a square image (1024 × 1024 is best) for the app icon, or the agent generates a simple one.

The first build compiles Tauri and takes several minutes, and on Windows it downloads the NSIS and WiX installer tools once (internet access needed). The installers end up in `src-tauri/target/release/bundle/`; the agent reports their paths and sizes when the build finishes.

### Enhance

**Enhance** (the ✨ button) runs on the embedding model. When it is on, each message is improved before it is sent, through a short back-and-forth between two models. The Grok model rewrites your request into a more specific version using what the workspace knows (current problems, the last run, past solutions), without adding things you did not ask for. The embedding model then reviews the draft: whether it still means what you asked, whether any of your sentences were dropped, and whether it ignores relevant context. The review goes back for a revision, up to three rounds. The version that passes is sent with your original wording attached; if every draft drifted too far, your own words are sent unchanged. Your message shows an *enhanced request* panel with the final text, the number of rounds and how closely it matches your intent. Each round adds a few seconds, so Enhance suits larger or vaguer requests more than quick ones.

### Autopilot: every task runs until it is done

Every message you send is a task, and the agent works through it across as many turns as it needs, without you prompting each step. Each reply ends with a status line: `NEXT: <next step>` while work remains, or `DONE` when the whole task is complete and working (common variants such as "Status: DONE" or "Next step:" count too). After each turn the app checks the files that changed, then either continues with the next step, fixing anything the checks found first, or stops because the task is done. The steps taken so far are listed above the chat. Temporary CLI problems such as rate limits or network errors are retried up to three times (after 5, 15 and 40 seconds), and a turn that keeps going after `DONE` is stopped.

So that a stuck task cannot spend your credits in a loop, the agent pauses on its own after two turns in a row without progress, or when the same checks keep failing on the same files after two fix attempts; the notice says why. **Resume** continues a paused task where it stopped, and **Stop** halts at once.

### The prompt queue

The queue lines up tasks to run one after another. As soon as you type, a **+ Queue** button appears next to Send and adds the draft to the queue; a line containing only `---` separates several prompts, so a whole list can be queued at once. Skills and files you attached to the draft go with it: they show on the queued prompt and are sent with it when it runs. While the agent is working, Enter queues what you typed, and the queue starts by itself as soon as the current task is done. When nothing is running, **Start** runs it. Each item runs as its own task in the same session and is told which item it is, what earlier items finished and how many remain. A failed item is marked and the queue moves on (**retry** puts it back). **Pause** stops after the current item: it is still marked done or failed, and the queue stays paused. Stop halts at once, also while a prompt is still being prepared, and always releases the item the queue was on: it goes back as a pending prompt that **Resume** picks up, or that you can reorder, edit or remove. A failed item can be retried or removed. Double-click a queued prompt to edit it, and use the arrows to reorder. The queue is saved per folder and survives restarts.

### Training sets

A training set is the knowledge of one domain, such as a language, an engine, a library or a game's scripting API: its documentation and examples, taught into the pipeline's memory and recalled automatically whenever a request touches the domain, so the agent works from your documentation instead of from what it half remembers. Three come built in: web development fundamentals, responsive web design, and drawing objects at high quality with canvas, SVG and CSS. Machine-checkable rules in a set are enforced on the files they apply to.

Your own documentation comes in through the *Training sets* tab. Put each domain in a subfolder of one folder, for example `Docs\cleo`, `Docs\luau` and `Docs\godot`, each holding that domain's guides, references and example code, then choose the parent folder (**Browse…**, or type its path and press **Import**). Each subfolder becomes a training set named after it, and files lying next to the subfolders form one named after the folder; a folder without subfolders is a single set. A single document or a training set's `.json` file can be imported the same way.

The import reads every text file: Markdown, text and HTML (converted to text) become passages, one per paragraph, each prefixed with the heading it sits under; their code blocks, and example and source files in any language, become example passages named after their file. Every passage is taught into memory at once. The embedding model fills the passages' vectors in the background, after which recall finds them by meaning: a request that describes what it needs in its own words still brings up the passage that explains it. Each set is also weighed by how much its example files resemble the project you are working on. Importing a folder again updates its sets: unchanged passages stay, new ones are added and those that are no longer in the files are removed. Images, archives, binaries and PDFs are skipped (export a PDF to text or Markdown first), as are files over 2 MB, build folders such as `node_modules`, and anything beyond 2,500 passages per set.

## How the pipeline works

Each time you send a message in the Coding Agent (and, for most of these steps, in the main chat as well), the pipeline does the following before the message reaches the model. **Recall** gathers relevant rules, lessons, past solutions and failures from memory, including your training sets, ranked by word matching with code-aware synonyms, by meaning, and by links in the code graph; what is found only by meaning is sent as a *Recalled by meaning* block. Memory from your other projects takes part too, weighted by how much each project resembles this one: the app keeps a profile of every project you open (its languages, frameworks or engine, build tools and layout), so a solution from another React and Vite app counts nearly as much as one from this project, while a lesson from an unrelated game mod counts less. Training sets are weighted the same way by how much their example files resemble this project. The Overview tab lists the projects and training sets closest to the one you have open. **Grounding** splits the request into its parts ("restore the tabs after a crash, and tell the user") and links the request and each part, by meaning, to the functions that do what it asks, even when the code uses none of your words; only links that stand out clearly from the rest of the code count. **Planning** combines those links with the code that matches the request's words in the workspace index, expands it through the call graph, adds what memory knows about files that similar solved or failed tasks touched, and lets SWI-Prolog decide what to edit, in what order, which callers to re-check and which names are already defined elsewhere. The plan shows how each target was found (by words, by meaning, or both), maps each part of the request onto the code, and marks a part nothing in the code stands out for as likely new code. Its *Meaning* line says whether grounding ran; when it could not (no embedding model, or its server is not answering), the plan says it matched by words only, and the chat tells you once per session. The resulting *Plan* goes with the message, with a confidence score that tells the model how far to trust it: *high* when the first target is named in the request or clearly matches it, by words or by meaning (and higher still when both agree), so the model starts there; *medium* when it fits only partly, so the model reads the first target before editing; *low* when the evidence is weak (several candidates score alike, nothing matches the request well, or a similar attempt failed there before), so the model treats the plan as a hint and locates the code first. The plan names its reasons. A **context pack** adds the open files and workspace state the model needs, without repeating what it already saw in this session.

The **main chat** (the **Chats** section) is for chatting only; projects and code work belong to the Coding Agent, so the main chat has no projects, no folder picker and no import from Grok Build. It runs through the pipeline with what applies to a chat: every message recalls what your earlier chats established, by words and by meaning, and each finished exchange is remembered for your other chats. Images you attach go to the model's own vision. Everything under a chat's **Chat settings** (right-click a chat) works with the pipeline: the chat's note is given to the model as context (passwords, keys and tokens are hidden first), its own rules and system prompt take precedence over the app's chat notes, its max agent turns set the steps per message, and its plugin folders are there to use. Because memory lives in the pipeline, the main chat shows no context meter, like the Coding Agent. Automations, voice, the phone mirror, the session API and Remote IM go through the pipeline too.

When a turn ends, the pipeline **verifies** every file the model changed: does it still parse, did it duplicate a definition, does it break a rule from memory or a training set, does the HTML or CSS pass the linter, and do the **Datalog rules** (structural rules over the code's syntax tree, run by SWI-Prolog) find problems. Anything found is shown in the editor and handed to the model at the start of its next turn. Finally the pipeline **learns**: a finished task is stored as a solution and a stalled one as a failure, both as text recalled by meaning and as facts the planner uses.

The agent also has the app's own tools, all named `neuro_*`: recall and record knowledge, plan, locate code, check and verify files, view the call graph, apply several edits atomically with safety checks (`neuro_apply`), and snapshot a page (`neuro_snapshot`). In the Coding Agent it also runs tasks and commands (`neuro_task`, `neuro_job`), finds usages, renames and searches code (`neuro_usages`, `neuro_rename`, `neuro_search`) and builds installers (`neuro_package`). Failed builds and tests join the checks handed to the model at the start of its next turn, and their errors are remembered so a similar failure later is recognised.

## Troubleshooting

**The embedding model is not being used, or the chat says "Meaning is unavailable".** Open Settings → Account → Embed model. If it says *Off*, tick *Use an embedding model* (or press Test). If *Embeddings* says the server does not answer, check that Ollama is installed (the app starts a local Ollama itself, from its install folder or your `PATH`, unloads the model when you close the window to the tray, and stops that Ollama again when you quit) or start your server. If it shows an error, fix the base URL or model name it reports. A message waits for the model to load (up to a minute and a half for a large model on a slow disk) rather than going out without it; if it still has not answered by then, the message goes by words only and the chat says why. `ollama ps` should list the model while the Coding Agent is open.

**The plan says nothing or seems basic.** Check that *Logic planner* is green in the Embed model tab. If SWI-Prolog is not found, install it or set its path there. Planning also needs the workspace index, which builds when you open the folder.

**An imported training set is not recalled.** Check that it is listed in the *Training sets* tab with a number of passages. Passages are found by words straight away; finding them by meaning needs an embedding model, and a large set takes a while to embed the first time (Settings → Account → Embed model shows how much of memory has vectors). A domain made only of PDFs or images has nothing the import can read.

**Snapshots fail.** `neuro_snapshot` needs Microsoft Edge or Google Chrome. If you use a browser in an unusual location, set the `BLACKBOX_BROWSER` environment variable to its executable before starting the app.

**Autopilot keeps going after the task is finished, or stops too early.** It decides from the status line at the end of each reply. If a model rarely writes one, say so in the request ("end with DONE when finished"); the app also treats a reply that says the task is complete, with no edits that turn, as done. Use Resume to continue a paused run.

**The agent tries to use tools from another MCP server.** Start a new Coding Agent chat after updating the app or changing Coding MCP settings: a session's tool list is fixed when it opens, and older sessions may still have the main chat's servers.

**The agent thinks for a long time without creating anything (often in a new, empty folder).** Some models try to design a whole project in their reasoning before writing a file. In an empty folder the first step is kept lean: the model is asked for one small runnable file first (for a web game, an `index.html` with the core loop working), without the recalled rulebook it would otherwise plan against, and it builds the rest in later steps. If it still plans for about two minutes without touching a file, the app redirects it once to that first file. In folders with code, long thinking is never cut off (stopping a turn would throw its reasoning away). Asking for "a first playable version" also helps, and a lower reasoning level makes long planning rarer for large new projects.

**An installer build fails.** Ask the agent for the build status: it lists the errors and the fix for the common causes. On Windows: an MSI step that fails at `light.exe` needs the *VBSCRIPT* optional feature (Settings → System → Optional features), or build only the NSIS setup; a missing linker means the Microsoft C++ Build Tools ("Desktop development with C++") are not installed; the first build needs internet access to download NSIS and WiX. *check* lists what this PC is missing.

**A dev server or build the agent started is still running.** Jobs end with their chat session. To stop one earlier, ask the agent to stop its jobs (`neuro_job` *stop*), or start a new session.

**The agent says search by meaning is off.** The agent's code search uses the model from Settings → Account → Embed model. Switch it on there (or press Test); the agent sees the change at its next search.

**The app slows down or uses a lot of memory during long runs.** The Coding Agent chat keeps the newest 250 entries on screen once it passes 400 (the CLI session keeps everything), and the main chat's scroll performance debugger is off by default. Close the developer tools during long runs, since an open console keeps every message in memory.

## Building from source

Install dependencies with `pnpm install`, start the desktop app with `pnpm tauri dev`, and build a release with `pnpm tauri build`. Changes to the Rust side (`src-tauri`) need a restart of `pnpm tauri dev`; the running app locks its executable, so close it before rebuilding.

If `NODE_ENV=production` is set in your environment, `pnpm install` silently skips development tools (TypeScript, Vite, Vitest). Use `pnpm install --production=false`, or clear `NODE_ENV` first. If the project lives in a OneDrive folder, OneDrive can remove the links pnpm creates inside `node_modules`, which shows up as missing packages or errors such as `"blur2" is not exported`; `pnpm install --frozen-lockfile --prefer-offline --production=false --force` restores them from the local store.

The main chat's scroll performance debugger is off by default. To turn it on for profiling, set `VITE_SCROLL_PERF_DEBUG=true`, or run `localStorage.setItem("blackbox-build.scroll-perf-debug", "1")` in the developer console and reload.

## Where things are stored

| What | Where |
|---|---|
| Memory (rules, lessons, solutions, failures, and the lessons of taught training sets) | `neurosymbolic-memory.json` in the app's data folder, managed in the *Memory* tab (up to 20,000 entries; rules are always kept) |
| Training sets (built in and imported) | `knowledge-packs/` in the app's data folder, managed in the *Training sets* tab |
| Coding MCP servers | `coding-mcp.json` in the app's data folder |
| Embedding settings, SWI-Prolog path, prompt queue, workspace folders, the last training-set import folder | The app's local storage |
| Cached vectors for requests, code snippets and Enhance | The app's IndexedDB (*clear cache* in the Embed model tab) |
| Snapshots taken by `neuro_snapshot` | Your system's temporary folder (`blackbox-snapshot-*.png`) |
| Job output logs, and problems from the agent's builds and tests | `jobs/` in the app's data folder (`problems.json`, one folder of logs per workspace) |
| Embedding vectors for memory and for the agent's code search | `embeddings/` in the app's data folder, one file per embedding model (safe to delete; rebuilt on demand) |
| Project profiles (what each project is built with, for weighing other projects' lessons) | `project-profiles.json` in the app's data folder |
| The embedding setting as the agent's tools see it | `coding-embed.json` in the app's data folder (no API key); the key is with your other API keys |
| A desktop wrapper made by `neuro_package` | `src-tauri/` in your project (a static site in the project folder is copied to `.tauri-web/` for each build) |
| Logic planner and rule files | `src/lib/prolog/plan.pl` and `src/lib/prolog/rules.pl` in the source tree |
