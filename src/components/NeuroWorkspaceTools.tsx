/**
 * The workspace's tool dock: Check, Graph, Memory, Training sets, Overview
 * (planning runs automatically on every send, so there is no Plan tool).
 * It opens without a project too: Memory, Training sets and Overview work on
 * their own, Check and Graph say they need a project.
 * Symbolic tools over the engine; anything that needs judgement is handed to
 * the Grok Build CLI chat (the neural side) with handToChat.
 */

import { useCallback, useEffect, useState } from "react";
import {
  NEURO_MEMORY_TYPES,
  neuroMemoryAdd,
  neuroMemoryList,
  neuroMemoryRemove,
  neuroMemorySearch,
  neuroProjectSimilar,
  neuroWorkspaceWarm,
  type NeuroMemoryEntry,
  type NeuroMemoryType,
  type NeuroSimilarProject,
} from "@/lib/api/neuroMemory";
import * as ws from "@/lib/api/neuroWorkspace";
import { fsPickFolder } from "@/lib/api/neuroFs";
import { embeddingsActive } from "@/lib/embeddings";
import { primeMemoryEmbeddings } from "@/lib/fusedRecall";
import { importSummary } from "@/lib/trainingSetImport";
import {
  handToChat,
  openFile,
  setDockOpen,
  setNeuroWorkspaceTab,
  useNeuroWorkspace,
  type NeuroTab,
} from "@/lib/neuroWorkspaceStore";

/** `project`: the tool works on a project's files, so it needs one open. */
const DOCK: Array<{ id: NeuroTab; label: string; project: boolean; needs?: string }> = [
  { id: "check", label: "Check", project: true, needs: "Check runs the five checks on a project's files." },
  { id: "graph", label: "Graph", project: true, needs: "Graph shows who calls a symbol and what it calls, in a project's code." },
  { id: "memory", label: "Memory", project: false },
  { id: "packs", label: "Training sets", project: false },
  { id: "overview", label: "Overview", project: false },
];

