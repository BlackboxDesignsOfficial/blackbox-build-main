/**
 * Blackbox Build branding: name, logo, default wallpaper, and the sidebar
 * privacy toggle.
 *
 * Settings, sessions and local storage from builds made before the app had its
 * own identity are carried over by `identity_migrate` (host) and
 * `storageMigration` (local-storage keys).
 */

import { useSyncExternalStore } from "react";
import bbLogoUrl from "@/assets/brand/bb.png";
import bbbWallpaperUrl from "@/assets/brand/bbb.jpg";
import { ACCENT_STORAGE_KEY, parseAccentPrefs } from "@/lib/accentColors";
import {
  clearWallpaper,
  loadWallpaperMeta,
  loadWallpaperRecord,
  saveSkin,
  saveWallpaperBlur,
  type SkinStorage,
  type WallpaperRecord,
} from "@/lib/themeSkin";
import { saveThemePreference } from "@/lib/theme";

export const BRAND_NAME = "Blackbox Build";
export const BRAND_LOGO_URL: string = bbLogoUrl;
export const BRAND_WALLPAPER_URL: string = bbbWallpaperUrl;
/** Pixel size of the bundled wallpaper, so focus layout is right before decode. */
const BRAND_WALLPAPER_SIZE = 920;

/** Set once the default wallpaper has been installed (or the user already had one). */
const DEFAULT_WALLPAPER_KEY = "blackbox-build.default-wallpaper.v1";
/** Set once the brand display defaults (sharp wallpaper) have been applied. */
const BRAND_DEFAULTS_KEY = "blackbox-build.display-defaults.v1";
const HIDE_SIDEBAR_NAME_KEY = "blackbox-build.hide-sidebar-name";
/** Set once the Blackbox Build colours (main theme, dark) have been made the default look. */
const THEME_DEFAULT_KEY = "blackbox-build.theme-defaults.v3";

/**
 * One-time: the main theme (which now carries the Blackbox Build colours) in
 * dark mode. Runs in main.tsx before the boot theme is resolved; Appearance
 * can change it after.
 */
export function applyBrandThemeOnce(storage: SkinStorage = localStorage): boolean {
  if (read(storage, THEME_DEFAULT_KEY)) return false;
  try {
    saveSkin(storage, "default");
    saveThemePreference(storage, "dark");
  } catch {
    return false;
  }
  write(storage, THEME_DEFAULT_KEY, "1");
  return true;
}

function read(storage: SkinStorage, key: string): string | null {
  try {
    return storage.getItem(key);
  } catch {
    return null;
  }
}

function write(storage: SkinStorage, key: string, value: string): void {
  try {
    storage.setItem(key, value);
  } catch {
    /* storage full or blocked: the default simply applies again next boot */
  }
}

/**
 * One-time: a sharp wallpaper. Blur used to default to full strength, which
 * frosted the whole media layer. Runs before the first paint (main.tsx);
 * the Appearance slider still works afterwards.
 */
export function applyBrandDisplayDefaultsOnce(storage: SkinStorage = localStorage): boolean {
  if (read(storage, BRAND_DEFAULTS_KEY)) return false;
  saveWallpaperBlur(storage, 0);
  write(storage, BRAND_DEFAULTS_KEY, "1");
  return true;
}

/** One-time: the Colour setting starts on the RGB cycle. */
const ACCENT_DEFAULT_KEY = "blackbox-build.accent-defaults.v1";

export function applyBrandAccentOnce(storage: SkinStorage = localStorage): boolean {
  if (read(storage, ACCENT_DEFAULT_KEY)) return false;
  const prefs = parseAccentPrefs(read(storage, ACCENT_STORAGE_KEY));
  write(storage, ACCENT_STORAGE_KEY, JSON.stringify({ ...prefs, mode: "rgb" }));
  write(storage, ACCENT_DEFAULT_KEY, "1");
  return true;
}

/** The wallpaper the rebrand once installed automatically (not one the user chose). */
export function isAutoBrandWallpaper(storage: SkinStorage = localStorage): boolean {
  const meta = loadWallpaperMeta(storage) as { name?: string } | null;
  return read(storage, DEFAULT_WALLPAPER_KEY) === "installed" && meta?.name === `${BRAND_NAME}.jpg`;
}

export async function brandWallpaperRecord(
  fetchImpl: typeof fetch = fetch,
): Promise<WallpaperRecord | null> {
  const response = await fetchImpl(BRAND_WALLPAPER_URL);
  if (!response.ok) return null;
  const blob = await response.blob();
  return {
    kind: "image",
    mime: blob.type || "image/jpeg",
    name: `${BRAND_NAME}.jpg`,
    createdAt: Date.now(),
    width: BRAND_WALLPAPER_SIZE,
    height: BRAND_WALLPAPER_SIZE,
    blob,
  };
}

/**
 * The stored wallpaper, if the user chose one. The default look is a solid
 * dark grey background: no wallpaper is installed, and the one an earlier
 * build installed automatically is cleared once (a user-chosen one stays).
 */
export async function loadWallpaperRecordOrInstallDefault(
  storage: SkinStorage = localStorage,
): Promise<WallpaperRecord | null> {
  const existing = await loadWallpaperRecord();
  if (existing && isAutoBrandWallpaper(storage)) {
    try {
      await clearWallpaper();
    } catch {
      /* cleared next boot */
    }
    write(storage, DEFAULT_WALLPAPER_KEY, "solid");
    return null;
  }
  if (existing) write(storage, DEFAULT_WALLPAPER_KEY, "existing");
  return existing;
}

/* ------------------------------------------------------------------ */
/* Sidebar privacy                                                     */
/* ------------------------------------------------------------------ */

const listeners = new Set<() => void>();

export function loadHideSidebarName(storage: SkinStorage = localStorage): boolean {
  return read(storage, HIDE_SIDEBAR_NAME_KEY) === "1";
}

export function setHideSidebarName(value: boolean, storage: SkinStorage = localStorage): void {
  write(storage, HIDE_SIDEBAR_NAME_KEY, value ? "1" : "0");
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  const onStorage = (event: StorageEvent) => {
    if (event.key === HIDE_SIDEBAR_NAME_KEY) listener();
  };
  if (typeof window !== "undefined") window.addEventListener("storage", onStorage);
  return () => {
    listeners.delete(listener);
    if (typeof window !== "undefined") window.removeEventListener("storage", onStorage);
  };
}

/** Live value: the sidebar re-renders as soon as Account settings flips it. */
export function useHideSidebarName(): boolean {
  return useSyncExternalStore(
    subscribe,
    () => loadHideSidebarName(),
    () => false,
  );
}
