/**
 * Blackbox Code: the workspace's chat column. Its own Grok Build CLI session
 * (the neural side), independent of the regular chats, with its own model,
 * reasoning level, skills and attached files. Sends go through the
 * neurosymbolic pack; workspace hand-offs arrive via `bb:neuro-chat-insert`.
 */

import { useEffect, useRef, useState } from "react";
import { skillsList } from "@/lib/api/extensions";
import { fsPickFiles } from "@/lib/api/neuroFs";
import {
  addNeuroChatFiles,
  answerPermission,
  currentModel,
  currentModelLabel,
  defaultEffort,
  effortSlots,
  insertIntoNeuroChat,
  installNeuroChatListeners,
  loadNeuroChatModels,
  newNeuroChat,
  permissionChoices,
  removeNeuroChatFile,
  selectFolderSession,
  sendNeuroChat,
  setNeuroChatDraft,
  setNeuroChatEffort,
  setNeuroChatModel,
  addDraftToQueue,
  clearFinishedQueue,
  editQueueItem,
  moveInQueue,
  pauseQueue,
  removeFromQueue,
  resumeAutopilot,
  retryQueueItem,
  startQueue,
  setEnhance,
  setNeuroChatPolicy,
  stopNeuroChat,
  toggleNeuroChatSkill,
  useNeuroChat,
} from "@/lib/neuroChat";
import { embeddingsActive } from "@/lib/embeddings";
import { Select } from "@/components/Select";

const baseName = (p: string) => p.replace(/\\/g, "/").replace(/\/+$/, "").split("/").pop() || p;

/** Access levels (permission policies), with the app's own labels. */
const ACCESS: Array<{ id: string; label: string }> = [
  { id: "ask", label: "Request approval" },
  { id: "accept_edits", label: "Accept edits" },
  { id: "allow_for_session", label: "Approve for me" },
  { id: "auto", label: "Auto" },
  { id: "dont_ask", label: "Don't ask (deny)" },
  { id: "always_approve", label: "Full access ⚠" },
];

const EFFORT_LABEL: Record<string, string> = {
  low: "Low",
  medium: "Medium",
  high: "High",
  xhigh: "Extra high",
  max: "Max",
};

type SkillRow = { name: string; description: string };

