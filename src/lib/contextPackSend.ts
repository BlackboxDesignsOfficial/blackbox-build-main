/**
 * Attach the neurosymbolic preamble and a budgeted context pack to the agent prompt.
 * The journal keeps the user's text. Only the model sees what is added here.
 *
 *   user text
 *   === NEUROSYMBOLIC ===   verify note, recalled rules/failures, marker help (once each)
 *   === CONTEXT PACK ===    skeleton + ranked symbol bodies for attached text files
 */

import { fsReadAbsolute } from "@/lib/api";
import { buildAgentPrompt, isMediaPath, type Attachment } from "@/lib/attachments";
import {
  claimDraftLedger,
  CONTEXT_PACK_MARK,
  ledgerFor,
  renderContextPack,
  stripPackedAttachmentRefs,
  type DeliveryLedger,
  type PackFile,
} from "@/lib/contextPack";
import { buildNeuroPreamble, NEURO_MARK, type NeuroRecallDeps } from "@/lib/neuroRecall";
import { runMicroAgents, type MicroAgentDeps } from "@/lib/neuroAgents";
import { neuroWorkspacePlan, neuroWorkspaceWarm } from "@/lib/api/neuroMemory";
import { getNeuroWorkspace, joinPath, tabPath } from "@/lib/neuroWorkspaceStore";
import { chatProtocolSection, protocolSection } from "@/lib/neuroProtocol";
import { generalWorkspacePath } from "@/lib/api/project";
import { prologPlan } from "@/lib/prologPlanner";
import { planConfidenceOf } from "@/lib/planConfidence";
import { embedPriority, embeddingsActive, ensureEmbedModel, warmEmbeddings } from "@/lib/embeddings";
import { fusedRecall } from "@/lib/fusedRecall";
import { CHAT_SETTINGS_CLEARED, chatSettingsFor, chatSettingsSection, type ChatSettings } from "@/lib/chatSettings";
import {
  claimDraftNeuroState,
  neuroNoteTurnStart,
  projectForSession,
  rememberSessionProject,
} from "@/lib/neuroTurn";

const MAX_FILES = 8;
/** The workspace plan never holds a send longer than this (first index build runs on). */
/** The logic planner (SWI-Prolog + recall + call graph) needs a few seconds; it falls back to the built-in planner past this. */
const WORKSPACE_PLAN_TIMEOUT_MS = 12000;
/** Recall by meaning (embedding model) gets longer than the plan; fusedRecall bounds its own semantic step. */
const MEANING_TIMEOUT_MS = 8000;

function withTimeout<T>(work: Promise<T>, ms: number): Promise<T | null> {
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve(null), ms);
    work.then(
      (value) => {
        clearTimeout(timer);
        resolve(value);
      },
      () => {
        clearTimeout(timer);
        resolve(null);
      },
    );
  });
}

const WS_MAX_LINES = 80;

function fenceLang(path: string): string {
  const ext = path.split(".").pop()?.toLowerCase() ?? "";
  const map: Record<string, string> = { ts: "ts", tsx: "tsx", js: "js", jsx: "jsx", rs: "rust", py: "python", css: "css", json: "json", lua: "lua", html: "html", md: "md" };
  return map[ext] ?? "";
}

/**
 * What the user has open in the Neurosymbolic Workspace beside the chat:
 * active file, other tabs, and the selected lines. Re-sent only when it changes.
 */
