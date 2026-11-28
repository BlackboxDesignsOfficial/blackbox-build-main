// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import {
  ACCENT_PRESETS,
  DEFAULT_ACCENT,
  applyAccentToDocument,
  hexToHsl,
  hslToHex,
  parseAccentPrefs,
  readableOn,
  resolveAccent,
} from "./accentColors";

afterEach(() => {
  applyAccentToDocument({ ...DEFAULT_ACCENT, mode: "skin" });
});

describe("accent colours", () => {
  it("parses stored prefs defensively", () => {
    expect(parseAccentPrefs(null)).toEqual(DEFAULT_ACCENT);
    expect(parseAccentPrefs("{not json")).toEqual(DEFAULT_ACCENT);
    const p = parseAccentPrefs(JSON.stringify({ mode: "rgb", preset: "nope", primary: "#12AB34", secondary: "red", speed: 999 }));
    expect(p).toMatchObject({ mode: "rgb", preset: "blackbox", primary: "#12AB34", secondary: DEFAULT_ACCENT.secondary, speed: 60 });
  });

  it("ships more than a dozen matched three-colour presets", () => {
    expect(ACCENT_PRESETS.length).toBeGreaterThanOrEqual(12);
    for (const p of ACCENT_PRESETS) expect([p.primary, p.signal, p.select].every((c) => /^#[0-9a-f]{6}$/i.test(c))).toBe(true);
  });

  it("round-trips HSL and picks readable text", () => {
    const [h, s, l] = hexToHsl("#ff2a2a");
    expect(hslToHex(h, s, l)).toBe("#ff2a2a");
    expect(readableOn("#00ff66")).toBe("#0a0a0a");
    expect(readableOn("#3a0066")).toBe("#ffffff");
  });

  it("resolves presets and custom colours", () => {
    expect(resolveAccent({ ...DEFAULT_ACCENT, mode: "preset", preset: "toxic" })).toEqual({ primary: "#39ff14", signal: "#00e5ff", select: "#c6ff00" });
    const c = resolveAccent({ ...DEFAULT_ACCENT, mode: "custom", primary: "#0066ff", secondary: "#ff9900" });
    expect(c?.primary).toBe("#0066ff");
    expect(c?.signal).toBe("#ff9900");
    expect(c?.select).toMatch(/^#[0-9a-f]{6}$/);
    expect(resolveAccent({ ...DEFAULT_ACCENT, mode: "skin" })).toBeNull();
  });

  it("writes the override onto <html> and removes it for skin mode", () => {
    const root = document.documentElement;
    applyAccentToDocument({ ...DEFAULT_ACCENT, mode: "preset", preset: "vapor" });
    expect(root.dataset.accentMode).toBe("preset");
    expect(root.style.getPropertyValue("--user-accent")).toBe("#ff71ce");
    expect(root.style.getPropertyValue("--user-accent-fg")).toBe("#0a0a0a");
    applyAccentToDocument({ ...DEFAULT_ACCENT, mode: "rgb", speed: 10 });
    expect(root.dataset.accentMode).toBe("rgb");
    expect(root.style.getPropertyValue("--user-accent")).toBe("");
    expect(root.style.getPropertyValue("--bb-hue")).not.toBe("");
    applyAccentToDocument({ ...DEFAULT_ACCENT, mode: "skin" });
    expect(root.dataset.accentMode).toBeUndefined();
    expect(root.style.getPropertyValue("--bb-hue")).toBe("");
  });
});