const norm = (p: string) => p.replace(/\\/g, "/").replace(/^\.\//, "");
const keyOf = (root: string, rel: string) => `${root}|${norm(rel)}`;
const baseName = (p: string) => norm(p).split("/").pop() || p;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export function Dock({ root }: { root: string }) {
  const s = useNeuroWorkspace();
  const tab = s.tabs[s.active];
  const current = DOCK.find((t) => t.id === s.dock);
  const blocked = !root && current?.project ? current : null;
  return (
    <div className="nw-dock">
      <div className="nw-dock__tabs" role="tablist">
        {DOCK.map((t) => (
          <button
            key={t.id}
            type="button"
            role="tab"
            aria-selected={s.dock === t.id}
            className={"nw__tab" + (s.dock === t.id ? " is-on" : "") + (!root && t.project ? " is-dim" : "")}
            title={!root && t.project ? `${t.label} needs a project open` : undefined}
            onClick={() => setNeuroWorkspaceTab(t.id)}
          >
            {t.label}
          </button>
        ))}
        <span className="nw-grow" />
        <button type="button" className="nw-link" data-sfx="sidebar-toggle" onClick={() => setDockOpen(false)}>
          hide
        </button>
      </div>
      <div className="nw-dock__body">
        {blocked ? (
          <p className="nw__empty">
            {blocked.needs} Open one with New Project or Add folder. Memory, Training sets and Overview work without a project.
          </p>
        ) : s.dock === "check" ? (
          <CheckTab key={tab ? keyOf(tab.root, tab.rel) : "none"} project={tab?.root ?? root} defaultPath={tab?.rel ?? ""} />
        ) : s.dock === "graph" ? (
          <GraphPanel />
        ) : s.dock === "memory" ? (
          <MemoryTab project={root} />
        ) : s.dock === "packs" ? (
          <PacksTab />
        ) : (
          <OverviewTab project={root} />
        )}
      </div>
    </div>
  );
}

/* Overview -------------------------------------------------------- */

const LOOP: Array<[string, string]> = [
  ["Recall", "What this project, similar projects and your training sets taught, ranked by BM25 with code synonyms and, with an embedding model, by meaning over all of memory. Added to every send."],
  ["Ground", "With an embedding model: the request, and each of its parts, is linked to the code that does what it asks, whatever words that code uses. A part nothing stands out for is marked as likely new code."],
  ["Plan", "Automatic on every send: the logic planner (SWI-Prolog) reasons over the word matches, the meaning links and the call graph to pick what to edit, in what order, and which callers to re-check, with a confidence that tells the model how far to trust it."],
  ["Execute", "The Grok Build CLI edits (the neural side). It sees what is open here; its edits reload the tabs."],
  ["Verify", "Every edited file is checked when the turn ends and marked in the gutter; the CLI can run neuro_verify / neuro_check mid-turn."],
  ["Record", "Breaks become failures, broken rules gain confirmations, NEURO-RULE lines and neuro_record add lessons."],
];

function OverviewTab({ project }: { project: string }) {
  const [data, setData] = useState<ws.WsOverview | null>(null);
  const [similar, setSimilar] = useState<NeuroSimilarProject[]>([]);
  useEffect(() => {
    let live = true;
    void neuroProjectSimilar(project)
      .then((r) => {
        if (live) setSimilar(r);
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [project]);
  const pct = (s: NeuroSimilarProject) => `${s.key} ${Math.round(s.similarity * 100)}%`;
  const projects = similar.filter((s) => !s.trainingSet).slice(0, 4);
  const sets = similar.filter((s) => s.trainingSet).slice(0, 4);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const load = useCallback(async () => {
    setBusy(true);
    setError("");
    try {
      setData(await ws.wsOverview(project));
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }, [project]);
  useEffect(() => {
    void load();
  }, [load]);
  const kinds = data ? Object.entries(data.memory.byType).filter(([, n]) => n > 0) : [];
  return (
    <div className="nw-overview">
      <div className="nw-cards">
        {project ? <Card label="Files indexed" value={data?.files} /> : null}
        {project ? <Card label="Symbols" value={data?.symbols} /> : null}
        <Card label="Memories" value={data?.memory.total} detail={kinds.map(([kind, n]) => `${n} ${kind}`).join(" · ") || "none yet"} />
        <Card label="Machine-checked rules" value={data?.enforcedRules} />
        <Card label="Training sets" value={data?.packs} detail={data ? `${data.packEntries} lessons` : undefined} />
        {project ? (
          <Card label="Type checker" value={data ? (data.typeChecker ? "ready" : "—") : undefined} detail={data?.typeChecker ? "project TypeScript found" : "no node_modules/typescript"} />
        ) : null}
      </div>
      {project ? null : <p className="nw-sub">No project open: memory and training sets. Open one to see its index too.</p>}
      <div className="nw-actions" hidden={!project}>
        <button
          type="button"
          className="nw-btn"
          disabled={busy}
          onClick={async () => {
            setBusy(true);
            try {
              await neuroWorkspaceWarm(project);
            } finally {
              await load();
            }
          }}
        >
          {busy ? "Indexing…" : "Refresh index"}
        </button>
        {error ? <span className="nw-error">{error}</span> : null}
      </div>
      {projects.length || sets.length ? (
        <p className="nw-sub">
          Recall weighs other projects and training sets by how much they resemble this one.
          {projects.length ? ` Most similar projects: ${projects.map(pct).join(", ")}.` : ""}
          {sets.length ? ` Training sets that fit: ${sets.map(pct).join(", ")}.` : ""}
        </p>
      ) : null}
      <ol className="nw-loop">
        {LOOP.map(([title, text]) => (
          <li key={title}>
            <strong>{title}</strong>
            <span>{text}</span>
          </li>
        ))}
      </ol>
    </div>
  );
}

function Card({ label, value, detail }: { label: string; value?: number | string; detail?: string }) {
  return (
    <div className="nw-card">
      <span className="nw-card__value">{value ?? "…"}</span>
      <span className="nw-card__label">{label}</span>
      {detail ? <span className="nw-card__detail">{detail}</span> : null}
    </div>
  );
}

/* Check ----------------------------------------------------------- */

function CheckTab({ project, defaultPath }: { project: string; defaultPath: string }) {
  const s = useNeuroWorkspace();
  const [path, setPath] = useState(defaultPath);
  const [code, setCode] = useState("");
  const [start, setStart] = useState("");
  const [end, setEnd] = useState("");
  const [constraints, setConstraints] = useState("");
  const [types, setTypes] = useState(true);
  const [report, setReport] = useState<ws.WsCheckReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const sel = s.selection;
  const run = async () => {
    if (!path.trim()) return;
    setBusy(true);
    setError("");
    try {
      setReport(
        await ws.wsCheck({ project, path, code, start: start ? Number(start) : null, end: end ? Number(end) : null, constraints, types }),
      );
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };
  const failed = report?.checks.filter((c) => !c.pass && !c.skipped) ?? [];
  return (
    <div className="nw-check">
      <div className="nw-check__form">
        <div className="nw-inline">
          <input className="nw-input nw-grow" value={path} placeholder="src/lib/example.ts" onChange={(e) => setPath(e.target.value)} />
          <label className="nw-check__types">
            <input type="checkbox" checked={types} onChange={(e) => setTypes(e.target.checked)} /> types
          </label>
        </div>
        <textarea
          className="nw-input nw-textarea"
          rows={5}
          value={code}
          spellCheck={false}
          placeholder="Proposed code (optional; empty checks the file as it is)"
          onChange={(e) => setCode(e.target.value)}
        />
        <div className="nw-inline">
          <input className="nw-input nw-input--num" value={start} placeholder="from" onChange={(e) => setStart(e.target.value.replace(/\D/g, ""))} />
          <input className="nw-input nw-input--num" value={end} placeholder="to" onChange={(e) => setEnd(e.target.value.replace(/\D/g, ""))} />
          {sel && norm(sel.rel) === norm(path) ? (
            <button
              type="button"
              className="nw-link"
              onClick={() => {
                setStart(String(sel.start));
                setEnd(String(sel.end));
              }}
            >
              use selection {sel.start}-{sel.end}
            </button>
          ) : null}
        </div>
        <textarea
          className="nw-input nw-textarea"
          rows={3}
          value={constraints}
          spellCheck={false}
          placeholder={"Constraints, one per line:\napplyShopBonuses\nmust not: console.log\nmax lines: 80"}
          onChange={(e) => setConstraints(e.target.value)}
        />
        <div className="nw-actions">
          <button type="button" className="nw-btn nw-btn--primary" disabled={busy || !path.trim()} onClick={() => void run()}>
            {busy ? "Checking…" : "Run the five checks"}
          </button>
          {failed.length ? (
            <button
              type="button"
              className="nw-btn"
              onClick={() =>
                handToChat(
                  `neuro_check reported problems in ${path}:\n${failed.map((c) => `- ${c.check}${c.line ? ` (line ${c.line})` : ""}: ${c.detail}`).join("\n")}\n\nFix them, then run neuro_check on ${path} again.`,
                )
              }
            >
              Ask agent to fix
            </button>
          ) : null}
          {error ? <span className="nw-error">{error}</span> : null}
        </div>
      </div>
      <div className="nw-check__result">
        {report ? (
          <>
            <div className={"nw-verdict nw-verdict--" + report.verdict}>{report.verdict === "pass" ? "PASS" : "FAIL"}</div>
            <ul className="nw-checks">
              {report.checks.map((c, i) => (
                <li key={i} className={c.skipped ? "is-skipped" : c.pass ? "is-pass" : "is-fail"}>
                  <span className="nw-checks__mark">{c.skipped ? "–" : c.pass ? "✓" : "✗"}</span>
                  <span className="nw-checks__name">{c.check}</span>
                  <span className="nw-checks__detail">
                    {c.line ? (
                      <button type="button" className="nw-link" onClick={() => openFile({ root: project, rel: path, line: c.line ?? 1 })}>
                        line {c.line}
                      </button>
                    ) : null}{" "}
                    {c.detail}
                  </span>
                </li>
              ))}
            </ul>
            {report.advisories.length ? (
              <ul className="nw-advice">
                {report.advisories.map((a, i) => (
                  <li key={i}>{a}</li>
                ))}
              </ul>
            ) : null}
          </>
        ) : (
          <p className="nw__empty">Parse · types · duplication · constraints · memory rules.</p>
        )}
      </div>
    </div>
  );
}

/* Graph ----------------------------------------------------------- */

function GraphPanel() {
  const { graph } = useNeuroWorkspace();
  const [data, setData] = useState<ws.WsGraph | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    if (!graph) return;
    let live = true;
    void ws
      .wsGraph(graph.root, graph.name, graph.rel)
      .then((g) => {
        if (live) setData(g);
      })
      .catch((e) => {
        if (live) setError(errText(e));
      });
    return () => {
      live = false;
    };
  }, [graph]);
  if (!graph) return <p className="nw__empty">Pick a symbol in the outline to see who calls it and what it calls.</p>;
  return (
    <div className="nw-graph">
      <div className="nw-graph__col">
        <h3 className="nw-h">
          {graph.name} · {data?.callers.length ?? "…"} caller(s)
        </h3>
        <ul className="nw-list">
          {(data?.callers ?? []).map((c, i) => (
            <li key={`${c.path}:${c.line}:${i}`}>
              <button type="button" className="nw-row" title={c.text} onClick={() => openFile({ root: graph.root, rel: c.path, line: c.line })}>
                <span className="nw-row__name">{c.within ?? baseName(c.path)}</span>
                <span className="nw-row__meta">
                  {c.path}:{c.line} · {c.text}
                </span>
              </button>
            </li>
          ))}
        </ul>
      </div>
      <div className="nw-graph__col">
        <h3 className="nw-h">calls {data?.callees.length ?? "…"}</h3>
        <ul className="nw-list">
          {(data?.callees ?? []).map((c) => (
            <li key={`${c.name}:${c.path}`}>
              <button type="button" className="nw-row" onClick={() => openFile({ root: graph.root, rel: c.path, line: c.line })}>
                <span className="nw-row__name">{c.name}</span>
                <span className="nw-row__meta">
                  {c.path}:{c.line}
                </span>
              </button>
            </li>
          ))}
        </ul>
        {data?.definitions.length ? (
          <p className="nw-sub">
            defined at{" "}
            {data.definitions.map((d) => (
              <button key={`${d.path}:${d.line}`} type="button" className="nw-link" onClick={() => openFile({ root: graph.root, rel: d.path, line: d.line, end: d.end })}>
                {d.path}:{d.line}
              </button>
            ))}
          </p>
        ) : null}
        {error ? <p className="nw-error">{error}</p> : null}
      </div>
    </div>
  );
}

/* Memory ---------------------------------------------------------- */

const MEMORY_SHOWN = 600;

function MemoryTab({ project }: { project: string }) {
  const [entries, setEntries] = useState<NeuroMemoryEntry[]>([]);
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<NeuroMemoryEntry[] | null>(null);
  const [filter, setFilter] = useState<NeuroMemoryType | "all">("all");
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [form, setForm] = useState({ type: "rule" as NeuroMemoryType, content: "", tags: "", forbid: "", require: "", files: "" });
  const [error, setError] = useState("");
  const [reload, setReload] = useState(0);

  useEffect(() => {
    let live = true;
    void neuroMemoryList()
      .then((r) => {
        if (live) setEntries([...r].sort((a, b) => (b.createdAt ?? 0) - (a.createdAt ?? 0)));
      })
      .catch((e) => {
        if (live) setError(errText(e));
      });
    return () => {
      live = false;
    };
  }, [reload]);

  const search = async () => {
    if (!query.trim()) {
      setFound(null);
      return;
    }
    try {
      const hits = await neuroMemorySearch({ query, project, limit: 30, minMatched: 1, markUsed: false });
      setFound(hits.map((h) => h.entry));
    } catch (e) {
      setError(errText(e));
    }
  };

  const matching = (found ?? entries).filter((e) => filter === "all" || e.type === filter);
  // Training sets add thousands of lessons: the list shows the newest, search reaches all of them.
  const shown = found ? matching : matching.slice(0, MEMORY_SHOWN);

  const add = async () => {
    if (!form.content.trim()) return;
    const metadata: Record<string, unknown> = {};
    if (form.type === "rule" && form.forbid.trim()) {
      metadata.pattern = form.forbid.trim();
      metadata.polarity = "absent";
    } else if (form.type === "rule" && form.require.trim()) {
      metadata.pattern = form.require.trim();
      metadata.polarity = "present";
    }
    if (form.type === "rule" && form.files.trim()) metadata.files = form.files.trim();
    try {
      await neuroMemoryAdd({ type: form.type, content: form.content, tags: form.tags.split(/[,\s]+/).filter(Boolean), metadata, project });
      setForm({ ...form, content: "", tags: "", forbid: "", require: "", files: "" });
      setReload((n) => n + 1);
    } catch (e) {
      setError(errText(e));
    }
  };

  return (
    <div className="nw-memory">
      <div className="nw-memory__bar">
        <input
          className="nw-input"
          value={query}
          placeholder="Search memory by meaning (Enter)…"
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") void search();
          }}
        />
        <div className="nw-chips">
          {(["all", ...NEURO_MEMORY_TYPES] as const).map((t) => (
            <button key={t} type="button" className={"nw-chip" + (filter === t ? " is-on" : "")} onClick={() => setFilter(t)}>
              {t}
            </button>
          ))}
        </div>
        {error ? <span className="nw-error">{error}</span> : null}
      </div>
      <ul className="nw-mem-list">
        {shown.length === 0 ? <li className="nw__empty">Nothing recorded{found ? " matches that" : " yet"}.</li> : null}
        {matching.length > shown.length ? (
          <li className="nw__empty">
            Showing the newest {shown.length} of {matching.length}. Search to find the rest.
          </li>
        ) : null}
        {shown.map((e) => (
          <li key={e.id} className="nw-mem">
            <span className={"nw-kind nw-kind--" + e.type}>{e.type}</span>
            {editing === e.id ? (
              <span className="nw-mem__edit">
                <textarea className="nw-input nw-textarea" rows={2} value={draft} onChange={(ev) => setDraft(ev.target.value)} />
                <button
                  type="button"
                  className="nw-btn"
                  onClick={async () => {
                    try {
                      await ws.memoryUpdate(e.id, draft);
                      setEditing(null);
                      setReload((n) => n + 1);
                    } catch (err) {
                      setError(errText(err));
                    }
                  }}
                >
                  Save
                </button>
                <button type="button" className="nw-btn" onClick={() => setEditing(null)}>
                  Cancel
                </button>
              </span>
            ) : (
              <span
                className="nw-mem__text"
                onDoubleClick={() => {
                  if (e.id.startsWith("core_")) return;
                  setEditing(e.id);
                  setDraft(e.content);
                }}
              >
                {e.content}
              </span>
            )}
            <span className="nw-mem__meta">
              {typeof e.metadata?.pattern === "string" ? <span className="nw-badge">checked</span> : null}
              {e.metadata?.source === "core" ? <span className="nw-badge">core</span> : null}
              {e.tags.slice(0, 4).map((t) => (
                <span key={t} className="nw-tag">
                  {t}
                </span>
              ))}
              {e.confirmations > 1 ? <span className="nw-tag">×{e.confirmations}</span> : null}
              {e.id.startsWith("core_") ? null : (
                <button
                  type="button"
                  className="nw-link nw-link--danger"
                  onClick={async () => {
                    try {
                      await neuroMemoryRemove(e.id);
                      setFound((f) => (f ? f.filter((x) => x.id !== e.id) : f));
                      setReload((n) => n + 1);
                    } catch (err) {
                      setError(errText(err));
                    }
                  }}
                >
                  forget
                </button>
              )}
            </span>
          </li>
        ))}
      </ul>
      <div className="nw-mem-add">
        <div className="nw-inline">
          <select className="nw-input nw-select" value={form.type} onChange={(e) => setForm({ ...form, type: e.target.value as NeuroMemoryType })}>
            {NEURO_MEMORY_TYPES.map((t) => (
              <option key={t} value={t}>
                {t}
              </option>
            ))}
          </select>
          <input className="nw-input nw-grow" value={form.content} placeholder="One sentence a future session should know" onChange={(e) => setForm({ ...form, content: e.target.value })} />
          <input className="nw-input" value={form.tags} placeholder="tags" onChange={(e) => setForm({ ...form, tags: e.target.value })} />
        </div>
        {form.type === "rule" ? (
          <div className="nw-inline">
            <input className="nw-input" value={form.forbid} placeholder="forbid: /regex/" onChange={(e) => setForm({ ...form, forbid: e.target.value, require: "" })} />
            <input className="nw-input" value={form.require} placeholder="or require: /regex/" onChange={(e) => setForm({ ...form, require: e.target.value, forbid: "" })} />
            <input className="nw-input" value={form.files} placeholder="files: *.rs" onChange={(e) => setForm({ ...form, files: e.target.value })} />
          </div>
        ) : null}
        <button type="button" className="nw-btn nw-btn--primary" disabled={!form.content.trim()} onClick={() => void add()}>
          Record
        </button>
        <span className="nw-hint">Double-click a lesson to edit it.</span>
      </div>
    </div>
  );
}

/* Training sets --------------------------------------------------- */

const IMPORT_KEY = "blackbox-build.import-folder";

function storedImportPath(): string {
  try {
    return localStorage.getItem(IMPORT_KEY) ?? "";
  } catch {
    return "";
  }
}

function PacksTab() {
  const [packs, setPacks] = useState<ws.PackSummary[]>([]);
  const [open, setOpen] = useState<string | null>(null);
  const [entries, setEntries] = useState<ws.PackEntry[]>([]);
  const [importPath, setImportPathState] = useState(storedImportPath);
  const [status, setStatus] = useState("");
  const [busy, setBusy] = useState(false);
  const [reload, setReload] = useState(0);
  const [armed, setArmed] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    void ws
      .packList()
      .then((r) => {
        if (live) setPacks(r);
      })
      .catch((e) => {
        if (live) setStatus(errText(e));
      });
    return () => {
      live = false;
    };
  }, [reload]);

  const act = async (label: string, work: () => Promise<string>) => {
    setBusy(true);
    setStatus(`${label}…`);
    try {
      setStatus(await work());
      setReload((n) => n + 1);
    } catch (e) {
      setStatus(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const setImportPath = (path: string) => {
    setImportPathState(path);
    try {
      localStorage.setItem(IMPORT_KEY, path);
    } catch {
      /* not remembered this time */
    }
  };

  const importNow = (path: string) => {
    if (!path.trim() || busy) return;
    void act("Importing", async () => {
      const sets = await ws.packImportDocs(path);
      // The Rust side starts the fill too; this first brings its copy of the embedding setting up to date.
      void primeMemoryEmbeddings().catch(() => 0);
      return importSummary(sets, embeddingsActive());
    });
  };

  return (
    <div className="nw-packs">
      <p className="nw-sub">
        Import documentation and examples: each subfolder of the folder becomes a training set (a folder without subfolders is one), and every passage is
        taught into memory, where recall finds it by words and, with an embedding model, by meaning. A single document or a training set (.json) works too.
        Importing the same folder again updates its sets. Remove drops a set and the lessons it taught.
      </p>
      <div className="nw-inline">
        <input
          className="nw-input nw-grow"
          value={importPath}
          placeholder="Folder of documentation and examples (or one document, or a training set .json)"
          disabled={busy}
          onChange={(e) => setImportPath(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") importNow(importPath);
          }}
        />
        <button
          type="button"
          className="nw-btn"
          disabled={busy}
          onClick={async () => {
            const picked = await fsPickFolder().catch(() => null);
            if (!picked) return;
            setImportPath(picked);
            importNow(picked);
          }}
        >
          Browse…
        </button>
        <button type="button" className="nw-btn nw-btn--primary" disabled={busy || !importPath.trim()} onClick={() => importNow(importPath)}>
          Import
        </button>
      </div>
      {status ? <p className="nw-sub">{status}</p> : null}
      <ul className="nw-pack-list">
        {packs.map((p) => (
          <li key={p.name} className="nw-pack">
            <div className="nw-pack__head">
              <strong>{p.title}</strong>
              <span className="nw-row__meta">
                {p.entries} entries · {p.enforced} checked{p.builtin ? " · built in" : ""}
              </span>
              <span className="nw-grow" />
              <button
                type="button"
                className="nw-link"
                onClick={async () => {
                  if (open === p.name) {
                    setOpen(null);
                    return;
                  }
                  setOpen(p.name);
                  try {
                    setEntries(await ws.packEntries(p.name));
                  } catch (e) {
                    setStatus(errText(e));
                  }
                }}
              >
                {open === p.name ? "hide" : "view"}
              </button>
              {p.builtin ? null : (
                <button
                  type="button"
                  className="nw-btn nw-btn--danger nw-btn--sm"
                  disabled={busy}
                  onClick={() => {
                    if (armed !== p.name) {
                      setArmed(p.name);
                      return;
                    }
                    setArmed(null);
                    void act(`Removing ${p.title}`, async () => {
                      const r = await ws.packRemove(p.name);
                      if (open === p.name) {
                        setOpen(null);
                        setEntries([]);
                      }
                      return r ? `Removed ${r.title}: ${r.forgotten} lesson${r.forgotten === 1 ? "" : "s"} forgotten.` : "Nothing removed.";
                    });
                  }}
                >
                  {armed === p.name ? "Remove?" : "Remove"}
                </button>
              )}
            </div>
            {open === p.name ? (
              <ul className="nw-pack__entries">
                {entries.slice(0, 200).map((e, i) => (
                  <li key={e.id || i}>
                    <span className={"nw-kind nw-kind--" + e.type}>{e.type}</span> {e.content}
                  </li>
                ))}
              </ul>
            ) : null}
          </li>
        ))}
      </ul>
    </div>
  );
}
