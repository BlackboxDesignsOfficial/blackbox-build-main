/**
 * Blackbox Build — Live Preview: the pop-out window for HTML files. A real OS
 * window (resize, maximise, snap, move to another screen) that renders the
 * Neurosymbolic editor's HTML buffer as you or the agent edit it.
 */

import { useEffect, useRef, useState } from "react";
import { HTML_PREVIEW_KEY, pollPreview, readPreviewDoc, type PreviewDoc } from "@/lib/htmlPreviewBridge";

type Device = "fit" | "390" | "768" | "1280" | "1920";
const DEVICE_KEY = "blackbox-build.html-preview-device";

const baseName = (p: string) => p.replace(/\\/g, "/").split("/").pop() || p;

export function HtmlPreviewWindow() {
  const [doc, setDoc] = useState<PreviewDoc | null>(() => readPreviewDoc());
  const [device, setDevice] = useState<Device>(() => {
    try {
      return (localStorage.getItem(DEVICE_KEY) as Device | null) ?? "fit";
    } catch {
      return "fit";
    }
  });
  const [reload, setReload] = useState(0);
  const [box, setBox] = useState({ w: 0, h: 0 });
  const stage = useRef<HTMLDivElement | null>(null);

  // Follow the editor: storage events from the main window, plus a light poll.
  useEffect(() => {
    const pull = () => {
      const next = readPreviewDoc();
      setDoc((prev) => (next && (!prev || next.at !== prev.at) ? next : prev));
    };
    const onStorage = (e: StorageEvent) => {
      if (e.key === HTML_PREVIEW_KEY) pull();
    };
    window.addEventListener("storage", onStorage);
    const timer = window.setInterval(pull, 600);
    return () => {
      window.removeEventListener("storage", onStorage);
      window.clearInterval(timer);
    };
  }, []);

  // Live reload: the server's stamp changes when any file the page loaded changes.
  const token = doc?.token;
  useEffect(() => {
    if (!token) return;
    let last = "";
    const timer = window.setInterval(() => {
      void pollPreview(token)
        .then((stamp) => {
          if (last && stamp && stamp !== last) setReload((n) => n + 1);
          if (stamp) last = stamp;
        })
        .catch(() => undefined);
    }, 1000);
    return () => window.clearInterval(timer);
  }, [token]);

  useEffect(() => {
    document.title = doc?.path ? `${baseName(doc.path)} — Blackbox Build Live Preview` : "Blackbox Build — Live Preview";
  }, [doc?.path]);

  useEffect(() => {
    const el = stage.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => setBox({ w: el.clientWidth, h: el.clientHeight }));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const pick = (d: Device) => {
    setDevice(d);
    try {
      localStorage.setItem(DEVICE_KEY, d);
    } catch {
      /* not remembered */
    }
  };

  const width = device === "fit" ? 0 : Number(device);
  const scale = width && box.w && width > box.w ? box.w / width : 1;
  const frameStyle = width
    ? { width, height: scale < 1 ? box.h / scale : "100%", transform: scale < 1 ? `scale(${scale})` : undefined, transformOrigin: "0 0" }
    : { width: "100%", height: "100%" };

  return (
    <div className="hpw">
      <header className="hpw__bar">
        <span className="hpw__title">Live preview</span>
        <span className="hpw__file" title={doc?.path ?? ""}>
          {doc?.path ? baseName(doc.path) : "Open an HTML file in the Coding Agent editor"}
        </span>
        <span className="hpw__grow" />
        <select className="hpw__select" value={device} onChange={(e) => pick(e.target.value as Device)} aria-label="Preview width">
          <option value="fit">Fit window</option>
          <option value="390">Phone · 390</option>
          <option value="768">Tablet · 768</option>
          <option value="1280">Laptop · 1280</option>
          <option value="1920">Desktop · 1920</option>
        </select>
        {scale < 1 ? <span className="hpw__scale">{Math.round(scale * 100)}%</span> : null}
        <button type="button" className="hpw__btn" onClick={() => setReload((n) => n + 1)} title="Reload the page (restarts its scripts)">
          Reload
        </button>
      </header>
      <div className="hpw__stage" ref={stage}>
        {doc ? (
          doc.url ? (
            <iframe
              key={`${doc.url}#${reload}`}
              title="Live preview"
              className="hpw__frame"
              sandbox="allow-scripts allow-same-origin allow-forms allow-modals allow-popups allow-downloads"
              src={`${doc.url}${doc.url.includes("?") ? "&" : "?"}bbv=${reload}`}
              style={frameStyle}
            />
          ) : (
            <iframe
              key={`${reload}`}
              title="Live preview"
              className="hpw__frame"
              sandbox="allow-scripts allow-modals allow-forms allow-popups"
              srcDoc={doc.html}
              style={frameStyle}
            />
          )
        ) : (
          <p className="hpw__empty">Waiting for an HTML file from the editor…</p>
        )}
      </div>
    </div>
  );
}