export function workspaceSection(ledger: DeliveryLedger, force?: boolean): string | null {
  const s = getNeuroWorkspace();
  const active = s.tabs[s.active];
  if (!active && !s.selection && s.dirty.length === 0) return null;
  const lines = ["=== WORKSPACE (open in the Neurosymbolic Workspace beside this chat) ==="];
  if (active) lines.push(`Active file: ${tabPath(active)}`);
  const others = s.tabs.filter((_, i) => i !== s.active).map(tabPath);
  if (others.length) {
    lines.push(`Also open: ${others.slice(0, 8).join(", ")}${others.length > 8 ? ` (+${others.length - 8})` : ""}`);
  }
  const sel = s.selection;
  if (sel && sel.text.trim()) {
    const body = sel.text.split("\n").slice(0, WS_MAX_LINES).join("\n");
    lines.push(`Selected ${joinPath(sel.root, sel.rel)}:${sel.start}-${sel.end}:`, "```" + fenceLang(sel.rel), body, "```");
  }
  if (s.dirty.length) {
    lines.push(
      `Unsaved edits in the editor (newer than the file on disk; ask before editing these): ${s.dirty.slice(0, 8).join(", ")}`,
    );
  }
  lines.push('Paths are absolute. "this file" and "the selection" in the user\'s message refer to the above.');
  const text = lines.join("\n");
  if (!force && ledger.status("neuro:ws", 0, 0, text) === "held") return null;
  ledger.record("neuro:ws", 0, 0, text);
  return text;
}

/**
 * Capability routing (CAPABILITY.md): what the active file deserves, stated
 * once per file type per session, so the model uses the checks and runners
 * behind this file instead of reasoning around them.
 */
const TOOLING: Array<{ id: string; test: RegExp; lines: string[] }> = [
  {
    id: "html",
    test: /\.(html?|xhtml)$/i,
    lines: [
      "HTML: when your turn ends the app lints the markup (document structure, every tag closed in order, duplicate ids, img alt, form names, inline <script> parse, CSS braces) and applies the html5-css3 pack's rules; errors come back in VERIFY.",
      "The user watches a live preview of this page in the workspace while you edit it.",
      "Order: write the markup, end the turn (lint runs), fix what VERIFY reports.",
    ],
  },
  { id: "css", test: /\.(css|scss|less)$/i, lines: ["CSS: braces, comments and the pack's CSS rules are checked when your turn ends; errors come back in VERIFY."] },
  {
    id: "ts",
    test: /\.(ts|tsx|mts|cts)$/i,
    lines: ["TypeScript: neuro_check {path, code} runs the project's own tsserver on proposed code before you write it; use it for type-heavy edits instead of a full build."],
  },
  {
    id: "js",
    test: /\.(m?js|cjs|jsx)$/i,
    lines: ["JavaScript: parse-checked when your turn ends. The user can run this file from the workspace (node); run it yourself with node <file> when behaviour matters."],
  },
  { id: "py", test: /\.pyw?$/i, lines: ["Python: test it with py <file> (Windows launcher); the user can run it from the workspace."] },
  { id: "rs", test: /\.rs$/i, lines: ["Rust: cargo check is the type check (neuro_task runs it and returns file:line errors); the app's verify only covers brackets and strings."] },
  { id: "lua", test: /\.(lua|luau)$/i, lines: ["Lua: run with lua <file>; brackets and strings are checked when your turn ends."] },
];

export function toolingSection(ledger: DeliveryLedger, force?: boolean): string | null {
  const s = getNeuroWorkspace();
  const active = s.tabs[s.active];
  if (!active) return null;
  const domain = TOOLING.find((d) => d.test.test(active.rel));
  if (!domain) return null;
  const body = domain.lines.map((l) => `• ${l}`).join("\n");
  const key = `neuro:tooling:${domain.id}`;
  if (!force && ledger.status(key, 0, 0, body) === "held") return null;
  ledger.record(key, 0, 0, body);
  return `=== TOOLING FOR THIS FILE (${active.rel.split("/").pop()}) ===\n${body}`;
}

export type WorkspaceDeps = {
  plan?: (project: string, task: string) => Promise<string | null>;
  warm?: (project: string) => Promise<number>;
};

export type PackRead = { text: string | null; truncated?: boolean };

