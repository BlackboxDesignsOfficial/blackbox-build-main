# Semantic pipeline

How Blackbox Build finds things by **meaning**, and how that result reaches the symbolic side. Three mechanisms, and they are not interchangeable.

1. **Concept expansion** is always on. No model, no network. Stems and a code thesaurus so "deleting the cfg button" reaches `removeConfigBtn`.
2. **Embeddings** (Settings > Account > Embed model) are a required part of the pipeline: an OpenAI-compatible `/embeddings` endpoint. The app is built to run with one; if it is off, slow or failing, recall degrades to BM25 plus the graph so the send still goes out, and the chat says meaning is unavailable. It is **one model for the whole app**: the pipeline in every chat, the Coding Agent, and the Grok Build CLI's own memory (see *One embedding model, every chat*).
3. **Grounding** is the semantic stage of the plan. With an embedding model, the request and each of its parts are linked to the code that does what they ask, whatever words that code uses, and the logic planner reasons over those links as facts. Without one, the plan says it matched by words only.

The neurosymbolic store, the plan, and turn-end verify are in [neurosymbolic-pipeline.md](./neurosymbolic-pipeline.md). Blackbox Code is the only surface that also rewrites the request with these signals: [coding-agent.md](./coding-agent.md).

## Concept expansion (always on)

`src-tauri/src/neuro_semantic.rs`.

A query is split into **concepts**. Each original term keeps its own identity. Its stem and its synonyms are variants of that one concept. Coverage and the `minMatched` gate count concepts, not variants, so saying the same idea three ways is still one match and expansion cannot inflate a weak hit.

Stemmer: conservative English/identifier rules (plurals, `-ing`, `-ed`). Words of 3 letters or fewer, non-letters, and a list of irregulars (`string`, `class`, `status`, `process`, `address`, …) are left alone.

