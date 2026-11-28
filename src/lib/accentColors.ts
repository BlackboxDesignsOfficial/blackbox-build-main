/**
 * Accent colours on top of any skin: presets, a custom picker, or RGB cycling.
 *
 * Sets --user-accent / --user-signal / --user-select (+ a readable text colour)
 * on <html>; blackbox-theme.css maps them onto --accent and the three glow
 * colours, so every lit edge follows. "skin" mode removes the override.
 *
 * RGB mode advances --bb-hue about 15 times a second (smooth, cheap), pauses
 * while the window is hidden, and slows right down for reduced-motion users.
 */

import { useSyncExternalStore } from "react";

export type AccentMode = "skin" | "preset" | "custom" | "rgb";

export type AccentPrefs = {
  mode: AccentMode;
  preset: string;
  primary: string;
  secondary: string;
  /** Seconds per full RGB cycle. */
  speed: number;
};

export type AccentPreset = { id: string; name: string; primary: string; signal: string; select: string };

export const ACCENT_PRESETS: readonly AccentPreset[] = [
  { id: "blackbox", name: "Blackbox", primary: "#ff2a2a", signal: "#00ccff", select: "#b300ff" },
  { id: "synthwave", name: "Synthwave", primary: "#ff2bd6", signal: "#00e5ff", select: "#b967ff" },
  { id: "vapor", name: "Vapor", primary: "#ff71ce", signal: "#01cdfe", select: "#b967ff" },
  { id: "toxic", name: "Toxic", primary: "#39ff14", signal: "#00e5ff", select: "#c6ff00" },
  { id: "matrix", name: "Matrix", primary: "#00ff41", signal: "#39ff14", select: "#00b32c" },
  { id: "acid", name: "Acid", primary: "#d4ff00", signal: "#ff00a0", select: "#00ffd5" },
  { id: "ice", name: "Ice", primary: "#7df9ff", signal: "#4d7cff", select: "#b5f5ff" },
  { id: "deep-ocean", name: "Deep Ocean", primary: "#00b4d8", signal: "#48cae4", select: "#7b2cbf" },
  { id: "ultraviolet", name: "Ultraviolet", primary: "#8a2be2", signal: "#00e5ff", select: "#ff00ff" },
  { id: "blood-moon", name: "Blood Moon", primary: "#ff1744", signal: "#ff9100", select: "#d500f9" },
  { id: "inferno", name: "Inferno", primary: "#ff6a00", signal: "#ffcc00", select: "#ff2a2a" },
  { id: "gold", name: "Gold", primary: "#ffd700", signal: "#ff8c00", select: "#fff4b0" },
  { id: "sakura", name: "Sakura", primary: "#ff8fab", signal: "#ffc2d1", select: "#c77dff" },
  { id: "mono", name: "Mono", primary: "#e6e6e6", signal: "#9aa0a6", select: "#ffffff" },
];

export const ACCENT_STORAGE_KEY = "blackbox-build.accent.v1";
export const DEFAULT_ACCENT: AccentPrefs = {
  mode: "rgb",
  preset: "blackbox",
  primary: "#ff2a2a",
  secondary: "#00ccff",
  speed: 14,
};

type Storage = Pick<globalThis.Storage, "getItem" | "setItem">;

const HEX = /^#[0-9a-f]{6}$/i;
const MODES: readonly AccentMode[] = ["skin", "preset", "custom", "rgb"];

export function parseAccentPrefs(raw: string | null): AccentPrefs {
  if (!raw) return { ...DEFAULT_ACCENT };
  try {
    const v = JSON.parse(raw) as Partial<AccentPrefs>;
    return {
      mode: MODES.includes(v.mode as AccentMode) ? (v.mode as AccentMode) : DEFAULT_ACCENT.mode,
      preset: ACCENT_PRESETS.some((p) => p.id === v.preset) ? (v.preset as string) : DEFAULT_ACCENT.preset,
      primary: typeof v.primary === "string" && HEX.test(v.primary) ? v.primary : DEFAULT_ACCENT.primary,
      secondary: typeof v.secondary === "string" && HEX.test(v.secondary) ? v.secondary : DEFAULT_ACCENT.secondary,
      speed: typeof v.speed === "number" && Number.isFinite(v.speed) ? Math.min(60, Math.max(3, v.speed)) : DEFAULT_ACCENT.speed,
    };
  } catch {
    return { ...DEFAULT_ACCENT };
  }
}

export function loadAccentPrefs(storage: Storage = localStorage): AccentPrefs {
  try {
    return parseAccentPrefs(storage.getItem(ACCENT_STORAGE_KEY));
  } catch {
    return { ...DEFAULT_ACCENT };
  }
}

/* ------------------------------------------------------------------ */
/* Colour maths                                                        */
/* ------------------------------------------------------------------ */

export function hexToHsl(hex: string): [number, number, number] {
  const n = parseInt(hex.slice(1), 16);
  const r = ((n >> 16) & 255) / 255;
  const g = ((n >> 8) & 255) / 255;
  const b = (n & 255) / 255;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l * 100];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = max === r ? (g - b) / d + (g < b ? 6 : 0) : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  h *= 60;
  return [h, s * 100, l * 100];
}

