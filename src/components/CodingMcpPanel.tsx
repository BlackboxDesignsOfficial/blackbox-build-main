/** Settings > Account > Coding MCP: stdio MCP servers for the Coding Agent only. */

import { useEffect, useState } from "react";
import { invoke, isTauri } from "@/lib/api/host";

type Server = { name: string; command: string; args: string[]; env: Array<{ name: string; value: string }>; enabled: boolean };
type Draft = { name: string; command: string; args: string; env: string; enabled: boolean };

const toDraft = (s: Server): Draft => ({ name: s.name, command: s.command, args: s.args.join("\n"), env: s.env.map((e) => `${e.name}=${e.value}`).join("\n"), enabled: s.enabled });
const fromDraft = (d: Draft): Server => ({
  name: d.name.trim(),
  command: d.command.trim(),
  args: d.args.split("\n").map((a) => a.trim()).filter(Boolean),
  env: d.env
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l.includes("="))
    .map((l) => ({ name: l.slice(0, l.indexOf("=")).trim(), value: l.slice(l.indexOf("=") + 1).trim() })),
  enabled: d.enabled,
});

export function CodingMcpPanel() {
  const [drafts, setDrafts] = useState<Draft[]>([]);
  const [status, setStatus] = useState("");
  useEffect(() => {
    if (!isTauri()) return;
    invoke<Server[]>("coding_mcp_get")
      .then((list) => setDrafts(list.map(toDraft)))
      .catch((e: unknown) => setStatus(String(e)));
  }, []);

  const edit = (i: number, patch: Partial<Draft>) => setDrafts((all) => all.map((d, j) => (j === i ? { ...d, ...patch } : d)));
  const save = () => {
    invoke("coding_mcp_set", { servers: drafts.map(fromDraft) })
      .then(() => setStatus("Saved. New Coding Agent sessions use these (start a new chat or hand off to apply now)."))
      .catch((e: unknown) => setStatus(`Not saved: ${String(e)}`));
  };

  return (
    <div className="coding-embed">
      <section className="coding-embed__block">
        <h3 className="coding-embed__title">Coding MCP servers</h3>
        <p className="nw-hint">
          Stdio servers the Coding Agent may use, besides its built-in tools and the app's neuro tools. The main chat's MCP servers are not offered to the Coding Agent.
        </p>
        {drafts.length === 0 ? <p className="nw-hint">None yet.</p> : null}
        {drafts.map((d, i) => (
          <div key={i} className="coding-mcp__server">
            <div className="nw-embed__row">
              <input type="checkbox" checked={d.enabled} onChange={(e) => edit(i, { enabled: e.target.checked })} aria-label="Enabled" />
              <input className="nw-input" value={d.name} placeholder="name" onChange={(e) => edit(i, { name: e.target.value })} />
              <button type="button" className="nw-link" onClick={() => setDrafts((all) => all.filter((_, j) => j !== i))}>
                remove
              </button>
            </div>
            <label className="nw-embed__row">
              Command
              <input className="nw-input" value={d.command} placeholder="node, npx, python, C:\\tools\\server.exe…" onChange={(e) => edit(i, { command: e.target.value })} />
            </label>
            <label className="nw-embed__row coding-mcp__multi">
              Arguments (one per line)
              <textarea className="nw-input nw-textarea" rows={2} value={d.args} onChange={(e) => edit(i, { args: e.target.value })} />
            </label>
            <label className="nw-embed__row coding-mcp__multi">
              Environment (KEY=value per line)
              <textarea className="nw-input nw-textarea" rows={2} value={d.env} onChange={(e) => edit(i, { env: e.target.value })} />
            </label>
          </div>
        ))}
        <div className="nw-embed__row">
          <button type="button" className="nw-btn" onClick={() => setDrafts((all) => [...all, { name: "", command: "", args: "", env: "", enabled: true }])}>
            Add server
          </button>
          <button type="button" className="nw-btn nw-btn--primary" onClick={save}>
            Save
          </button>
        </div>
        {status ? <p className="nw-hint">{status}</p> : null}
      </section>
    </div>
  );
}