Thesaurus groups (each group is one concept's variants) include:

| Idea | Variants |
|------|----------|
| remove | delete, drop, erase, clear, destroy, unlink |
| add | insert, append, create, push, new |
| fix | repair, bug, broken, fault, defect |
| error | err, exception, panic, failure, fail |
| config | configuration, setting, option, preference, pref, cfg, conf |
| button | btn |
| function | fn, func, method, handler, callback |
| directory | dir, folder |
| color | colour, theme, skin, palette, accent |
| load | read, fetch, get, open |
| save | write, store, persist |

The same expansion is applied on the index side (`neuro_index.rs` stage-1 BM25 and symbol scoring, `neuro_memory.rs` recall). `neuro_locate` uses it too: identifier parts, stems, and these synonyms.

This layer does not embed anything. Ask twice, get the same order.

## BM25 fusion (always on)

`src-tauri/src/neuro_bm25.rs`, ported to `src/lib/neuroBm25.ts` for the attachment planner.

Okapi BM25 with `k1 = 1.2`, `b = 0.75`. Identifiers contribute their whole form **and** their camelCase / snake_case parts, so `getScreenLineCount` meets "screen line".

```
score = BM25 · (1 + 0.6 · coverage) + exactNamePart · 2.5 + pathHit · 0.4
```

Memory search (`neuro_memory.rs`) then multiplies by type weight, tag hits, project membership, and standing. See the memory table in the neurosymbolic page. Ranking never reads the filesystem for a row it already retrieved.

## Embeddings

`src/lib/embeddings.ts`. The HTTP call runs in Rust (`neuro_embed`). A failure returns `null`. Callers treat `null` as "no embeddings".

Two caches keep every text embedded once per model, and both are incremental:

| Cache | Holds | Where | Key |
|--|--|--|--|
| Memory vectors (`neuro_meaning.rs`) | One vector per memory entry | `{data}/embeddings/<model>.bin` (`neuro_vectors`: int8, append-only, file-locked, shared with the Coding Agent's MCP server and with `neuro_search`'s code vectors) | FNV-64 of the entry's text |
| WebView vectors (`embeddings.ts`) | Queries, code snippets for `fuseCodeHits`, Enhance drafts | IndexedDB `blackbox-embeddings` / `v`, plus the 2,000 most recent in memory | `v2|model|two 32-bit hashes|length` (vectors under the older key format are reused and re-filed) |

Each embedding model (base URL + model name) has its own vectors, so switching models never discards anything and switching back costs nothing. A changed entry is a new text, so only it is embedded again. Within one call each distinct text is embedded once, in batches of 32.

| | |
|--|--|
| Setting key | `localStorage["blackbox-build.code-embed"]` |
| Active when | `enabled` and `baseUrl` and `model` are set, and the app is the desktop host |
| Presets | Ollama `http://localhost:11434/v1` / `nomic-embed-text`; LM Studio `http://localhost:1234/v1`; OpenAI `text-embedding-3-small`; custom OpenAI-compatible |
| API key | Stored in that same JSON, and mirrored for the Coding Agent's server through `coding_embed_sync` into the app's secret store (OS keychain when keys live there, else `coding-embed.key`, 0600). Do not commit it, and do not copy it into docs or logs. |
| Cache clear | `clearEmbedCache()` |
| Probe | `testEmbedding` sends one string, `Blackbox Build embedding test`, and returns dimensions and milliseconds |
| Warm | `warmEmbeddings(task)` fires at the start of every packed send so the model is loaded before meaning-recall needs it |

`embeddingsActive()` is the only gate. A custom provider for chat is a different setting and does not turn this on.

The Coding Agent's MCP server cannot read the WebView's storage, so `setEmbedConfig` (debounced) and app start call `coding_embed_sync`: URL and model go to `{data}/coding-embed.json`, the key to the secret store. `neuro_search` reads them there (`neuro_embed::active_config`, `embed_blocking`). See [coding-agent-tools.md](./coding-agent-tools.md).

## Fused recall

`src/lib/fusedRecall.ts`. Three ranked lists, merged by reciprocal-rank fusion (`rrf`, `k = 60` in `embeddings.ts`). Ties keep BM25 order.

### Memory (`fusedRecall`)

Used for the `=== RECALLED BY MEANING ===` block and for prompt enhancement.

1. **BM25** — `neuro_memory_search`, limit 40, `minMatched: 1`, `markUsed: false`. Other projects and training sets are weighted by resemblance (see the memory table in the neurosymbolic page).
2. **Meaning** — `neuro_memory_meaning` (Rust): the query is embedded (and cached), then compared with the vector of **every** memory entry that has one, across this project, other projects and training sets, with the same resemblance weighting; entries under cosine 0.3 are dropped and the best 24 come back. Entries that share no words with the query join the pool this way. The step is capped at 6 seconds; past that it is skipped.
3. **Graph** — the best hit, then other pool entries that share a tag with it.

Recall never embeds memory at send time: only the query. Entries without a vector for the current model are filled in the background (`neuro_memory_prime`, one run at a time, batches of 32, this project's entries first, then the most used, then the newest); until then BM25 still finds them. A meaning search that meets entries without vectors starts that fill by itself.

`packChatPrompt` calls this for a regular chat on every message of at least 2 words (words alone when no embedding model is set up), with `only` set to the Chats memory key so nothing from projects or training sets is recalled; `packAgentPrompt` calls it for the Coding Agent when embeddings are active and the task has at least 3 words. Budget: 8 seconds (`MEANING_TIMEOUT_MS`). Up to 6 fresh entries (content not already in the user text or the preamble), 500 characters each. The delivery ledger key is `neuro:meaning`, so an identical block is not paid for twice.

Kinds here are whatever memory holds (`pattern`, `lesson`, `solution`, `insight`, and the rules/failures the preamble may already have shown). The preamble itself stays `rule` + `failure` only.

`primeMemoryEmbeddings` starts that background fill when the Coding Agent opens, after a successful Test in the Embed model tab, and after a training set is imported or taught (it first writes the setting for the Rust side, `syncEmbedConfigNow`; the import also starts it from Rust). The Embed model tab shows the coverage for the current model (`neuro_memory_vectors_status`: entries with a vector of all entries, whether a fill is running, the last error). The Coding Agent's `neuro_recall` tool adds the same meaning hits after its word matches.

## Grounding the request (the semantic stage)

`src/lib/semanticGrounding.ts` and `neuro_intel::ground` (Rust, command `neuro_ws_ground`). It runs on every coding send without attachments, in parallel with the word search, before the logic planner.

1. **Parts.** `splitRequirements` splits the request into its separate requirements: lines, list items, sentences, and clauses joined by "then", "also" or ", and"; code blocks and fragments under three words are left out, at most five parts. A request that is one requirement has no parts.
2. **Vectors.** The request and its parts are embedded in one call and cached (`neuro_meaning::query_vectors`, the same cache memory recall uses, so the request is embedded once however many stages need it). Every symbol of the workspace has a vector per model in the vector store (`neuro_vectors`): `neuro_workspace_warm` fills missing ones in the background on every coding send (`fill_in_background`, one run per folder), and when no background fill is running, a request that meets symbols without vectors embeds up to 8 of them on the spot, the ones its words found first. Fills send 8 texts per call (memory 8, `neuro_search` 16) and wait while a send is packed: a local server answers one call at a time, so a request's own embedding never waits long behind a fill.
3. **Standing out.** For each text, every embedded symbol's similarity is turned into a z-score against the others. A symbol is grounded when it clears a bar chance does not reach: at least 2 standard deviations, and above what the best of that many unrelated symbols reaches about four times in five (`standout_z`, an extreme-value bound: about 2.9 for 100 symbols, 3.5 for 1,000, 4.1 for 12,000). Fewer than 8 embedded symbols ground nothing. Each grounded symbol carries `strength`: 0.5 at the bar, 1 a standard deviation above it. Up to 6 per text.
4. **Facts.** The logic planner gets `lexical(File, Name)` for what the words matched, `request_part(Id, Text)` for the request (0) and its parts, and `grounds(Id, File, Name, Line, End, Strength)` for each link (see the plan in [neurosymbolic-pipeline.md](./neurosymbolic-pipeline.md)). The candidates themselves are fused by reciprocal rank: words, meaning, and the best candidate's call-graph links; each part's best match stays a candidate even past the top ten.
5. **Status.** The stage is *on*, *off* (no embedding model), *loading* (the model did not answer within 8 s; the next request uses what it finished) or *unavailable* (the server does not answer, or returns an error). The plan's `Meaning:` line says which, and the Coding Agent's chat says it once per session when the stage is off or unavailable.

The built-in planner (`neuro_agents::plan`, used when SWI-Prolog is missing, and by the `neuro_plan` tool) grounds the whole request the same way: meaning targets join the word targets by reciprocal rank, a `By meaning:` line lists them, and a request whose words find nothing still gets a plan when a symbol stands out clearly (strength ≥ 0.75).

`fuseCodeHits` in `fusedRecall.ts` (BM25 + a snippet embedding per hit + graph) is the older, narrower form of this: it only re-ranks what the words found, so the planner no longer uses it.

## Prompt enhancement (Blackbox Code only)

`src/lib/promptEnhance.ts`. Symbolic. No chat-model call. Runs only when all of these hold (`neuroChat.ts` `sendPrompt`):

- the turn is a user send (autopilot continuations skip it),
- Enhance is on (`blackbox-build.code-enhance`, default on),
- embeddings are active,
- the draft is non-empty.

Each addition is gated on the wording, so a message that needs nothing gets nothing. Rendered as `=== REQUEST CONTEXT (added by Blackbox Code from the workspace) ===` and stored on the user bubble as `extra` (the journal still shows the original draft).

| Gate | Added line |
|------|------------|
| Deictic (`this`, `it`, `the selection`, `this file`, …) and a file is open | The absolute path and, when the selection is in that file, the line range. |
| Fix-language and the editor has problems on that file | Up to 6 problems (`line: message`). Advice severity is dropped. |
| Run-language and the last workspace run failed or timed out | Command, exit code, and the last 12 lines of stderr/stdout (900 characters). |
| Task is not `quick` and has ≥ 3 words | One prior `solution` and one prior `failure` from `fusedRecall`. |
| Drawing language (canvas, clothing, vehicles, gems, …) | Up to 4 hits from the `html5-drawing` training set whose tags match the drawing set. |
| Task shape is `build`, `explore`, `targeted`, or `open` | One "Done means: …" line from `classifyTask`. |

## Request debate (Blackbox Code only)

`src/lib/promptDebate.ts`. Runs after enhancement, under the same embeddings gate.

- The Grok Build CLI, headless, one turn, **no tools**, rewrites the request using the enhancement lines as context. It must keep every stated requirement and must not add features.
- The embedding model reviews each draft:
  - **drift** — cosine to the original. Accept threshold `0.80`.
  - **dropped** — a user sentence whose best match in the draft is under `0.70`.
  - **missing** — a context line that matches the original at ≥ `0.55` and the draft at under `0.45`.
- The review is fed back. At most 3 rounds.
- The first accepted draft is sent. Otherwise the best-scoring draft. Otherwise the original wording, unchanged.
- When a rewrite is used, the model also sees `(Original wording: …)`. The bubble records `enhanced: { text, rounds, similarity }`.

Similarity is the only acceptance test the embedding model performs. It does not judge style.

## One embedding model, every chat

The pipeline drives every place a main AI model is used, each surface with what applies to it. Settings → Account → **Embed model** (formerly *Coding Embed*) is the only embedding setting: the main chat's own panel under Settings → General → Agents is gone.

- **Regular chats** (the **Chats** section, formerly *Default workspace*) are for chatting only: project and code work belongs to the Coding Agent. The sidebar has no project tree, no space switcher and no *Import from Grok Build*; the composer has no project / folder / worktree chip; new chats always start in Chats; every older chat is listed under Chats too. `buildPackedAgentPrompt` waits for the embedding model (`ensureEmbedModel`, at most 45 s; background fills pause meanwhile) and calls `packChatPrompt`: the Chats memory (`chatScope()`, the general workspace) recalled by words and meaning into `=== MEMORY (from your earlier chats …) ===`, then the chat protocol (`chatProtocolSection`: `=== CHAT …` once per session, then `[chat: …]`). No plan, context pack, tool help, workspace blocks or verify. Attachments stay as `@path` for the model itself (images reach its own vision as they are; text files are read by the CLI). The CLI of every regular chat also gets `neuro_pipeline::CHAT_RULES` through `--rules` (`connect.rs`; the prewarm process carries them, so the Coding Agent, automations and worktree sessions cold-spawn with their own rules). The main chat shows no context meter: memory lives in the pipeline, not in one conversation's context.
- **Chat settings** (a chat's context-menu submenu, formerly *Session settings*) all work with the chat pipeline (`chatSettings.ts`): the **note** goes to the model as this chat's context (passwords, keys and tokens hidden by `redactNoteSecrets`); the chat's own **rules** follow `CHAT_RULES` in `--rules` under a header saying they win; a **system prompt override** decides who the model is (the chat rules defer to it); **max agent turns** becomes the per-message step budget; **plugin folders** are named as there to use (the chat rules allow tools, plugins and skills, only not exploring the folder or running shell commands unprompted). `packChatPrompt` sends `=== THIS CHAT'S SETTINGS ===` once, again when anything changes, and once more when everything is cleared (ledger key `neuro:chat-settings`); `chatSettingsFor` reads them fresh on every send. Prompts packed in Rust get the same block without the note (`chat_settings_block`).
- **Cross-chat memory**: when a regular chat's turn ends, `neuroFinishTurn` sends the exchange (the user message and the answer after it) to `neuro_chat_remember`; `neuro_pipeline::remember_exchange` keeps one `insight` sentence (prose gist, code blocks dropped; greetings, slash commands and trivial answers are skipped) in the Chats memory and fills its vector in the background. Coding Agent sessions are excluded (`noteCodingSession`): they teach memory through verify and markers.
- **Everything else that prompts the main model** (automations, the session API, voice, the phone mirror, Remote IM's headless `grok -p`) goes through `neuro_pipeline::pack` in Rust inside `SessionManager::send_message` / `grok_agent::run_turn`, within 12 s (`PACK_BUDGET`): a regular chat (`chat_session`: not scheduled, not a worktree session) gets the Chats memory and `CHAT_LINE`, never a plan; other sessions get memory for their folder, a plan when the folder has code, and the memory line. Prompts the front end already packed (its markers) and slash commands pass through untouched. Remote IM turns are kept as cross-chat memory too.
- **The CLI's own memory**: `coding_embed_sync` writes the same model into the agent home's `[memory.embedding]` (independent session mode only; shared mode never rewrites `~/.grok`) and soft-respawns the CLI when it changed.

## What reaches which chat

| Signal | Main composer | Blackbox Code |
|--------|---------------|---------------|
| Concept expansion inside BM25 memory and the code index | yes | yes |
| `=== MEMORY ===` (this folder's chats and what the pipeline learned), every message | yes | no (its own recall) |
| Cross-chat memory of finished exchanges | yes | no (verify and markers) |
| `=== RECALLED BY MEANING ===` when the Embed model is on | yes, as the MEMORY block | yes |
| Grounding (request and parts → code) inside the plan | yes, when the no-attachment planner runs | yes |
| REQUEST CONTEXT enhancement | no | yes, user sends only |
| Rewrite + embedding review | no | yes, user sends only |
| Drawing-pack lines forced into the request | no | yes, when the draft is about drawing |
| `neuro_search` (words + call graph + symbol embeddings, RRF) | no | yes, a tool the agent calls |

## Time limits, warm-up and keep-alive

The model is loaded before the pipeline needs it. When the Coding Agent opens, `ensureEmbedModel` (command `coding_embed_ready`) starts a local Ollama if it is down and sends one tiny request, which loads the model; while the Coding Agent stays open it repeats that every ten minutes, so the model never unloads. Each Coding Agent send waits for the model (at most 90 s, in parallel with opening the CLI session) before its request is packed, with a note in the chat when that takes more than a moment; an answer in the last minute counts as ready, so a warm model costs nothing. While a send is packed (`coding_embed_priority`, at most 30 s), the background fills of memory and code vectors hold their next batch (`yield_to_sends`), so the send's own embeddings never queue behind them. After that the timeouts are safety nets: `fusedRecall` bounds its semantic step to 6 s and grounding to 8 s (the embedding keeps running and fills the cache, so the next request uses it); the whole plan has 12 s (`WORKSPACE_PLAN_TIMEOUT_MS`), the *Recalled by meaning* block in `contextPackSend` waits at most `MEANING_TIMEOUT_MS` (8 s), and the query embedding inside `neuro_memory_meaning` has its own 10 s limit. `warmEmbeddings(task)` starts loading the model as soon as a pack is being built, `primeMemoryEmbeddings()` fills memory's missing vectors and `neuro_workspace_warm` the code's, both in the background.

When the base URL is a local Ollama (`http://localhost:11434`, `127.0.0.1` or `::1`) and nothing answers there, the app starts `ollama serve` itself, hidden (`neuro_embed::ensure_server`, from the app process only, not the Coding Agent's MCP server): from `PATH` or Ollama's install folder, then waits up to 12 s. A failed start is not retried for a minute. The app keeps the child and stops it (with its model runners, `taskkill /T` on Windows, SIGTERM on Unix) when it quits; an Ollama that was already running keeps running. Settings → Account → Embed model shows whether the server answers (`coding_embed_reachable`).

For a base URL on Ollama's port (`:11434`), `neuro_embed.rs` calls Ollama's native `/api/embed` with `keep_alive: "30m"`, so the model stays in VRAM between messages instead of unloading after five idle minutes (`"1m"` while the app sits hidden in the tray); it falls back to the OpenAI-compatible `/embeddings` route.

Nothing stays in memory once the app is closed (`neuro_embed::set_background` / `release_on_exit`). Closing the window to the tray unloads the Embed model at once and skips the Coding Agent's ten-minute keep-warm (`keepEmbedModelWarm` → `coding_embed_ready` with `keepWarm`); background work there reloads it on demand and lets it go a minute after its last use. The Coding Agent's MCP server, a process of its own, learns about the tray from the `embed-background` marker in the data folder. Quitting unloads the model and stops the `ollama serve` the app started. The unload only goes to a server on this computer: Ollama gets `/api/generate` with `keep_alive: 0` and no prompt (what `ollama stop` sends; it never loads a model that is not loaded), LM Studio 0.4+ gets `POST /api/v1/models/unload` for each loaded instance of the model from `GET /api/v1/models`, and other servers have no unload. `embedActivity()` records calls, texts embedded, cache hits, the last batch time and the last error for the Embed model tab, and a successful Test switches embeddings on.

## Do not

- Treat concept expansion as a substitute for embeddings, or the reverse. Expansion is exact and closed. Embeddings recover entries that share no tokens, and they can be slow or absent.
- Block a send on the embedding endpoint. Both call sites are timed (`withTimeout` / `within`) and catch failures.
- Mark memory `uses` from the meaning-recall search. That call passes `markUsed: false`. The preamble's `rule`/`failure` search is the one that may mark use.
- Put the API key for the Embed model into source, a training set, or this wiki.
- Raise `minMatched` on the fused pool search. It is `1` on purpose so near-misses can still be re-ranked by cosine. The preamble's own search stays at `minMatched: 2`.

## Source map

- Concepts: `src-tauri/src/neuro_semantic.rs` (consumed by `neuro_memory.rs`, `neuro_index.rs`)
- BM25: `src-tauri/src/neuro_bm25.rs`, `src/lib/neuroBm25.ts`
- Embeddings: `src/lib/embeddings.ts`, `src-tauri/src/neuro_embed.rs`
- Fusion: `src/lib/fusedRecall.ts`
- Memory by meaning, the incremental vector fill and its status: `src-tauri/src/neuro_meaning.rs` (ranking `rank_meaning` in `neuro_memory.rs`)
- Project resemblance: `src-tauri/src/neuro_profile.rs`
- Pack insertion: `src/lib/contextPackSend.ts` (`meaning` section, `surface`, `chatScope`)
- Chat memory protocol: `chatProtocolSection` in `src/lib/neuroProtocol.ts`; cross-chat memory: `lastExchange` / `neuroFinishTurn` in `src/lib/neuroTurn.ts`, `src-tauri/src/neuro_pipeline.rs` (`remember_exchange`, `neuro_chat_remember`)
- Prompts packed in Rust (automations, session API, voice, mirror, Remote IM): `src-tauri/src/neuro_pipeline.rs` (`pack`, `pack_async`), called from `session_manager/turn.rs` and `remote_im/grok_agent.rs`
- Enhancement and debate: `src/lib/promptEnhance.ts`, `src/lib/promptDebate.ts`
- Coding Agent gate: `sendPrompt` in `src/lib/neuroChat.ts`
- Code search by meaning for the agent: `src-tauri/src/neuro_intel.rs` (`search`), vectors `src-tauri/src/neuro_vectors.rs`
- Grounding: `src/lib/semanticGrounding.ts`, `src-tauri/src/neuro_intel.rs` (`ground`, `rank_grounded`, `standout_z`, `fill_in_background`), facts and rules in `src/lib/prologPlanner.ts` and `src/lib/prolog/plan.pl`
- Starting a local Ollama: `ensure_server` in `src-tauri/src/neuro_embed.rs`