function taskFromPrompt(agentText: string): string {
  return agentText
    .split("\n")
    .filter((line) => {
      const trimmed = line.trim();
      if (/^@[A-Za-z]:[\\/]/.test(trimmed)) return false;
      if (/^@\//.test(trimmed)) return false;
      return true;
    })
    .join("\n")
    .trim();
}

let generalScope: Promise<string | null> | null = null;

/**
 * Where a regular chat's memory lives: the Chats folder (the general workspace),
 * shared by every chat, so what one chat established the others recall.
 */
export function chatScope(): Promise<string | null> {
  generalScope ??= generalWorkspacePath()
    .then((g) => g?.trim() || null)
    .catch(() => {
      generalScope = null;
      return null;
    });
  return generalScope;
}

/** A regular chat's send waits at most this long for the embedding model to load. */
const CHAT_EMBED_READY_MS = 45_000;

/**
 * A regular chat's send: user text plus `@path` refs, then the chat side of the
 * pipeline (memory across the user's chats and the chat protocol). Chats are for
 * talking, so nothing about workspaces, projects or code is added. Attachments
 * stay as `@path` for the model itself: images reach its own vision as they are.
 * `agentTextOverride` skips the `@path` build (continue-turn) but still packs.
 * `projectPath` is accepted for older callers; chat memory always lives in Chats.
 */
export async function buildPackedAgentPrompt(
  userText: string,
  attachments: readonly Attachment[],
  sessionId?: string | null,
  force?: boolean,
  agentTextOverride?: string,
  _projectPath?: string | null,
): Promise<string> {
  const agentText = agentTextOverride?.trim()
    ? agentTextOverride
    : buildAgentPrompt(userText, attachments);
  const active = embeddingsActive();
  const [, scope, settings] = await Promise.all([
    // Recall by meaning needs the embedding model: a cold one is loaded first.
    active ? ensureEmbedModel(CHAT_EMBED_READY_MS) : null,
    chatScope(),
    // The chat's Chat settings (note, rules, system prompt, max turns, plugins).
    chatSettingsFor(sessionId).catch(() => null),
  ]);
  // Background embedding pauses while this send is packed.
  if (active) embedPriority(30_000);
  return packChatPrompt({ agentText, sessionId, force, scope, settings }).finally(() => {
    if (active) embedPriority(0);
  });
}

/** The memory key of a folder (its last path component), as Rust stores it. */
function memoryKey(path: string): string {
  return path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? path;
}

/**
 * The chat side of the pipeline: what earlier chats established (recalled by
 * words and by meaning from the Chats memory only, never projects or training
 * sets), the chat's Chat settings (sent again only when they change) and the
 * chat protocol. No plan, context pack, tool help or verify.
 */
export async function packChatPrompt(input: {
  agentText: string;
  sessionId?: string | null;
  force?: boolean;
  /** The Chats folder; null outside the desktop app (no memory then). */
  scope: string | null;
  /** The chat's Chat settings; null for a new chat or outside the app. */
  settings?: ChatSettings | null;
  recall?: typeof fusedRecall;
}): Promise<string> {
  const agentText = input.agentText ?? "";
  neuroNoteTurnStart(input.sessionId);
  if (!agentText.trim() || agentText.includes(CONTEXT_PACK_MARK) || agentText.includes(NEURO_MARK)) return agentText;
  const sessionId = input.sessionId?.trim() || "";
  if (sessionId) {
    claimDraftLedger(sessionId);
    claimDraftNeuroState(sessionId);
  }
  rememberSessionProject(sessionId, input.scope);
  const ledger = ledgerFor(sessionId || "__draft__");
  const task = taskFromPrompt(agentText);
  warmEmbeddings(task);
  let memory: string | null = null;
  const scope = input.scope?.trim();
  if (scope && task.split(/\s+/).filter(Boolean).length >= 2) {
    try {
      const only = memoryKey(scope);
      const recalled = (await withTimeout((input.recall ?? fusedRecall)(task, scope, 12, { only }), MEANING_TIMEOUT_MS)) ?? [];
      const fresh = recalled.filter((e) => !agentText.includes(e.content.slice(0, 60))).slice(0, 6);
      if (fresh.length) {
        memory = `=== MEMORY (from your earlier chats: words and meaning) ===\n${fresh.map((e) => `• [${e.type}] ${e.content.replace(/\s+/g, " ").slice(0, 500)}`).join("\n")}`;
      }
    } catch {
      memory = null;
    }
  }
  if (memory && !input.force && ledger.status("neuro:chat-memory", 0, 0, memory) === "held") memory = null;
  if (memory) ledger.record("neuro:chat-memory", 0, 0, memory);
  let settings = chatSettingsSection(input.settings);
  // Settings removed after some were sent: say so once, so the old ones stop applying.
  if (!settings && input.settings && ledger.status("neuro:chat-settings", 0, 0, CHAT_SETTINGS_CLEARED) === "changed") {
    settings = CHAT_SETTINGS_CLEARED;
  }
  if (settings && !input.force && ledger.status("neuro:chat-settings", 0, 0, settings) === "held") settings = null;
  if (settings) ledger.record("neuro:chat-settings", 0, 0, settings);
  return [agentText, memory, settings, chatProtocolSection(ledger, input.force)]
    .filter((part): part is string => !!part?.trim())
    .join("\n\n");
}

/**
 * Read text attachments and append a skeleton plus the symbol bodies that
 * match the user's task. Directories, images, and video stay as `@path`.
 * A read failure leaves that path unpacked so the send still goes out.
 * Memory and verify failures never block a send either.
 */
export async function packAgentPrompt(input: {
  agentText: string;
  attachments: readonly Attachment[];
  sessionId?: string | null;
  /** True when the previous turn was rewound and the pack is no longer in context. */
  force?: boolean;
  projectPath?: string | null;
  readText?: (path: string) => Promise<PackRead | null>;
  neuro?: NeuroRecallDeps;
  agents?: MicroAgentDeps;
  workspace?: WorkspaceDeps;
  /** Only the Neurosymbolic Workspace's own chat sends what is open there. */
  includeWorkspace?: boolean;
  /** The working folder is empty: the turn should start creating files. */
  greenfield?: boolean;
  /** Context used by this session (0–100), shown to the model. */
  contextPct?: number | null;
  /** Blackbox Code autopilot: ask for the NEURO-DONE / NEURO-NEXT status line. */
  autopilot?: boolean;
  /** Only `coding` (the Coding Agent) packs here; regular chats use `packChatPrompt`. */
  surface?: "coding";
}): Promise<string> {
  const agentText = input.agentText ?? "";
  // Build / test runs from now on belong to this turn (turn-end VERIFY).
  neuroNoteTurnStart(input.sessionId);
  if (!agentText.trim() || agentText.includes(CONTEXT_PACK_MARK) || agentText.includes(NEURO_MARK)) {
    return agentText;
  }

  const sessionId = input.sessionId?.trim() || "";
  if (sessionId) {
    claimDraftLedger(sessionId);
    claimDraftNeuroState(sessionId);
  }
  rememberSessionProject(sessionId, input.projectPath);
  const project = input.projectPath?.trim() || projectForSession(sessionId);
  if (project) {
    // Keep the workspace index warm so the always-on plan answers inside its budget.
    const warm = input.workspace?.warm ?? neuroWorkspaceWarm;
    void warm(project).catch(() => 0);
  }
  const ledger = ledgerFor(sessionId || "__draft__");
  const task = taskFromPrompt(agentText);

  const files = input.attachments.filter(
    (item) => item.path && !item.isDir && !isMediaPath(item.path),
  );

  let preamble: string | null = null;
  try {
    preamble = await buildNeuroPreamble(
      {
        task,
        paths: files.map((file) => file.path),
        sessionId,
        project,
        ledger,
        force: input.force,
      },
      input.neuro,
    );
  } catch {
    preamble = null;
  }

  // Start loading the embedding model now, while the rest of the pack is built.
  warmEmbeddings(task);
  const read = input.readText ?? defaultRead;
  const loaded: PackFile[] = [];
  for (const file of files.slice(0, MAX_FILES)) {
    try {
      const result = await read(file.path);
      if (!result?.text) continue;
      loaded.push({
        path: file.path,
        name: file.name || file.path,
        text: result.text,
        truncated: result.truncated,
      });
    } catch {
      /* host read failed — the @path is still on the prompt */
    }
  }

  const pack = loaded.length
    ? renderContextPack({ task, files: loaded, ledger, force: input.force })
    : null;

  // Propose → critique, always on for coding sends: over the attached files when
  // there are any (TS agents, verify-aware), otherwise over the whole workspace
  // index (Rust agents). An identical plan already in the conversation is not re-sent.
  let plan: string | null = null;
  try {
    if (loaded.length) {
      plan = await runMicroAgents({ task, files: loaded, sessionId, project }, input.agents);
    } else if (project && task.split(/\s+/).filter(Boolean).length >= 3) {
      const open = getNeuroWorkspace();
      const focused = input.includeWorkspace ? open.tabs[open.active]?.rel : undefined;
      const ask =
        input.workspace?.plan ??
        (async (root: string, text: string) =>
          (await prologPlan(root, text).catch(() => null)) ??
          neuroWorkspacePlan({ project: root, task: text, paths: focused ? [focused] : undefined }));
      plan = await withTimeout(ask(project, task), WORKSPACE_PLAN_TIMEOUT_MS);
    }
  } catch {
    plan = null;
  }
  if (plan && !input.force && ledger.status("neuro:plan", 0, 0, plan) === "held") plan = null;
  if (plan) ledger.record("neuro:plan", 0, 0, plan);
  // An empty folder's first step stays lean: no recalled rulebook to plan against
  // (it returns as soon as the folder has files).
  if (input.greenfield) preamble = null;
  // Recall by meaning (Settings > Account > Embed model): what the embedding model finds
  // beyond the BM25 preamble reaches the CLI too.
  let meaning: string | null = null;
  if (project && !input.greenfield && embeddingsActive() && task.split(/\s+/).filter(Boolean).length >= 3) {
    try {
      const recalled = (await withTimeout(fusedRecall(task, project, 8), MEANING_TIMEOUT_MS)) ?? [];
      const already = `${agentText}\n${preamble ?? ""}`;
      const fresh = recalled.filter((e) => !already.includes(e.content.slice(0, 60))).slice(0, 6);
      if (fresh.length) {
        meaning = `=== RECALLED BY MEANING (embedding model) ===\n${fresh.map((e) => `• [${e.type}] ${e.content.replace(/\s+/g, " ").slice(0, 500)}`).join("\n")}`;
      }
    } catch {
      meaning = null;
    }
  }
  if (meaning && !input.force && ledger.status("neuro:meaning", 0, 0, meaning) === "held") meaning = null;
  if (meaning) ledger.record("neuro:meaning", 0, 0, meaning);
  const workspace = input.includeWorkspace ? workspaceSection(ledger, input.force) : null;
  const tooling = input.includeWorkspace ? toolingSection(ledger, input.force) : null;
  // Coding sends (a project, or any neurosymbolic block) tell the CLI what the
  // symbolic side already did and how much thinking this turn needs.
  const coding = !!(project || pack || plan || preamble || workspace || meaning);
  // Targets are only "known" when files were packed, or a plan names file:line spots
  // and does not call itself a mere hint (its Confidence line).
  const planConfidence = planConfidenceOf(plan);
  const targetsKnown = !!pack || (!!plan && /[\w./\\-]+\.[A-Za-z]{1,5}:\d+/.test(plan) && planConfidence !== "low");
  const protocol = coding
    ? protocolSection(ledger, {
        task,
        targetsKnown,
        greenfield: input.greenfield,
        contextPct: input.contextPct,
        autopilot: input.autopilot,
        planConfidence,
        force: input.force,
      })
    : null;
  if (!pack && !preamble && !meaning && !plan && !workspace && !tooling && !protocol) return agentText;

  const body = pack
    ? stripPackedAttachmentRefs(
        agentText,
        loaded.map((file) => file.path),
      )
    : agentText;
  const sections = [body, preamble, meaning, workspace, tooling, plan, pack, protocol].filter((part): part is string => !!part?.trim());
  const packed = sections.join("\n\n");
  const left = files.length - loaded.length;
  if (!pack || left <= 0) return packed;
  return `${packed}\n\n${left} attached text file(s) stayed as @path (unread or past the 8-file pack cap).`;
}

async function defaultRead(path: string): Promise<PackRead | null> {
  const result = await fsReadAbsolute(path);
  if (result.error || result.text == null) return null;
  return { text: result.text, truncated: result.truncated };
}
