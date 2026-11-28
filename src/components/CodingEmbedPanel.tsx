/**
 * Settings > Account > Embed model: what the Coding Agent's pipeline uses
 * besides the Grok Build CLI. The embedding model (optional; it powers the
 * semantic stage) and the logic engine (SWI-Prolog) for planning and rules,
 * with a live status check.
 */

import { useCallback, useEffect, useState } from "react";
import { invoke, isTauri } from "@/lib/api/host";
import { EmbedSettings } from "@/components/EmbedSettings";
import { embeddingsActive, getEmbedConfig, subscribeEmbedConfig } from "@/lib/embeddings";
import { prologRun, prologStatus, setSwiplPath, swiplPath, type PrologStatus } from "@/lib/prologPlanner";

const TEST_PROGRAM = ":- use_module(library(http/json)).\nmain :- findall(X, member(X, [plan, rules]), Xs), json_write_dict(current_output, _{ok:true, parts:Xs}, [width(0)]), nl.\n";

export function CodingEmbedPanel() {
  const [prolog, setProlog] = useState<PrologStatus | null>(null);
  const [path, setPath] = useState(swiplPath);
  const [test, setTest] = useState("");
  const [, setEmbedTick] = useState(0);
  useEffect(() => subscribeEmbedConfig(() => setEmbedTick((n) => n + 1)), []);

  const embed = getEmbedConfig();
  const embedOn = embeddingsActive(embed);
  // Whether the embedding server answers (a local Ollama is started automatically when it is needed).
  const [reach, setReach] = useState<boolean | null>(null);
  const check = useCallback(() => {
    setTest("");
    prologStatus()
      .then(setProlog)
      .catch(() => setProlog({ found: false, path: null, version: null }));
    if (isTauri()) {
      invoke<boolean>("coding_embed_reachable")
        .then(setReach)
        .catch(() => setReach(null));
    }
  }, []);
  useEffect(check, [check, embed.enabled, embed.baseUrl, embed.model]);

  const logic = !!prolog?.found;
  const down = embedOn && reach === false;
  const rows: Array<[string, boolean, string]> = [
    ["Grok Build CLI", true, "The model that writes the code (main chat and Coding Agent)."],
    ["Word matching (BM25)", true, "Always on."],
    ["Graph expansion", true, "Always on: call graph for code, shared tags for memory."],
    [
      "Embeddings",
      embedOn && !down,
      !embedOn
        ? "Off: recall uses word matching + graph."
        : down
          ? `${embed.model} at ${embed.baseUrl}: the server does not answer. A local Ollama is started automatically on the next request; otherwise start it yourself.`
          : `${embed.model} at ${embed.baseUrl}`,
    ],
    [
      "Grounding by meaning",
      embedOn && !down,
      embedOn
        ? "Links the request, and each of its parts, to the code that does it; the planner reasons over those links."
        : "Needs the embedding model: plans match the request to the code by words only.",
    ],
    ["Logic planner (Prolog)", logic, logic ? "Plans what to edit, in what order, and what to re-check." : "Needs SWI-Prolog; the built-in planner is used meanwhile."],
    ["Datalog rules", logic, logic ? "Checks code structure after every turn." : "Needs SWI-Prolog; regex rules still apply."],
    ["Memory facts", logic, "Past solved / failed tasks feed the planner as facts."],
  ];

  return (
    <div className="coding-embed">
      <section className="coding-embed__block">
        <h3 className="coding-embed__title">Pipeline status</h3>
        <ul className="coding-embed__status">
          {rows.map(([name, on, note]) => (
            <li key={name} className={on ? "is-on" : "is-off"}>
              <span className="coding-embed__dot" aria-hidden />
              <strong>{name}</strong>
              <span>{note}</span>
            </li>
          ))}
        </ul>
      </section>

      <section className="coding-embed__block">
        <h3 className="coding-embed__title">Embedding model</h3>
        <EmbedSettings embedded />
      </section>

      <section className="coding-embed__block">
        <h3 className="coding-embed__title">Logic engine (SWI-Prolog)</h3>
        <p className="nw-hint">
          {prolog === null
            ? "Checking…"
            : prolog.found
              ? `Found: ${prolog.version ?? "SWI-Prolog"} at ${prolog.path}`
              : "Not found. Install SWI-Prolog from swi-prolog.org, or set the path to swipl.exe below."}
        </p>
        <label className="nw-embed__row">
          swipl path
          <input
            className="nw-input"
            value={path}
            placeholder="Automatic (C:\\Program Files\\swipl\\bin\\swipl.exe, PATH)"
            onChange={(e) => setPath(e.target.value)}
            onBlur={() => {
              setSwiplPath(path);
              check();
            }}
          />
        </label>
        <div className="nw-embed__row">
          <button type="button" className="nw-btn" onClick={check}>
            Check again
          </button>
          <button
            type="button"
            className="nw-btn"
            disabled={!prolog?.found}
            onClick={() => {
              setTest("Running…");
              prologRun(TEST_PROGRAM, "", 8000)
                .then((out) => setTest(out.includes('"ok":true') ? "Working: the planner and rules can run." : `Unexpected output: ${out.slice(0, 160)}`))
                .catch((e: unknown) => setTest(`Not working: ${String(e)}`));
            }}
          >
            Test
          </button>
        </div>
        {test ? <p className="nw-hint">{test}</p> : null}
      </section>
    </div>
  );
}
