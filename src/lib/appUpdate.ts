/**
 * Release updates: Blackbox Build is published in the GitHub releases of
 * BlackboxDesignsOfficial/Blackbox-Build-App. The app checks them once a day
 * (and from Settings → About) and offers the installer; it never downloads or
 * installs anything on its own.
 */

export const APP_RELEASES_URL = "https://github.com/BlackboxDesignsOfficial/Blackbox-Build-App/releases";
export const APP_REPO_URL = "https://github.com/BlackboxDesignsOfficial/Blackbox-Build-App";

const LAST_CHECK_KEY = "blackbox-build.appUpdate.lastCheck";
const NOTIFIED_KEY = "blackbox-build.appUpdate.notifiedVersion";
/** The automatic check runs at most this often. */
export const APP_UPDATE_INTERVAL_MS = 24 * 60 * 60 * 1000;

export interface AppUpdateStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

function storage(): AppUpdateStorage | null {
  try {
    return typeof localStorage !== "undefined" ? localStorage : null;
  } catch {
    return null;
  }
}

/** Whether the automatic check is due (last one longer ago than the interval). */
export function appUpdateCheckDue(now = Date.now(), store: AppUpdateStorage | null = storage()): boolean {
  const last = Number(store?.getItem(LAST_CHECK_KEY) ?? 0);
  return !Number.isFinite(last) || now - last >= APP_UPDATE_INTERVAL_MS;
}

export function markAppUpdateChecked(now = Date.now(), store: AppUpdateStorage | null = storage()): void {
  try {
    store?.setItem(LAST_CHECK_KEY, String(now));
  } catch {
    /* private window: the check runs again next start */
  }
}

/** A newer version is announced once (the About row keeps showing it). */
export function shouldAnnounceVersion(version: string, store: AppUpdateStorage | null = storage()): boolean {
  return !!version && store?.getItem(NOTIFIED_KEY) !== version;
}

export function markVersionAnnounced(version: string, store: AppUpdateStorage | null = storage()): void {
  try {
    store?.setItem(NOTIFIED_KEY, version);
  } catch {
    /* announced again next time */
  }
}