export function hslToHex(h: number, s: number, l: number): string {
  const hh = ((h % 360) + 360) % 360;
  const ss = Math.max(0, Math.min(100, s)) / 100;
  const ll = Math.max(0, Math.min(100, l)) / 100;
  const k = (n: number) => (n + hh / 30) % 12;
  const a = ss * Math.min(ll, 1 - ll);
  const f = (n: number) => ll - a * Math.max(-1, Math.min(k(n) - 3, Math.min(9 - k(n), 1)));
  const to = (x: number) => Math.round(x * 255).toString(16).padStart(2, "0");
  return `#${to(f(0))}${to(f(8))}${to(f(4))}`;
}

/** Dark text on bright accents, white on dark ones (WCAG relative luminance). */
export function readableOn(hex: string): string {
  const n = parseInt(hex.slice(1), 16);
  const lin = (c: number) => {
    const v = c / 255;
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  };
  const L = 0.2126 * lin((n >> 16) & 255) + 0.7152 * lin((n >> 8) & 255) + 0.0722 * lin(n & 255);
  return L > 0.36 ? "#0a0a0a" : "#ffffff";
}

/** The three colours a mode resolves to (RGB mode is driven by CSS from --bb-hue). */
export function resolveAccent(prefs: AccentPrefs): { primary: string; signal: string; select: string } | null {
  if (prefs.mode === "preset") {
    const p = ACCENT_PRESETS.find((x) => x.id === prefs.preset) ?? ACCENT_PRESETS[0]!;
    return { primary: p.primary, signal: p.signal, select: p.select };
  }
  if (prefs.mode === "custom") {
    const [h, s, l] = hexToHsl(prefs.primary);
    return { primary: prefs.primary, signal: prefs.secondary, select: hslToHex(h + 60, Math.max(s, 60), Math.min(Math.max(l, 55), 72)) };
  }
  return null;
}

/* ------------------------------------------------------------------ */
/* Apply                                                               */
/* ------------------------------------------------------------------ */

const PROPS = ["--user-accent", "--user-signal", "--user-select", "--user-accent-fg", "--bb-hue"] as const;
let rgbTimer: ReturnType<typeof setInterval> | null = null;
let hue = 0;

function stopRgb(): void {
  if (rgbTimer !== null) {
    clearInterval(rgbTimer);
    rgbTimer = null;
  }
}

function startRgb(root: HTMLElement, speed: number): void {
  stopRgb();
  const reduce = typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
  const seconds = reduce ? Math.max(speed, 60) : speed;
  const stepMs = 66;
  const step = (360 / seconds) * (stepMs / 1000);
  root.style.setProperty("--bb-hue", hue.toFixed(1));
  rgbTimer = setInterval(() => {
    if (typeof document !== "undefined" && document.hidden) return;
    hue = (hue + step) % 360;
    root.style.setProperty("--bb-hue", hue.toFixed(1));
  }, stepMs);
}

export function applyAccentToDocument(prefs: AccentPrefs, root: HTMLElement = document.documentElement): void {
  if (prefs.mode === "skin") {
    stopRgb();
    delete root.dataset.accentMode;
    for (const p of PROPS) root.style.removeProperty(p);
    return;
  }
  root.dataset.accentMode = prefs.mode;
  if (prefs.mode === "rgb") {
    for (const p of PROPS) if (p !== "--bb-hue") root.style.removeProperty(p);
    startRgb(root, prefs.speed);
    return;
  }
  stopRgb();
  root.style.removeProperty("--bb-hue");
  const c = resolveAccent(prefs);
  if (!c) return;
  root.style.setProperty("--user-accent", c.primary);
  root.style.setProperty("--user-signal", c.signal);
  root.style.setProperty("--user-select", c.select);
  root.style.setProperty("--user-accent-fg", readableOn(c.primary));
}

/* ------------------------------------------------------------------ */
/* Store                                                               */
/* ------------------------------------------------------------------ */

let current: AccentPrefs | null = null;
const listeners = new Set<() => void>();

function snapshot(): AccentPrefs {
  current ??= typeof localStorage === "undefined" ? { ...DEFAULT_ACCENT } : loadAccentPrefs();
  return current;
}

export function saveAccentPrefs(prefs: AccentPrefs, storage: Storage = localStorage): void {
  current = prefs;
  try {
    storage.setItem(ACCENT_STORAGE_KEY, JSON.stringify(prefs));
  } catch {
    /* storage blocked: still applies for this session */
  }
  if (typeof document !== "undefined") applyAccentToDocument(prefs);
  for (const l of listeners) l();
}

function subscribe(l: () => void): () => void {
  listeners.add(l);
  return () => {
    listeners.delete(l);
  };
}

export function useAccentPrefs(): AccentPrefs {
  return useSyncExternalStore(subscribe, snapshot, () => DEFAULT_ACCENT);
}

/** Other windows (theme editor, pet) follow changes made here. */
export function installAccentSync(): void {
  if (typeof window === "undefined") return;
  window.addEventListener("storage", (e) => {
    if (e.key !== ACCENT_STORAGE_KEY) return;
    current = parseAccentPrefs(e.newValue);
    applyAccentToDocument(current);
    for (const l of listeners) l();
  });
}
