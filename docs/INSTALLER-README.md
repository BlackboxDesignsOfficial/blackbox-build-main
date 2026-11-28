# Blackbox Build

Blackbox Build is a desktop app for the **Grok Build CLI** (`grok`). It is not an official xAI product: every model call goes through the `grok` CLI on your computer. The app adds two places to work and a pipeline that makes the model's work more reliable.

- **Chats**: talk with the model. Every message recalls what your earlier chats established, by words and by meaning, and each finished exchange is remembered for your other chats. Images you attach go straight to the model's own vision. Right-click a chat for **Chat settings**: a note the model sees as context, the chat's own rules and system prompt, max agent turns and plugin folders.
- **Coding Agent**: an editor on your real folders with its own chat (Blackbox Code). Every request is carried through as a task until it is done. The **prompt queue** lines up the next tasks, each with the skills and files you attached. The agent runs your builds and tests, finds and renames code, and can package desktop installers.
- Also included: Remote IM bridges (Telegram, Discord, Slack and more), a phone mirror, automations, themes and skins, and 15 interface languages.

Grok models are not the only choice: other providers (Venice, OpenRouter, DeepSeek and more, see **Custom providers** below) can be chosen too. The provider is chosen in Settings, and the model menus of Chats and the Coding Agent list only that provider's models.

Source, releases and issues: https://github.com/BlackboxDesignsOfficial/Blackbox-Build-App

Blackbox Build was built using RongleCat's open-source grok-app as its template: https://github.com/RongleCat/grok-app

## The pipeline, briefly

Around every message to the model, the app does the symbolic work and the model does the rest:

1. **Recall**: memory found by words (with code-aware synonyms) and by meaning (the embedding model): your earlier chats in Chats; rules, lessons, solutions and failures in the Coding Agent, plus your training sets.
2. **Ground and plan** (Coding Agent): the request is linked to the code that does what it asks, and SWI-Prolog plans what to edit, in what order, and what to re-check.
3. **Pack**: only the context the model still needs, never what it already saw.
4. **Verify and learn** (Coding Agent): after each turn every changed file is checked (parse, duplicates, rules, linters, Datalog rules, failed builds or tests). Problems go back to the model, and the outcome is remembered.

The pipeline never picks the model or the reasoning level, and it never limits how much code the model writes.

## Requirements

Blackbox Build is meant to run with its full pipeline: install everything below.

**The app**

- Windows 10 or 11, 64-bit, with the **WebView2 Runtime** (already part of Windows 11 and current Windows 10; otherwise get it from https://developer.microsoft.com/microsoft-edge/webview2/).
- The **Grok Build CLI** (`grok`) 0.2.112 or newer. The setup wizard finds it or installs it for you; `grok update` upgrades it.
- A way to reach a model: sign in with your xAI account (official Grok models), or an API key for a custom provider (see below).

**The pipeline**

- **An embedding model** for recall and grounding by meaning:
  - Ollama: install it from https://ollama.com, then download a model once, for example `ollama pull nomic-embed-text` or `ollama pull qwen3-embedding:0.6b` (light). `qwen3-embedding:latest` (8B) gives stronger results and needs about 6 GB of VRAM. The app starts Ollama itself when it needs it, and it never leaves the model in memory behind it: closing the window to the tray unloads the model, and quitting unloads it and stops the Ollama the app started (an Ollama you run yourself keeps running). LM Studio models are unloaded the same way (LM Studio 0.4 or newer).
  - Or LM Studio (load an embedding model and start its local server), or any OpenAI-compatible `/embeddings` endpoint.
  - Then open **Settings → Account → Embed model**, pick the preset, check the model name and press **Test**. The same model serves Chats, the Coding Agent and, in independent session mode, the CLI's own memory.
- **SWI-Prolog** for the logic planner and the Datalog rules: download the Windows installer from https://www.swi-prolog.org/download/stable. The default install folder (`C:\Program Files\swipl\bin\swipl.exe`) and your `PATH` are found automatically; otherwise set the path in **Settings → Account → Embed model**, where *Logic planner* shows whether it is found.

## Install

1. Run `Blackbox Build_<version>_x64-setup.exe`. The installer is not code-signed, so SmartScreen may warn the first time: choose **More info → Run anyway**.
2. Open Blackbox Build. The setup wizard checks for the Grok Build CLI and can install it. Then sign in with your xAI account, or add a custom provider.
3. Set up the embedding model and SWI-Prolog as described above. **Settings → Account → Embed model** shows the model and the *Logic planner* as ready once both are in place.

**Updates**: the app checks the releases on GitHub once a day, and on demand in **Settings → About → Check for updates**. When a newer version is out, **Download** opens its installer; run it over the current install. Your settings, chats and memory are kept.

## Custom providers

Besides Grok, you can choose other providers: Venice, OpenRouter, OrcaRouter, Requesty, DeepSeek, OpenCode Go, Yun API, Amux, Volcengine Ark, AI98PRO, Zhipu or any OpenAI-compatible relay, added in **Settings → Account → Custom providers** with the request models you want for each (**Fetch models**, then pick). Press **Use** on a provider to choose it (or on Official Grok to go back): only the chosen provider's models appear in the model menus. They need **Settings → General → App → Session data** set to **Independent**: in the default shared mode the app never rewrites the CLI's own `~/.grok` settings. Vision is on automatically for models that can see images.

### Provider setups that are not finished yet

- **Venice**: the preset is in place (`https://api.venice.ai/api/v1`, Chat Completions through the app's local proxy, which turns off Venice's own system prompt and maps reasoning levels to the ones Venice accepts; **Fetch models** lists the Venice models that support tools, with their vision flags). Still open: it has not been verified end to end with a live Venice key in this build; Venice's own extras (web search, image generation, embeddings, characters) are not connected to the app; and Venice's Responses API cannot be used with the Grok Build CLI, so the app always switches Venice channels to Chat Completions.
- **Official tools on custom providers**: X search, web search, image generation and image descriptions for text-only models come from the official xAI side, so they need an xAI sign-in next to the custom provider.
