// @vitest-environment jsdom
import { act, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  chosenProvider,
  chosenProviders,
  currentProviderRoute,
  onProviderListChange,
  publishProviderList,
  useChosenProvider,
  type ProviderRoute,
} from "./chosenProviders";
import type { CustomProvider } from "@/lib/api/providers";

const provider = (p: Partial<CustomProvider> & { id: string }): CustomProvider => ({
  model: "",
  baseUrl: "https://relay.test/v1",
  name: p.id,
  hasApiKey: true,
  apiBackend: "chat_completions",
  providerMode: "generic",
  isDefault: false,
  ...p,
});

const venice = provider({
  id: "venice",
  name: "Venice",
  model: "venice-large",
  models: [
    { id: "venice-large", name: "Venice Large" },
    { id: "qwen3-coder", name: "Qwen3 Coder" },
  ],
});
const openrouter = provider({ id: "or", name: "OpenRouter", model: "glm" });
const route = (activeSource: string, activeProviderId: string | null): ProviderRoute => ({
  providers: [venice, openrouter],
  activeSource,
  activeProviderId,
});

describe("chosenProviders", () => {
  it("keeps each provider's request models from Settings, in order, without duplicates", () => {
    const list = chosenProviders([
      provider({
        id: "venice",
        name: "Venice",
        model: "venice-large",
        models: [
          { id: "venice-large", name: "Venice Large" },
          { id: "venice-large", name: "duplicate" },
          { id: " ", name: "blank" },
          { id: "qwen3-coder", name: "" },
        ],
      }),
      // No catalog: its own request model is the one chosen.
      provider({ id: "local", name: "", model: "llama3" }),
      // Nothing chosen: not offered.
      provider({ id: "empty", model: "  " }),
      provider({ id: "venice", name: "again", model: "x" }),
    ]);
    expect(list).toEqual([
      {
        id: "venice",
        name: "Venice",
        model: "venice-large",
        models: [
          { id: "venice-large", name: "Venice Large" },
          { id: "qwen3-coder", name: "qwen3-coder" },
        ],
      },
      { id: "local", name: "local", model: "llama3", models: [{ id: "llama3", name: "llama3" }] },
    ]);
  });

  it("a request model no longer in the catalog falls back to the first chosen one", () => {
    const [p] = chosenProviders([provider({ id: "r", model: "gone", models: [{ id: "kept", name: "Kept" }] })]);
    expect(p!.model).toBe("kept");
  });
});

describe("the provider chosen in Settings", () => {
  it("is Grok Build unless a custom provider is in use, and only that one", () => {
    expect(chosenProvider(route("official", null))).toBeNull();
    expect(chosenProvider(route("custom", "venice"))?.models.map((m) => m.id)).toEqual(["venice-large", "qwen3-coder"]);
    expect(chosenProvider(route("custom", "or"))?.id).toBe("or");
    // A choice that is gone falls back to Grok Build.
    expect(chosenProvider(route("custom", "deleted"))).toBeNull();
    expect(chosenProvider(null)).toBeNull();
  });

  it("reaches every listener and the views, until they unsubscribe", () => {
    const seen = vi.fn();
    const broken = vi.fn(() => {
      throw new Error("boom");
    });
    const off = onProviderListChange(seen);
    const offBroken = onProviderListChange(broken);
    function Picker() {
      const chosen = useChosenProvider();
      return <span>{chosen ? chosen.name : "Grok Build"}</span>;
    }
    render(<Picker />);
    act(() => publishProviderList(route("custom", "venice")));
    expect(seen).toHaveBeenCalledWith(route("custom", "venice"));
    expect(screen.getByText("Venice")).toBeTruthy();
    act(() => publishProviderList(route("official", null)));
    expect(screen.getByText("Grok Build")).toBeTruthy();
    off();
    offBroken();
    act(() => publishProviderList(null));
    expect(currentProviderRoute()).toBeNull();
    expect(seen).toHaveBeenCalledTimes(2);
  });
});
