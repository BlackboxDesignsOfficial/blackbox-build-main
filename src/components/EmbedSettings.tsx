/** Coding Agent embedding model (optional): recall fuses BM25 + embeddings + graph when on. */

import { useEffect, useState } from "react";
import { neuroMemoryVectorsStatus, type NeuroVectorStatus } from "@/lib/api/neuroMemory";
import { clearEmbedCache, EMBED_PRESETS, embedActivity, getEmbedConfig, setEmbedConfig, subscribeEmbedConfig, testEmbedding } from "@/lib/embeddings";
import { primeMemoryEmbeddings } from "@/lib/fusedRecall";

export function EmbedSettings({ onClose, embedded = false }: { onClose?: () => void; embedded?: boolean }) {
  const [c, setC] = useState(getEmbedConfig);
  const [status, setStatus] = useState("");
  useEffect(() => subscribeEmbedConfig(() => setC(getEmbedConfig())), []);
  const update = (patch: Partial<typeof c>) => setC(setEmbedConfig(patch));
  // Memory's vectors for the current model (kept per model, filled in the background).
  const [vectors, setVectors] = useState<NeuroVectorStatus | null>(null);
  useEffect(() => {
    if (!c.enabled) {
      setVectors(null);
      return;
    }
    let live = true;
    const load = () =>
      void neuroMemoryVectorsStatus()
        .then((s) => {
          if (live) setVectors(s);
        })
        .catch(() => undefined);
    load();
    const timer = setInterval(load, 3000);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [c.enabled, c.model, c.baseUrl]);

  return (
    <div className={embedded ? "nw-embed is-embedded" : "nw-embed"} role={embedded ? "group" : "dialog"} aria-label="Embedding model">
      <div className="nw-embed__head">
        <span className="nw-h">Embedding model</span>
        <span className="nw-grow" />
        {onClose ? (
          <button type="button" className="nw-link" onClick={onClose}>
            close
          </button>
        ) : null}
      </div>
      <p className="nw-hint">
        Optional, and what makes the pipeline semantic: with it, each request (and each of its parts) is grounded in the code by meaning for the planner, and recall fuses BM25 + meaning + the
        code graph; without it, both match by words + graph. A local Ollama is started automatically when it is not running. The chat model stays the Grok Build CLI.
      </p>
      <label className="nw-embed__row">
        <input type="checkbox" checked={c.enabled} onChange={(e) => update({ enabled: e.target.checked })} /> Use an embedding model
      </label>
      <label className="nw-embed__row">
        Provider
        <select
          className="nw-input nw-select"
          value={c.preset}
          onChange={(e) => {
            const p = EMBED_PRESETS.find((x) => x.id === e.target.value)!;
            update({ preset: p.id, ...(p.id === "custom" ? {} : { baseUrl: p.baseUrl, model: p.model }) });
          }}
        >
          {EMBED_PRESETS.map((p) => (
            <option key={p.id} value={p.id}>
              {p.label}
            </option>
          ))}
        </select>
      </label>
      <label className="nw-embed__row">
        Base URL
        <input className="nw-input" value={c.baseUrl} placeholder="http://localhost:11434/v1" onChange={(e) => update({ baseUrl: e.target.value })} />
      </label>
      <label className="nw-embed__row">
        Model
        <input className="nw-input" value={c.model} placeholder="nomic-embed-text" onChange={(e) => update({ model: e.target.value })} />
      </label>
      <label className="nw-embed__row">
        API key
        <input className="nw-input" type="password" value={c.apiKey} placeholder="(none for local servers)" onChange={(e) => update({ apiKey: e.target.value })} />
      </label>
      <div className="nw-embed__row">
        <button
          type="button"
          className="nw-btn"
          onClick={() => {
            setStatus("Testing…");
            testEmbedding(c)
              .then((r) => {
                // A working model is meant to be used: switch it on and embed memory in the background.
                const turnedOn = !getEmbedConfig().enabled;
                if (turnedOn) update({ enabled: true });
                setStatus(`Working: ${r.dims} dimensions in ${r.ms} ms.${turnedOn ? " Embeddings are now on." : ""}`);
                void primeMemoryEmbeddings().catch(() => 0);
              })
              .catch((e: unknown) => setStatus(`Not working: ${String(e)}`));
          }}
        >
          Test
        </button>
        <button
          type="button"
          className="nw-link"
          title="Clears the vectors cached for queries and code here; memory's vectors are kept per model"
          onClick={() => void clearEmbedCache().then(() => setStatus("Cached query and code vectors cleared. Memory's vectors are kept per model."))}
        >
          clear cache
        </button>
      </div>
      {status ? <p className="nw-hint">{status}</p> : null}
      {vectors?.on ? (
        <p className="nw-hint">
          Memory vectors for {vectors.model}: {vectors.embedded.toLocaleString()} of {vectors.total.toLocaleString()} entries
          {vectors.running ? " · filling in the background…" : vectors.embedded < vectors.total ? " · the rest fill in as recall needs them" : " · complete"}
          {vectors.lastError ? ` · last error: ${vectors.lastError}` : ""}. Each model keeps its own, so switching back costs nothing.
        </p>
      ) : null}
      {(() => {
        const a = embedActivity();
        if (!c.enabled) return <p className="nw-hint">Off: the pipeline uses word matching + graph only. Tick "Use an embedding model" (a successful Test does it for you).</p>;
        if (a.lastError) return <p className="nw-hint">Last error: {a.lastError}</p>;
        if (!a.lastAt) return <p className="nw-hint">On, not used yet: it runs on the next send (and embeds memory when the Coding Agent opens).</p>;
        return (
          <p className="nw-hint">
            Last used {Math.max(0, Math.round((Date.now() - a.lastAt) / 1000))}s ago · {a.texts} texts embedded, {a.cached} from cache{a.lastMs != null ? ` · last batch ${a.lastMs} ms` : ""}
          </p>
        );
      })()}
    </div>
  );
}
