/**
 * One-time rename of this machine's local-storage keys from the prefix the
 * app used before it had its own identity (`grok-app.`) to `blackbox-build.`.
 *
 * Imported first by `main.tsx` (and by the secondary window entries through
 * it), so it runs before any module reads a preference. A key that already
 * exists under the new name is left as is; the old key is removed either way.
 * The WebView profile itself is carried over by the host (identity_migrate).
 */

export const LEGACY_STORAGE_PREFIX = "grok-app.";
export const STORAGE_PREFIX = "blackbox-build.";

type KeyStore = Pick<Storage, "getItem" | "setItem" | "removeItem" | "key" | "length">;

/** Returns how many keys were moved. Never throws. */
export function migrateLegacyStorageKeys(store: KeyStore | null | undefined): number {
  if (!store) return 0;
  let moved = 0;
  try {
    const legacy: string[] = [];
    for (let i = 0; i < store.length; i++) {
      const k = store.key(i);
      if (k && k.startsWith(LEGACY_STORAGE_PREFIX)) legacy.push(k);
    }
    for (const oldKey of legacy) {
      const newKey = STORAGE_PREFIX + oldKey.slice(LEGACY_STORAGE_PREFIX.length);
      const value = store.getItem(oldKey);
      if (value !== null && store.getItem(newKey) === null) {
        store.setItem(newKey, value);
        moved += 1;
      }
      store.removeItem(oldKey);
    }
  } catch {
    /* storage unavailable (private mode / quota): nothing to migrate */
  }
  return moved;
}

if (typeof window !== "undefined") {
  try {
    migrateLegacyStorageKeys(window.localStorage);
    migrateLegacyStorageKeys(window.sessionStorage);
  } catch {
    /* ignore */
  }
}
