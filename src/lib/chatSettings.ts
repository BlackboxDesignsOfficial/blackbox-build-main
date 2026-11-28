/**
 * A regular chat's Chat settings (the chat's context-menu submenu) as the
 * pipeline sees them: the note, the chat's own rules and system prompt, its
 * max agent turns and its plugin folders. `packChatPrompt` turns them into one
 * block for the model, sent again only when something changed, so the chat
 * pipeline works with every setting instead of around it:
 *
 *   note           what the user wrote about this chat (secrets hidden)
 *   rules          already in the CLI's instructions (`--rules`, after the
 *                  app's chat rules); they win where they differ
 *   system prompt  already the CLI's system prompt; it defines who the model
 *                  is in this chat, the app's chat notes only describe the app
 *   max turns      the tool-step budget per message
 *   plugin folders their skills and commands are there to use
 */

import { sessionsList } from "@/lib/api/session";
import { isTauri } from "@/lib/api/host";
import { getNote } from "@/lib/sessionNotes";
import { redact } from "@/lib/redact";

export type ChatSettings = {
  /** The chat's note, secrets hidden; null when there is none. */
  note: string | null;
  /** The chat has its own rules (`--rules`). */
  rules: boolean;
  /** The chat has its own system prompt (`--system-prompt-override`). */
  systemPrompt: boolean;
  /** Max agent turns per message for this chat; null inherits the global setting. */
  maxTurns: number | null;
  /** Plugin folders loaded for this chat only. */
  plugins: number;
};

export const CHAT_SETTINGS_HEADER = "=== THIS CHAT'S SETTINGS (Chat settings, set by the user) ===";
/** Sent once when every setting was removed after some had been sent. */
export const CHAT_SETTINGS_CLEARED = `${CHAT_SETTINGS_HEADER}\n• Nothing is set any more: earlier settings for this chat no longer apply.`;
/** The note is context, not a document: it reaches the model clipped to this. */
const NOTE_MAX_CHARS = 1200;

const KEY_VALUE_SECRET =
  /\b(password|passwd|pwd|passcode|pin|secret|token|api[ _-]?key|access[ _-]?key|private[ _-]?key|client[ _-]?secret)(\s*[:=]\s*)("[^"]*"|'[^']*'|[^\s,;]+)/gi;
/** Long unbroken runs of letters and digits (API keys, tokens, hashes); plain long words stay. */
const LONG_KEY = /\b[A-Za-z0-9_-]{32,}\b/g;

/** The note as the model may see it: passwords, keys and tokens replaced. */
export function redactNoteSecrets(text: string): string {
  return redact(text)
    .replace(KEY_VALUE_SECRET, (_m, name: string, sep: string) => `${name}${sep}[hidden]`)
    .replace(LONG_KEY, (m) => (/\d/.test(m) && /[A-Za-z]/.test(m) ? "[hidden]" : m));
}

/** One block with what the chat's settings mean for this conversation; null when nothing is set. */
export function chatSettingsSection(s: ChatSettings | null | undefined): string | null {
  if (!s) return null;
  const lines: string[] = [];
  const note = s.note?.trim();
  if (note) {
    const clipped = note.length > NOTE_MAX_CHARS ? `${note.slice(0, NOTE_MAX_CHARS - 1)}…` : note;
    lines.push(`• Note from the user about this chat: ${clipped.replace(/\s*\n\s*/g, " / ")}`);
  }
  if (s.systemPrompt) {
    lines.push("• This chat has its own system prompt: it decides who you are here; the app's chat notes only describe the app.");
  }
  if (s.rules) {
    lines.push("• This chat has its own rules (in your instructions): follow them; where they differ from the app's chat notes, they win.");
  }
  if (s.maxTurns != null && s.maxTurns > 0) {
    lines.push(`• Tool steps per message in this chat: up to ${s.maxTurns}. Answer within them.`);
  }
  if (s.plugins > 0) {
    lines.push(
      `• ${s.plugins} plugin folder${s.plugins === 1 ? " is" : "s are"} loaded for this chat: use their skills and commands when they help with what the user asks.`,
    );
  }
  return lines.length ? [CHAT_SETTINGS_HEADER, ...lines].join("\n") : null;
}

type SessionSettingsRow = {
  id: string;
  extraRules?: string | null;
  systemPromptOverride?: string | null;
  maxAgentTurns?: number | null;
  pluginDirs?: string[];
};

/** Read fresh on every send, so a setting saved a moment ago already counts. */
async function sessionRow(sessionId: string): Promise<SessionSettingsRow | null> {
  if (!isTauri()) return null;
  const rows = (await sessionsList()) as SessionSettingsRow[];
  return rows.find((r) => r.id === sessionId) ?? null;
}

/** The Chat settings of one chat, or null for a draft (no settings yet) or outside the app. */
export async function chatSettingsFor(sessionId: string | null | undefined): Promise<ChatSettings | null> {
  const id = sessionId?.trim();
  if (!id) return null;
  let row: SessionSettingsRow | null = null;
  try {
    row = await sessionRow(id);
  } catch {
    row = null;
  }
  const note = getNote(id).trim();
  return {
    note: note ? redactNoteSecrets(note) : null,
    rules: !!row?.extraRules?.trim(),
    systemPrompt: !!row?.systemPromptOverride?.trim(),
    maxTurns: row?.maxAgentTurns && row.maxAgentTurns > 0 ? row.maxAgentTurns : null,
    plugins: row?.pluginDirs?.length ?? 0,
  };
}
