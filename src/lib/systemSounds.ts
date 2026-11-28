/**
 * System Sound FX: thin client over the Rust player (`system_sound.rs`).
 *
 * Sounds play natively in the host (winmm), so the WebView autoplay policy
 * never blocks them. On/off lives in the host too, so the boot sound already
 * respects it. Outside Tauri (tests, `dev:ui`) everything is a no-op.
 */

import { useEffect, useRef, useSyncExternalStore } from "react";
import { invoke, isTauri } from "@/lib/api/host";

export type SystemSound =
  | "boot"
  | "prompt-send"
  | "settings-open"
  | "settings-exit"
  | "sidebar-select"
  | "sidebar-toggle"
  | "taskbar-close";

const SOUND_NAMES: ReadonlySet<string> = new Set<SystemSound>([
  "boot",
  "prompt-send",
  "settings-open",
  "settings-exit",
  "sidebar-select",
  "sidebar-toggle",
  "taskbar-close",
]);

/** A sidebar click waits this long, so a click that opens Settings plays only Settings. */
const SELECT_DEFER_MS = 90;
let pendingSelect: ReturnType<typeof setTimeout> | null = null;

function cancelPendingSelect(): void {
  if (pendingSelect !== null) {
    clearTimeout(pendingSelect);
    pendingSelect = null;
  }
}

export function playSystemSound(name: SystemSound): void {
  if (name !== "sidebar-select") cancelPendingSelect();
  if (!isTauri() || enabledCache === false) return;
  void invoke<boolean>("system_sound_play", { name }).catch(() => {
    /* sound is decoration; never let it surface an error */
  });
}

export function playSidebarSelectSoon(): void {
  cancelPendingSelect();
  pendingSelect = setTimeout(() => {
    pendingSelect = null;
    playSystemSound("sidebar-select");
  }, SELECT_DEFER_MS);
}

/* ------------------------------------------------------------------ */
/* On / off                                                            */
/* ------------------------------------------------------------------ */

let enabledCache: boolean | null = null;
const listeners = new Set<() => void>();

function emit(): void {
  for (const listener of listeners) listener();
}

async function refreshEnabled(): Promise<void> {
  if (!isTauri()) return;
  try {
    enabledCache = await invoke<boolean>("system_sound_enabled");
    emit();
  } catch {
    /* host unavailable: keep the last known value */
  }
}

export async function setSystemSoundsEnabled(value: boolean): Promise<void> {
  enabledCache = value;
  emit();
  if (!isTauri()) return;
  try {
    enabledCache = await invoke<boolean>("system_sound_set_enabled", { enabled: value });
    emit();
  } catch {
    await refreshEnabled();
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  if (enabledCache === null) void refreshEnabled();
  return () => {
    listeners.delete(listener);
  };
}

/** Live on/off for the top-bar toggle. Defaults to on until the host answers. */
export function useSystemSoundsEnabled(): boolean {
  return useSyncExternalStore(
    subscribe,
    () => enabledCache ?? true,
    () => true,
  );
}

/* ------------------------------------------------------------------ */
/* Wiring                                                              */
/* ------------------------------------------------------------------ */

/** Areas where any click on something selectable plays "SideBar Select". */
const REGIONS =
  "#workbench-sidebar, .sidebar, #workbench-aside, .aside, .app-settings-stage, .settings-page, .cmm, .nw";
const SELECTABLE =
  'button, a[href], [role="button"], [role="option"], [role="treeitem"], [role="menuitem"], [role="menuitemradio"], [role="menuitemcheckbox"], [role="tab"], [role="switch"], [role="radio"], [role="checkbox"], label, input[type="checkbox"], input[type="radio"], .nav-item';
/** Selections that play the sound anywhere in the app (menus, pickers, toggles). */
const ANYWHERE =
  '[role="option"], [role="menuitem"], [role="menuitemradio"], [role="menuitemcheckbox"], [role="tab"], [role="switch"], input[type="checkbox"], input[type="radio"]';

function isInert(el: Element): boolean {
  return (
    !!el.closest('[data-sfx="none"]') ||
    (el as HTMLButtonElement).disabled === true ||
    el.getAttribute("aria-disabled") === "true"
  );
}

/**
 * Delegated listeners: a click on a selectable thing in the sidebars, settings
 * or the model selector, or on any menu option / tab / switch anywhere, plays
 * "SideBar Select"; so does changing a dropdown in those areas. Opt an element
 * out with `data-sfx="none"`.
 */
export function installSelectionSounds(doc: Document = document): () => void {
  const onClick = (event: MouseEvent) => {
    if (event.button !== 0) return;
    const target = event.target instanceof Element ? event.target : null;
    if (!target) return;
    // An element can name its sound: data-sfx="taskbar-close" (or "none" for silence).
    const named = target.closest("[data-sfx]");
    const sfx = named?.getAttribute("data-sfx") ?? "";
    if (named && sfx && sfx !== "none" && SOUND_NAMES.has(sfx) && !isInert(named)) {
      if (sfx === "sidebar-select") playSidebarSelectSoon();
      else playSystemSound(sfx as SystemSound);
      return;
    }
    const anywhere = target.closest(ANYWHERE);
    if (anywhere && !isInert(anywhere)) {
      playSidebarSelectSoon();
      return;
    }
    const region = target.closest(REGIONS);
    const hit = target.closest(SELECTABLE);
    if (!region || !hit || !region.contains(hit) || isInert(hit)) return;
    playSidebarSelectSoon();
  };
  const onChange = (event: Event) => {
    const target = event.target instanceof HTMLSelectElement ? event.target : null;
    if (target && target.closest(REGIONS) && !isInert(target)) playSidebarSelectSoon();
  };
  doc.addEventListener("click", onClick, true);
  doc.addEventListener("change", onChange, true);
  return () => {
    doc.removeEventListener("click", onClick, true);
    doc.removeEventListener("change", onChange, true);
  };
}

/** @deprecated name kept for main.tsx; same as installSelectionSounds. */
export const installSidebarSelectSounds = installSelectionSounds;

/** "Settings" when the settings view opens, "Settings Exit" when it closes. Not on first mount. */
export function useSettingsSounds(settingsOpen: boolean): void {
  const previous = useRef(settingsOpen);
  useEffect(() => {
    if (previous.current === settingsOpen) return;
    previous.current = settingsOpen;
    playSystemSound(settingsOpen ? "settings-open" : "settings-exit");
  }, [settingsOpen]);
}
