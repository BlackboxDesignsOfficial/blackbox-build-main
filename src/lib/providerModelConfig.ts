/**
 * Resolve per-model extras on a custom provider without dropping the
 * channel-level fields Grok Build still reads (`app_efforts`,
 * `context_window`, `app_supports_vision`).
 *
 * Runtime: composer / Host keep using the channel fields. When the user
 * picks a model, App copies that model's extras onto the channel so spawn
 * stays compatible with old TOML.
 */

import type {
  CustomProvider,
  ProviderEffortEntry,
  ProviderModelEntry,
} from "@/lib/api";
import { alignGrokPresetEfforts } from "@/lib/providerPresets";

export type RemoteModelCaps = {
  id: string;
  ownedBy?: string | null;
  supportsBackendSearch?: boolean | null;
  contextWindow?: number | null;
  supportsVision?: boolean | null;
  supportsVideo?: boolean | null;
};

export function findProviderModel(
  provider: Pick<CustomProvider, "models" | "model">,
  modelId?: string | null,
): ProviderModelEntry | null {
  const models = provider.models ?? [];
  if (!models.length) return null;
  const want = (modelId ?? provider.model ?? "").trim();
  if (want) {
    const hit = models.find((m) => m.id.trim() === want);
    if (hit) return hit;
  }
  return models[0] ?? null;
}

function positiveWindow(n: number | null | undefined): number | null {
  if (n == null || !Number.isFinite(n) || n <= 0) return null;
  return Math.floor(n);
}

/** Channel efforts the composer should show for the active (or given) model. */
export function resolveProviderEfforts(
  provider: Pick<CustomProvider, "id" | "baseUrl" | "model" | "models" | "efforts">,
  modelId?: string | null,
): ProviderEffortEntry[] | undefined {
  const model = findProviderModel(provider, modelId);
  const raw =
    model?.efforts && model.efforts.length > 0
      ? model.efforts
      : provider.efforts;
  const aligned = alignGrokPresetEfforts({
    providerId: provider.id,
    baseUrl: provider.baseUrl,
    efforts: raw,
  });
  return aligned ?? raw;
}

export function resolveProviderContextWindow(
  provider: Pick<CustomProvider, "model" | "models" | "contextWindow">,
  modelId?: string | null,
): number | null {
  const model = findProviderModel(provider, modelId);
  return (
    positiveWindow(model?.contextWindow) ??
    positiveWindow(provider.contextWindow) ??
    null
  );
}

/** Model families that see images. Kept in step with `looks_vision_model` (Rust `models_aux.rs`). */
const VISION_FAMILIES = [
  "grok", "gpt-4o", "gpt-4.1", "gpt-4-turbo", "gpt-5", "claude", "gemini", "gemma-3", "gemma3", "gemma-4", "gemma4",
  "llama-4", "llama4", "mllama", "llava", "moondream", "minicpm-v", "pixtral", "mistral-small-3.1", "mistral-small-3.2",
  "mistral-small3.1", "mistral-small3.2", "mistral-small-2503", "mistral-small-2506", "mistral-medium-3", "mistral-medium-25",
  "qvq", "-vl", "_vl", "vl-", "vlm", "vision", "omni", "multimodal", "internvl", "cogvlm", "glm-4v", "glm-4.1v", "glm-4.5v",
  "glm-4.6v", "idefics", "molmo", "janus", "nova-lite", "nova-pro", "nova-premier", "step-1v", "step-1o", "ocr",
];
/** Never vision, whatever else the id says. */
const NOT_VISION = ["embed", "rerank", "tts", "whisper", "transcribe", "audio", "realtime", "moderation"];

/**
 * Whether a model id or name belongs to a family that sees images. Vision is on
 * by default for every such model, from any provider: the model then gets the
 * image itself and uses its own vision.
 */
