import { beforeEach, describe, expect, it } from "vitest";
import { CHAT_SETTINGS_CLEARED, CHAT_SETTINGS_HEADER, chatSettingsSection, redactNoteSecrets, type ChatSettings } from "./chatSettings";
import { resetContextPackLedgers } from "./contextPack";
import { packChatPrompt } from "./contextPackSend";
import { CHAT_PROTOCOL_FULL, CHAT_PROTOCOL_REMINDER } from "./neuroProtocol";
import { resetNeuroTurnState } from "./neuroTurn";

const none: ChatSettings = { note: null, rules: false, systemPrompt: false, maxTurns: null, plugins: 0 };

beforeEach(() => {
  resetNeuroTurnState();
  resetContextPackLedgers();
});

describe("Chat settings in the chat pipeline", () => {
  it("hides passwords, keys and tokens in the note before the model sees it", () => {
    expect(redactNoteSecrets("wifi password: hunter2, api_key=abc123 and token \"x y\"")).toBe(
      "wifi password: [hidden], api_key=[hidden] and token \"x y\"",
    );
    expect(redactNoteSecrets("key sk-ABCDEFGHIJKLMNOP1234 here")).toBe("key [REDACTED] here");
    expect(redactNoteSecrets("id a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8 end")).toBe("id [hidden] end");
    // Long plain words and ordinary text stay.
    expect(redactNoteSecrets("Antidisestablishmentarianismisaverylongword is fine")).toBe(
      "Antidisestablishmentarianismisaverylongword is fine",
    );
  });

  it("says what each setting means for the conversation, and nothing when none is set", () => {
    expect(chatSettingsSection(none)).toBeNull();
    expect(chatSettingsSection(null)).toBeNull();
    const all = chatSettingsSection({ note: "Planning my trip to Lisbon\nbudget 2k", rules: true, systemPrompt: true, maxTurns: 6, plugins: 1 })!;
    expect(all.split("\n")).toEqual([
      CHAT_SETTINGS_HEADER,
      "• Note from the user about this chat: Planning my trip to Lisbon / budget 2k",
      "• This chat has its own system prompt: it decides who you are here; the app's chat notes only describe the app.",
      "• This chat has its own rules (in your instructions): follow them; where they differ from the app's chat notes, they win.",
      "• Tool steps per message in this chat: up to 6. Answer within them.",
      "• 1 plugin folder is loaded for this chat: use their skills and commands when they help with what the user asks.",
    ]);
  });

  it("sends the settings once, again when they change, and says once when they are gone", async () => {
    const recall = async () => [];
    const scope = "C:/data/workspaces/general";
    const withNote = { ...none, note: "Trip to Lisbon" };
    const first = await packChatPrompt({ agentText: "where should I eat", sessionId: "c1", scope, settings: withNote, recall });
    expect(first).toBe(`where should I eat\n\n${chatSettingsSection(withNote)}\n\n${CHAT_PROTOCOL_FULL}`);
    const same = await packChatPrompt({ agentText: "and for lunch?", sessionId: "c1", scope, settings: withNote, recall });
    expect(same).toBe(`and for lunch?\n\n${CHAT_PROTOCOL_REMINDER}`);
    const changed = { ...withNote, note: "Trip to Porto" };
    const next = await packChatPrompt({ agentText: "and dinner?", sessionId: "c1", scope, settings: changed, recall });
    expect(next).toContain("Trip to Porto");
    const cleared = await packChatPrompt({ agentText: "thanks a lot", sessionId: "c1", scope, settings: none, recall });
    expect(cleared).toBe(`thanks a lot\n\n${CHAT_SETTINGS_CLEARED}\n\n${CHAT_PROTOCOL_REMINDER}`);
    const after = await packChatPrompt({ agentText: "one more thing", sessionId: "c1", scope, settings: none, recall });
    expect(after).toBe(`one more thing\n\n${CHAT_PROTOCOL_REMINDER}`);
  });
});
