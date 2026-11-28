/**
 * The provider chosen in Settings → Account (Grok Build or one custom
 * provider, "Use" in the providers list) and the request models chosen for it
 * there. The model pickers of Chats and of the Coding Agent offer exactly that
 * provider's models and nothing else: other providers set up in Settings stay
 * out of the pickers until they are chosen there.
 */

import { useMemo, useSyncExternalStore } from "react";
import type { CustomProvider } from "@/lib/api/providers";

export type ChosenModel = { id: string; name: string };

export type ChosenProvider = {
  id: string;
  name: string;
  /** The provider's own request model (Settings), one of `models`. */
  model: string;
  /** The request models chosen for it in Settings; never empty. */
  models: ChosenModel[];
};

type ProviderLike = Pick<CustomProvider, "id" | "name" | "model" | "models">;

/** Providers with at least one chosen model, in Settings order, without duplicates. */
export function chosenProviders(list: readonly ProviderLike[] | null | undefined): ChosenProvider[] {
  const out: ChosenProvider[] = [];
  const seen = new Set<string>();
  for (const p of list ?? []) {
    const id = p?.id?.trim();
    if (!id || seen.has(id)) continue;
    const listed = p.models?.length ? p.models : p.model?.trim() ? [{ id: p.model, name: p.model }] : [];
    const ids = new Set<string>();
    const models: ChosenModel[] = [];
    for (const m of listed) {
      const mid = m?.id?.trim();
      if (!mid || ids.has(mid)) continue;
      ids.add(mid);
      models.push({ id: mid, name: m.name?.trim() || mid });
    }
    if (!models.length) continue;
    seen.add(id);
    const own = p.model?.trim() ?? "";
    out.push({ id, name: p.name?.trim() || id, model: ids.has(own) ? own : models[0]!.id, models });
  }
  return out;
}

/** The provider list as Settings keeps it: every provider set up there, and the one in use. */
export type ProviderRoute = {
  providers: readonly ProviderLike[];
  /** `official` (Grok Build) or `custom`. */
  activeSource: string;
  activeProviderId: string | null;
};

/**
 * The custom provider chosen in Settings, with its chosen models; null means
 * Grok Build (also when the chosen provider is gone or has no model left).
 */
export function chosenProvider(route: ProviderRoute | null | undefined): ChosenProvider | null {
  if (!route || route.activeSource !== "custom") return null;
  const id = route.activeProviderId?.trim();
  if (!id) return null;
  return chosenProviders(route.providers).find((p) => p.id === id) ?? null;
}

type Listener = (route: ProviderRoute | null) => void;
const listeners = new Set<Listener>();
let current: ProviderRoute | null = null;

/** Settings listed the providers again (on start, and after an add, edit, delete or Use). */
export function publishProviderList(route: ProviderRoute | null | undefined): void {
  current = route ?? null;
  for (const fn of [...listeners]) {
    try {
      fn(current);
    } catch {
      /* one listener never blocks the others */
    }
  }
}

/** The last list Settings published (null before the first one, and outside the app). */
export function currentProviderRoute(): ProviderRoute | null {
  return current;
}

/** Follow the provider list Settings keeps; returns the unsubscribe. */
export function onProviderListChange(fn: Listener): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** The provider chosen in Settings, for a view: null is Grok Build. */
export function useChosenProvider(): ChosenProvider | null {
  const route = useSyncExternalStore(onProviderListChange, currentProviderRoute, () => null);
  return useMemo(() => chosenProvider(route), [route]);
}