export function NeuroChatPanel({ folder }: { folder: string | null }) {
  const c = useNeuroChat();
  const list = useRef<HTMLDivElement | null>(null);
  const input = useRef<HTMLTextAreaElement | null>(null);
  const [skillsOpen, setSkillsOpen] = useState(false);
  const [skills, setSkills] = useState<SkillRow[]>([]);
  const [skillQuery, setSkillQuery] = useState("");
  const [editing, setEditing] = useState<{ id: string; text: string } | null>(null);

  useEffect(() => {
    void installNeuroChatListeners();
    void loadNeuroChatModels();
    const onInsert = (e: Event) => {
      const text = (e as CustomEvent<{ text?: string }>).detail?.text;
      if (!text) return;
      insertIntoNeuroChat(text);
      input.current?.focus();
    };
    window.addEventListener("bb:neuro-chat-insert", onInsert);
    // The CLI listeners stay installed for the app's lifetime (they only act on
    // this panel's own session), so autopilot keeps running while the chat
    // column is hidden or another tab is open.
    return () => {
      window.removeEventListener("bb:neuro-chat-insert", onInsert);
    };
  }, []);

  useEffect(() => {
    selectFolderSession(folder);
  }, [folder]);

  useEffect(() => {
    const el = list.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [c.items, c.permission]);

  useEffect(() => {
    if (!skillsOpen) return;
    let live = true;
    void skillsList(folder)
      .then((r) => {
        if (!live) return;
        setSkills(
          (r?.skills ?? [])
            .filter((s) => s.enabled !== false && s.userInvocable !== false)
            .map((s) => ({ name: s.name, description: s.description ?? "" })),
        );
      })
      .catch(() => {
        if (live) setSkills([]);
      });
    return () => {
      live = false;
    };
  }, [skillsOpen, folder]);

  const send = () => {
    if (!folder) return;
    // While a task runs, Enter queues what was typed; the queue picks it up once the task is done.
    if (c.busy) {
      if (c.draft.trim()) addDraftToQueue();
      return;
    }
    void sendNeuroChat(folder);
  };
  const model = currentModel(c);
  // The provider chosen in Settings is the only one offered: Grok Build, or that custom provider.
  const custom = !!c.providerId && c.providerId !== "official";
  const provider = custom ? c.providers.find((p) => p.id === c.providerId) : undefined;
  const modelOptions = provider
    ? provider.models.map((m) => ({ value: m.id, label: m.name }))
    : custom
      ? [{ value: c.model, label: c.model }] // the provider list has not loaded yet
      : c.models.map((m) => ({ value: m.id, label: m.label || m.id }));
  const slots = effortSlots(c);
  const effort = c.effort || defaultEffort(c);
  const status = (c.sessionId ? (c.busy ? "working…" : "connected") : "new session") + (c.auto.status === "done" ? " · ✓ done" : "");
  const shownSkills = skills.filter((s) => !skillQuery.trim() || s.name.toLowerCase().includes(skillQuery.toLowerCase()));

  return (
    <aside className="nw-chat" aria-label="Blackbox Code chat for this workspace">
      <div className="nw-chat__head">
        <span className="nw-chat__title">Blackbox Code</span>
        <span className="nw-row__meta" title={`${folder ?? "no folder"} · ${status}`}>
          {folder ? baseName(folder) : "no folder"} · {status}
        </span>
        <span className="nw-grow" />
        <button type="button" className="nw-link" data-sfx="sidebar-toggle" onClick={newNeuroChat} title="Start a fresh session on the next message">
          new
        </button>
        {c.busy ? (
          <button type="button" className="nw-link nw-link--danger" data-sfx="none" onClick={() => void stopNeuroChat()}>
            stop
          </button>
        ) : null}
      </div>

      <div className="nw-chat__bar">
        <div className="nw-field nw-field--wide" title="The provider is chosen in Settings > Account">
          <span className="nw-field__label">Model · {provider ? provider.name : custom ? c.providerId : "Grok Build"}</span>
          <Select
            value={custom ? c.model : (model?.id ?? "")}
            options={modelOptions}
            onChange={(v) => void setNeuroChatModel(v, custom ? c.providerId : "official")}
            aria-label="Model"
            title={`Model for Blackbox Code: ${currentModelLabel(c)}`}
          />
        </div>
        <div className="nw-field">
          <span className="nw-field__label">Reasoning</span>
          <Select
            value={effort}
            options={slots.map((o) => ({ value: o.spawnId, label: EFFORT_LABEL[o.uiId] ?? o.spawnId }))}
            onChange={(v) => void setNeuroChatEffort(v)}
            aria-label="Reasoning level"
          />
        </div>
        <div className="nw-field">
          <span className="nw-field__label">Access</span>
          <Select
            value={c.policy}
            options={[{ value: "", label: "Default" }, ...ACCESS.map((a) => ({ value: a.id, label: a.label }))]}
            onChange={(v) => void setNeuroChatPolicy(v)}
            aria-label="Access level"
            title="Access: how Blackbox Code runs and gets approval"
          />
        </div>
      </div>

      {c.auto.task && (c.auto.steps?.length || c.auto.status === "stopped" || c.auto.status === "done") ? (
        <div className={"nw-auto is-" + c.auto.status}>
          <details open={c.auto.status === "running"}>
            <summary>
              {c.auto.status === "running" ? "Working" : c.auto.status === "done" ? "Done" : "Paused"}
              {c.auto.steps?.length ? ` · ${c.auto.steps.length} step${c.auto.steps.length === 1 ? "" : "s"}` : ""}
            </summary>
            <ol className="nw-auto__steps">
              {(c.auto.steps ?? []).map((step, i, all) => (
                <li key={i} className={i === all.length - 1 && c.auto.status === "running" ? "is-current" : "is-done"}>
                  {step}
                </li>
              ))}
            </ol>
          </details>
          {!c.busy && !c.queueRunning && (c.auto.status === "stopped" || c.queue.some((q) => q.status === "pending")) ? (
            <button type="button" className="nw-link" onClick={() => void resumeAutopilot()} title="Continue the paused run where it left off">
              resume
            </button>
          ) : null}
        </div>
      ) : null}
      {c.queue.length ? (
        <div className={"nw-queue" + (c.queueRunning ? " is-running" : "")}>
          <div className="nw-queue__head">
            <span className="nw-queue__title">Prompt queue</span>
            <span className="nw-row__meta">
              {c.queue.filter((i) => i.status === "done").length}/{c.queue.length} done{c.queueRunning ? " · running" : ""}
            </span>
            <span className="nw-grow" />
            {c.queueRunning ? (
              <button type="button" className="nw-link" data-sfx="none" onClick={pauseQueue} title="Finish the current item, then stop">
                pause
              </button>
            ) : c.queue.some((i) => i.status === "pending") ? (
              <button type="button" className="nw-link" disabled={c.busy || !folder} onClick={() => void startQueue()} title="Run every pending prompt, each in its own session">
                start
              </button>
            ) : null}
            {c.queue.some((i) => i.status === "done" || i.status === "failed") ? (
              <button type="button" className="nw-link" onClick={clearFinishedQueue}>
                clear finished
              </button>
            ) : null}
          </div>
          <ol className="nw-queue__list">
            {c.queue.map((q, i) => (
              <li key={q.id} className={"nw-queue__item is-" + q.status} title={q.note ?? ""}>
                <span className="nw-queue__mark">{q.status === "done" ? "✓" : q.status === "failed" ? "✗" : q.status === "running" ? "▸" : "○"}</span>
                <span className="nw-queue__body">
                  {editing?.id === q.id ? (
                    <textarea
                      className="nw-input nw-textarea nw-queue__edit"
                      rows={3}
                      value={editing.text}
                      autoFocus
                      onChange={(e) => setEditing({ id: q.id, text: e.target.value })}
                      onBlur={() => {
                        editQueueItem(q.id, editing.text);
                        setEditing(null);
                      }}
                      onKeyDown={(e) => {
                        if (e.key === "Escape") setEditing(null);
                      }}
                    />
                  ) : (
                    <span className="nw-queue__text" onDoubleClick={() => {
                        if (q.status !== "running") setEditing({ id: q.id, text: q.text });
                      }}>
                      {q.text}
                    </span>
                  )}
                  {/* The skills and files attached when it was queued go with the prompt. */}
                  {q.skills?.length || q.files?.length ? (
                    <span className="nw-queue__attached">
                      {q.skills?.map((s) => (
                        <span key={`s:${s}`} className="nw-chip is-on nw-chip--static">
                          /{s}
                        </span>
                      ))}
                      {q.files?.map((f) => (
                        <span key={`f:${f.path}`} className="nw-chip nw-chip--static" title={f.path}>
                          📎 {f.name}
                        </span>
                      ))}
                    </span>
                  ) : null}
                </span>
                {q.status === "pending" || (q.status === "running" && !c.busy && !c.queueRunning) ? (
                  <span className="nw-queue__acts">
                    <button type="button" disabled={i === 0} onClick={() => moveInQueue(q.id, -1)} aria-label="Move up">
                      ▲
                    </button>
                    <button type="button" disabled={i === c.queue.length - 1} onClick={() => moveInQueue(q.id, 1)} aria-label="Move down">
                      ▼
                    </button>
                    <button type="button" data-sfx="taskbar-close" onClick={() => removeFromQueue(q.id)} aria-label="Remove from queue">
                      ✕
                    </button>
                  </span>
                ) : q.status === "failed" ? (
                  <span className="nw-queue__acts">
                    <button type="button" onClick={() => retryQueueItem(q.id)}>
                      retry
                    </button>
                    <button type="button" data-sfx="taskbar-close" onClick={() => removeFromQueue(q.id)} aria-label="Remove from queue">
                      ✕
                    </button>
                  </span>
                ) : null}
              </li>
            ))}
          </ol>
        </div>
      ) : null}
      <div className="nw-chat__list" ref={list}>
        {c.items.length === 0 ? (
          <p className="nw__empty nw__pad">
            Blackbox Code works on this workspace. It sees the open file, your selection and unsaved edits, gets recalled
            rules and the symbolic plan, and its edits show up in the tabs.
          </p>
        ) : null}
        {c.items.map((item) =>
          item.role === "thought" ? (
            <details key={item.id} className="nw-msg nw-msg--thought" open={item.streaming}>
              <summary>{item.streaming ? "thinking…" : "thought"}</summary>
              <div className="nw-msg__text">{item.text.length > 4000 ? `…${item.text.slice(-4000)}` : item.text}</div>
            </details>
          ) : item.role === "tool" ? (
            <div key={item.id} className={"nw-msg nw-msg--tool is-" + (item.status ?? "pending")}>
              <span className="nw-msg__status">{item.status ?? "…"}</span> {item.text}
            </div>
          ) : (
            <div key={item.id} className={"nw-msg nw-msg--" + item.role}>
              <div className="nw-msg__text">
                {item.text}
                {item.streaming ? <span className="nw-msg__caret" /> : null}
              </div>
              {item.extra?.length ? (
                <details className="nw-msg__extra">
                  <summary>+ context added ({item.extra.length})</summary>
                  <ul>
                    {item.extra.map((line, i) => (
                      <li key={i}>{line}</li>
                    ))}
                  </ul>
                </details>
              ) : null}
              {item.enhanced ? (
                <details className="nw-msg__extra">
                  <summary>
                    ✨ enhanced request ({item.enhanced.rounds} round{item.enhanced.rounds === 1 ? "" : "s"}, {Math.round(item.enhanced.similarity * 100)}% match)
                  </summary>
                  <p className="nw-msg__enhanced">{item.enhanced.text}</p>
                </details>
              ) : null}
            </div>
          ),
        )}
        {c.permission ? (
          <div className="nw-perm" role="alert">
            <div className="nw-perm__title">{c.permission.title || c.permission.toolName || "Permission requested"}</div>
            {c.permission.preview ? <pre className="nw-perm__preview">{c.permission.preview.slice(0, 1200)}</pre> : null}
            <div className="nw-inline">
              {permissionChoices(c.permission).map((ch) => (
                <button
                  key={ch.optionId}
                  type="button"
                  className={"nw-btn nw-btn--sm" + (ch.decision === "deny" ? "" : " nw-btn--primary")}
                  onClick={() => void answerPermission(ch)}
                >
                  {ch.label}
                </button>
              ))}
            </div>
          </div>
        ) : null}
        {c.error ? <p className="nw-error nw__pad">{c.error}</p> : null}
      </div>

      <div className="nw-chat__input">
        {c.skills.length || c.files.length ? (
          <div className="nw-chips">
            {c.skills.map((s) => (
              <button key={`s:${s}`} type="button" className="nw-chip is-on" onClick={() => toggleNeuroChatSkill(s)} title="Remove skill">
                /{s} ×
              </button>
            ))}
            {c.files.map((f) => (
              <button key={`f:${f.path}`} type="button" className="nw-chip" onClick={() => removeNeuroChatFile(f.path)} title={f.path}>
                📎 {f.name} ×
              </button>
            ))}
          </div>
        ) : null}
        {skillsOpen ? (
          <div className="nw-skills">
            <input className="nw-input" value={skillQuery} placeholder="Find a skill…" onChange={(e) => setSkillQuery(e.target.value)} autoFocus />
            <ul className="nw-list">
              {shownSkills.length === 0 ? <li className="nw__empty">No skills found for this folder.</li> : null}
              {shownSkills.slice(0, 60).map((s) => (
                <li key={s.name}>
                  <button
                    type="button"
                    className="nw-row"
                    onClick={() => {
                      toggleNeuroChatSkill(s.name);
                      setSkillsOpen(false);
                      input.current?.focus();
                    }}
                    title={s.description}
                  >
                    <span className="nw-row__name">/{s.name}</span>
                    <span className="nw-row__meta">{s.description}</span>
                  </button>
                </li>
              ))}
            </ul>
          </div>
        ) : null}
        <textarea
          ref={input}
          className="nw-input nw-textarea"
          rows={3}
          value={c.draft}
          placeholder={
            !folder
              ? "Add a folder first"
              : c.busy
                ? "Type the next prompt… (Enter adds it to the queue)"
                : "Ask Blackbox Code… (Enter to send, Shift+Enter for a new line)"
          }
          disabled={!folder}
          onChange={(e) => setNeuroChatDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              send();
            }
          }}
        />
        <div className="nw-chat__tools">
          <button
            type="button"
            className="nw-toggle"
            title="Attach files"
            disabled={!folder}
            onClick={async () => {
              try {
                addNeuroChatFiles(await fsPickFiles());
              } catch {
                /* picker closed */
              }
            }}
          >
            📎 Files
          </button>
          <button type="button" className={"nw-toggle" + (skillsOpen ? " is-on" : "")} disabled={!folder} onClick={() => setSkillsOpen(!skillsOpen)}>
            ⚡ Skills
          </button>
          <button
            type="button"
            className={"nw-toggle" + (c.enhance && embeddingsActive() ? " is-on" : "")}
            data-sfx="sidebar-toggle"
            disabled={!embeddingsActive()}
            onClick={() => setEnhance(!c.enhance)}
            title={
              embeddingsActive()
                ? "Enhance: the Grok model rewrites your request and the embedding model reviews it, back and forth, before it is sent"
                : "Needs an embedding model: Settings > Account > Embed model"
            }
          >
            ✨ Enhance
          </button>

          <span className="nw-grow" />
          {c.draft.trim() ? (
            <button
              type="button"
              className="nw-btn"
              disabled={!folder}
              onClick={addDraftToQueue}
              title="Add to the prompt queue: it runs after the current task is done (a line with only --- separates several prompts)"
            >
              + Queue
            </button>
          ) : null}
          <button
            type="button"
            className="nw-btn nw-btn--primary"
            data-sfx="none"
            disabled={!folder || c.busy || (!c.draft.trim() && !c.files.length)}
            onClick={send}
          >
            Send
          </button>
        </div>
      </div>
    </aside>
  );
}