export function looksVisionModel(...idsOrNames: Array<string | null | undefined>): boolean {
  return idsOrNames.some((raw) => {
    const s = (raw ?? "").trim().toLowerCase();
    if (!s || NOT_VISION.some((n) => s.includes(n))) return false;
    const name = s.split("/").pop() ?? s;
    if (name.includes("gemma") && (name.includes("1b") || name.includes("270m"))) return false;
    if (VISION_FAMILIES.some((f) => name.includes(f))) return true;
    const oSeries = (name.startsWith("o1") || name.startsWith("o3")) && !name.includes("mini") && !name.includes("preview");
    return oSeries || name.startsWith("o4");
  });
}

/**
 * A model's vision flag as the app uses it: on when it was switched on, or when
 * the model belongs to a family that sees images (those always get the pixels).
 */
export function modelSupportsVision(model: Pick<ProviderModelEntry, "id" | "name" | "supportsVision">): boolean {
  return model.supportsVision === true || looksVisionModel(model.id, model.name);
}

/**
 * Effective vision flag for the active model.
 * Explicit per-model true wins; a model from a family that sees images is on
 * (Rust `custom_provider_is_text_only` treats it the same); otherwise channel flag.
 */
export function resolveProviderSupportsVision(
  provider: Pick<CustomProvider, "model" | "models" | "supportsVision">,
  modelId?: string | null,
): boolean {
  const model = findProviderModel(provider, modelId);
  if (model?.supportsVision === true) return true;
  if (model && looksVisionModel(model.id, model.name)) return true;
  if (model?.supportsVision === false) return false;
  return !!provider.supportsVision || looksVisionModel(modelId ?? provider.model);
}

export function resolveProviderSupportsVideo(
  provider: Pick<CustomProvider, "model" | "models">,
  modelId?: string | null,
): boolean {
  return findProviderModel(provider, modelId)?.supportsVideo === true;
}

/** Copy the active model's extras onto channel fields for Host / CLI. */
export function materializeActiveModelChannel(opts: {
  provider: CustomProvider;
  modelId: string;
  models?: ProviderModelEntry[];
}): {
  efforts?: ProviderEffortEntry[];
  contextWindow?: number | null;
  supportsVision?: boolean;
} {
  const models = opts.models ?? opts.provider.models;
  const view = {
    ...opts.provider,
    models,
    model: opts.modelId,
  };
  const efforts = resolveProviderEfforts(view, opts.modelId);
  const contextWindow = resolveProviderContextWindow(view, opts.modelId);
  const supportsVision = resolveProviderSupportsVision(view, opts.modelId);
  return {
    efforts,
    contextWindow: contextWindow ?? undefined,
    supportsVision,
  };
}

/**
 * Apply live `/models` caps onto a catalog row.
 * API values win when present (more accurate than a stale form).
 */
export function mergeRemoteModelCaps(
  model: ProviderModelEntry,
  remote: RemoteModelCaps | null | undefined,
): ProviderModelEntry {
  if (!remote || remote.id.trim() !== model.id.trim()) return model;
  const contextWindow = positiveWindow(remote.contextWindow ?? null);
  return {
    ...model,
    contextWindow:
      contextWindow ?? model.contextWindow ?? null,
    supportsVision:
      remote.supportsVision == null
        ? model.supportsVision
        : remote.supportsVision,
    supportsVideo:
      remote.supportsVideo == null
        ? model.supportsVideo
        : remote.supportsVideo,
  };
}

/** Patch the active model's context window inside a catalog (composer chip). */
export function withModelContextWindow(
  models: ProviderModelEntry[] | null | undefined,
  modelId: string,
  tokens: number,
): ProviderModelEntry[] {
  const list = models?.length ? models.slice() : [];
  const id = modelId.trim();
  if (!id) return list;
  const next = positiveWindow(tokens);
  let found = false;
  const mapped = list.map((m) => {
    if (m.id.trim() !== id) return m;
    found = true;
    return { ...m, contextWindow: next };
  });
  if (found) return mapped;
  return [...mapped, { id, name: id, contextWindow: next }];
}
