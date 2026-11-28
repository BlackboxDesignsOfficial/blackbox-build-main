/**
 * The HTML live preview as its own OS window (Rust html_preview_window.rs).
 * The editor publishes the open HTML buffer here; the preview window follows
 * it. Both windows share the app origin, so localStorage is the bridge
 * (storage events, with a light poll as the fallback).
 *
 * The preview renders the page from text, so everything the page loads from
 * its own folder is brought inside it first: stylesheets (with their url()
 * images / fonts and @imports), classic and module scripts (with their import
 * graph), images, icons, media, srcset candidates, and files its scripts load
 * at runtime (fetch / XHR / img.src / new Audio), answered by a small shim.
 */

import { invoke, isTauri } from "@/lib/api/host";
import { fsReadBase64, fsReadText } from "@/lib/api/neuroFs";

export const HTML_PREVIEW_KEY = "blackbox-build.html-preview";
const MAX_HTML_CHARS = 4_500_000;
/** Data URLs added to one page, in characters (localStorage holds ~5M). */
const ASSET_BUDGET = 4_000_000;

/** url / token: the page served from its folder (bbpreview://); html: inline fallback. */
export type PreviewDoc = { html: string; path: string; at: number; url?: string; token?: string };

export function publishPreview(doc: { html: string; path: string }): void {
  try {
    const current = localStorage.getItem(HTML_PREVIEW_KEY);
    if (current) {
      const prev = JSON.parse(current) as PreviewDoc;
      if (prev.html === doc.html && prev.path === doc.path) return;
    }
    localStorage.setItem(HTML_PREVIEW_KEY, JSON.stringify({ html: doc.html.slice(0, MAX_HTML_CHARS), path: doc.path, at: Date.now() }));
  } catch {
    /* storage full or blocked: the window keeps the last page */
  }
}

export function readPreviewDoc(): PreviewDoc | null {
  try {
    const raw = localStorage.getItem(HTML_PREVIEW_KEY);
    if (!raw) return null;
    const v = JSON.parse(raw) as Partial<PreviewDoc>;
    if (typeof v.html !== "string") return null;
    return { html: v.html, path: String(v.path ?? ""), at: Number(v.at ?? 0), url: typeof v.url === "string" ? v.url : undefined, token: typeof v.token === "string" ? v.token : undefined };
  } catch {
    return null;
  }
}

/* ------------------------------------------------------------------ */
/* The page served from its folder (Rust bbpreview://)                 */
/* ------------------------------------------------------------------ */

const tokens = new Map<string, string>();

/** Windows serves custom schemes as http://<scheme>.localhost. */
export function previewOrigin(): string {
  return typeof navigator !== "undefined" && /Windows/i.test(navigator.userAgent) ? "http://bbpreview.localhost" : "bbpreview://localhost";
}

/** The URL of a page inside its registered folder (each path segment encoded). */
export function previewUrl(token: string, root: string, abs: string): string {
  const rel = abs
    .slice(root.length)
    .replace(/^[\\/]+/, "")
    .split(/[\\/]/)
    .filter(Boolean)
    .map(encodeURIComponent)
    .join("/");
  return `${previewOrigin()}/${token}/${rel}`;
}

async function previewToken(root: string): Promise<string | null> {
  if (!isTauri()) return null;
  const k = root.toLowerCase();
  if (!tokens.has(k)) tokens.set(k, await invoke<string>("html_preview_register", { root }));
  return tokens.get(k) ?? null;
}

/** Serve unsaved editor text for a file (null: back to the disk copy). */
export async function setPreviewOverride(abs: string, text: string | null): Promise<void> {
  if (isTauri()) await invoke("html_preview_override", { path: abs, text });
}

/** Changes whenever a file the page loaded changes on disk, or unsaved text changes. */
export async function pollPreview(token: string): Promise<string> {
  return isTauri() ? invoke<string>("html_preview_poll", { token }) : "";
}

/** Point the preview window at this page, served from its workspace folder. */
export async function publishPreviewPage(doc: { root: string; path: string }): Promise<void> {
  const token = await previewToken(doc.root);
  if (!token) return;
  const url = previewUrl(token, doc.root, doc.path);
  try {
    if (readPreviewDoc()?.url === url) return;
    localStorage.setItem(HTML_PREVIEW_KEY, JSON.stringify({ html: "", path: doc.path, url, token, at: Date.now() }));
  } catch {
    /* storage blocked: the window keeps the last page */
  }
}

/** Open (or focus) the pop-out preview window. */
export async function openHtmlPreviewWindow(): Promise<void> {
  if (!isTauri()) return;
  await invoke("open_html_preview_window");
}

/* ------------------------------------------------------------------ */
/* Paths                                                               */
/* ------------------------------------------------------------------ */

const LAST_SOURCE_KEY = "blackbox-build.html-preview-source";

function dirOf(p: string): string {
  const i = Math.max(p.lastIndexOf("\\"), p.lastIndexOf("/"));
  return i > 0 ? p.slice(0, i) : p;
}

/** A relative reference resolved against a file's folder; null for remote, root-relative, data: or absolute refs. */
export function resolveLocalRef(fromFile: string, ref: string): string | null {
  const clean = ref.trim().replace(/[?#].*$/, "");
  if (!clean || /^(?:[a-z][a-z0-9+.-]*:|\/\/|\/|\\|#)/i.test(clean)) return null;
  const sep = fromFile.includes("\\") ? "\\" : "/";
  const parts = dirOf(fromFile).split(/[\\/]/);
  for (const seg of clean.split(/[\\/]/)) {
    if (!seg || seg === ".") continue;
    if (seg === "..") parts.pop();
    else parts.push(seg);
  }
  return parts.join(sep);
}

const attr = (tag: string, name: string): string | null => {
  const m = new RegExp(`\\b${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|([^\\s>]+))`, "i").exec(tag);
  return m ? (m[1] ?? m[2] ?? m[3] ?? "") : null;
};

const setAttr = (tag: string, name: string, value: string): string =>
  tag.replace(new RegExp(`(\\b${name}\\s*=\\s*)(?:"[^"]*"|'[^']*'|[^\\s>]+)`, "i"), `$1"${value.replace(/"/g, "&quot;")}"`);

async function replaceAsync(input: string, re: RegExp, fn: (m: RegExpExecArray) => Promise<string | null>): Promise<string> {
  const parts: string[] = [];
  let last = 0;
  const g = new RegExp(re.source, re.flags.includes("g") ? re.flags : re.flags + "g");
  let m: RegExpExecArray | null;
  while ((m = g.exec(input)) !== null) {
    const rep = await fn(m);
    parts.push(input.slice(last, m.index), rep ?? m[0]);
    last = m.index + m[0].length;
    if (!m[0]) g.lastIndex++;
  }
  parts.push(input.slice(last));
  return parts.join("");
}

function utf8Base64(s: string): string {
  const bytes = new TextEncoder().encode(s);
  let bin = "";
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(bin);
}

/* ------------------------------------------------------------------ */
/* Inlining                                                            */
/* ------------------------------------------------------------------ */

type TextReader = (abs: string) => Promise<string | null>;
type DataReader = (abs: string) => Promise<{ mime: string; base64: string } | null>;

const defaultText: TextReader = async (abs) => {
  try {
    const r = await fsReadText(abs);
    return r && !r.binary && !r.tooLarge ? r.text : null;
  } catch {
    return null;
  }
};

const defaultData: DataReader = async (abs) => {
  try {
    const r = await fsReadBase64(abs);
    return r ? { mime: r.mime, base64: r.base64 } : null;
  } catch {
    return null;
  }
};

const TEXTY = /\.(json|txt|csv|xml|md|html?|css|m?js|glsl|frag|vert)$/i;
const MIME_BY_EXT: Record<string, string> = { json: "application/json", txt: "text/plain", csv: "text/csv", xml: "application/xml", md: "text/plain", html: "text/html", htm: "text/html", css: "text/css", js: "text/javascript", mjs: "text/javascript" };

class Inliner {
  private texts = new Map<string, string | null>();
  private datas = new Map<string, string | null>();
  private budget = ASSET_BUDGET;
  readonly runtime = new Map<string, { t: string; d: string; b: boolean }>();

  constructor(
    private readonly overrides: Record<string, string>,
    private readonly read: TextReader,
    private readonly readData: DataReader,
  ) {}

  async text(abs: string): Promise<string | null> {
    const k = abs.toLowerCase();
    if (!this.texts.has(k)) this.texts.set(k, k in this.overrides ? this.overrides[k]! : await this.read(abs));
    return this.texts.get(k) ?? null;
  }

  /** A data: URL for a local file, within the page's budget. */
  async dataUrl(abs: string): Promise<string | null> {
    const k = abs.toLowerCase();
    if (!this.datas.has(k)) {
      const r = await this.readData(abs);
      const url = r ? `data:${r.mime};base64,${r.base64}` : null;
      if (url && url.length <= this.budget) {
        this.budget -= url.length;
        this.datas.set(k, url);
      } else {
        this.datas.set(k, null);
      }
    }
    return this.datas.get(k) ?? null;
  }

  async localUrl(from: string, ref: string): Promise<string | null> {
    const abs = resolveLocalRef(from, ref);
    return abs ? this.dataUrl(abs) : null;
  }

  /** url() images / fonts and @import, relative to the stylesheet's own file. */
  async css(css: string, cssFile: string, depth = 0): Promise<string> {
    let out = await replaceAsync(css, /@import\s+(?:url\(\s*)?(["']?)([^"')\s;]+)\1\s*\)?\s*([^;]*);/gi, async (m) => {
      const abs = resolveLocalRef(cssFile, m[2]!);
      if (!abs || depth >= 3) return null;
      const inner = await this.text(abs);
      if (inner == null) return null;
      const body = await this.css(inner, abs, depth + 1);
      const media = (m[3] ?? "").trim();
      return media ? `@media ${media} {\n${body}\n}` : `/* @import ${m[2]} */\n${body}`;
    });
    out = await replaceAsync(out, /url\(\s*(["']?)([^"')]+)\1\s*\)/gi, async (m) => {
      const url = await this.localUrl(cssFile, m[2]!);
      return url ? `url("${url}")` : null;
    });
    return out;
  }

  /** An ES module with its relative import graph inlined as data: modules. */
  async module(code: string, moduleFile: string, stack: string[] = []): Promise<string> {
    const rewrite = async (spec: string): Promise<string | null> => {
      if (!/^\.\.?\//.test(spec)) return null;
      const abs = resolveLocalRef(moduleFile, spec);
      if (!abs || stack.includes(abs.toLowerCase())) return null;
      const src = await this.text(abs);
      if (src == null) return null;
      const inner = await this.module(src, abs, [...stack, abs.toLowerCase()]);
      const url = `data:text/javascript;base64,${utf8Base64(inner)}`;
      if (url.length > this.budget) return null;
      this.budget -= url.length;
      return url;
    };
    let out = await replaceAsync(code, /(\b(?:import|export)\b[^'"`;]*?\bfrom\s*|\bimport\s*)(["'])([^"']+)\2/g, async (m) => {
      const url = await rewrite(m[3]!);
      return url ? `${m[1]}${m[2]}${url}${m[2]}` : null;
    });
    out = await replaceAsync(out, /\bimport\(\s*(["'])([^"']+)\1\s*\)/g, async (m) => {
      const url = await rewrite(m[2]!);
      return url ? `import(${m[1]}${url}${m[1]})` : null;
    });
    return out;
  }

  /** Files a script loads at runtime (fetch / XHR / img.src / Audio): collected for the shim. */
  async collectRuntime(code: string, pageFile: string): Promise<void> {
    const refs = new Set<string>();
    for (const m of code.matchAll(/\bfetch\(\s*["'`]([^"'`$]+)["'`]/g)) refs.add(m[1]!);
    for (const m of code.matchAll(/\.open\(\s*["'][A-Za-z]+["']\s*,\s*["'`]([^"'`$]+)["'`]/g)) refs.add(m[1]!);
    for (const m of code.matchAll(/["'`]([^"'`\s$()]+\.(?:png|jpe?g|gif|webp|avif|svg|bmp|ico|mp3|wav|ogg|m4a|mp4|webm|json|txt|csv|xml))["'`]/gi)) refs.add(m[1]!);
    for (const ref of refs) {
      const key = ref.replace(/^\.\//, "").replace(/[?#].*$/, "");
      if (this.runtime.has(key)) continue;
      const abs = resolveLocalRef(pageFile, ref);
      if (!abs) continue;
      const ext = (abs.split(".").pop() ?? "").toLowerCase();
      if (TEXTY.test(abs)) {
        const t = await this.text(abs);
        if (t != null && t.length <= this.budget) {
          this.budget -= t.length;
          this.runtime.set(key, { t: MIME_BY_EXT[ext] ?? "text/plain", d: t, b: false });
        }
      } else {
        const url = await this.dataUrl(abs);
        if (url) this.runtime.set(key, { t: url.slice(5, url.indexOf(";")), d: url, b: true });
      }
    }
  }

  runtimeShim(): string {
    if (!this.runtime.size) return "";
    const map = JSON.stringify(Object.fromEntries(this.runtime)).replace(/<\/script/gi, "<\\/script");
    return `<script data-blackbox-preview-shim>
(function () {
  var M = ${map};
  function hit(u) {
    try { u = String(u || ""); } catch (e) { return null; }
    if (/^[a-z][a-z0-9+.-]*:/i.test(u) || u.charAt(0) === "/") return null;
    u = u.replace(/^\\.\\//, "").split(/[?#]/)[0];
    return M[u] ? M[u] : null;
  }
  function asUrl(e) { return e.b ? e.d : "data:" + e.t + ";charset=utf-8," + encodeURIComponent(e.d); }
  var of = window.fetch;
  if (of) window.fetch = function (input, init) {
    var e = hit(typeof input === "string" ? input : input && input.url);
    if (e) return e.b ? of.call(this, e.d) : Promise.resolve(new Response(e.d, { status: 200, headers: { "Content-Type": e.t } }));
    return of.apply(this, arguments);
  };
  var xo = XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open = function (method, url) {
    var e = hit(url), args = Array.prototype.slice.call(arguments);
    if (e) args[1] = asUrl(e);
    return xo.apply(this, args);
  };
  function patchSrc(proto) {
    var d = Object.getOwnPropertyDescriptor(proto, "src");
    if (!d || !d.set) return;
    Object.defineProperty(proto, "src", { configurable: true, enumerable: d.enumerable, get: d.get, set: function (v) { var e = hit(v); d.set.call(this, e ? asUrl(e) : v); } });
  }
  patchSrc(HTMLImageElement.prototype);
  patchSrc(HTMLMediaElement.prototype);
  var sa = Element.prototype.setAttribute;
  Element.prototype.setAttribute = function (n, v) {
    if (String(n).toLowerCase() === "src") { var e = hit(v); if (e) v = asUrl(e); }
    return sa.call(this, n, v);
  };
  var OA = window.Audio;
  if (OA) {
    var A = function (u) { var a = new OA(); if (u !== undefined) a.src = u; return a; };
    A.prototype = OA.prototype;
    window.Audio = A;
  }
})();
</script>`;
  }
}

/**
 * The page with everything it loads from its own folder brought inside it.
 * \`overrides\` holds unsaved editor text by lower-cased absolute path; other
 * files are read from disk. Remote URLs, root-relative and absolute paths,
 * data: URLs and missing files are left exactly as they were.
 */
export async function inlineLocalAssets(
  html: string,
  htmlPath: string,
  overrides: Record<string, string> = {},
  read: TextReader = defaultText,
  readData: DataReader = defaultData,
): Promise<string> {
  const k = new Inliner(overrides, read, readData);
  let out = html;

  // Stylesheets: <link rel="stylesheet" href="local.css"> → <style> (with url() / @import).
  out = await replaceAsync(out, /<link\b[^>]*>/gi, async (m) => {
    const tag = m[0];
    const rel = (attr(tag, "rel") ?? "").toLowerCase();
    const href = attr(tag, "href");
    if (!href) return null;
    if (/\bstylesheet\b/.test(rel)) {
      const abs = resolveLocalRef(htmlPath, href);
      const css = abs ? await k.text(abs) : null;
      if (!abs || css == null) return null;
      const media = attr(tag, "media");
      const body = (await k.css(css, abs)).replace(/<\/style/gi, "<\\/style");
      return `<style data-inlined-from="${abs.replace(/"/g, "")}"${media ? ` media="${media.replace(/"/g, "")}"` : ""}>\n${body}\n</style>`;
    }
    if (/\b(icon|apple-touch-icon|preload|prefetch)\b/.test(rel)) {
      const url = await k.localUrl(htmlPath, href);
      return url ? setAttr(tag, "href", url) : null;
    }
    return null;
  });

  // <style> blocks: url() / @import relative to the page.
  out = await replaceAsync(out, /(<style\b[^>]*>)([\s\S]*?)(<\/style\s*>)/gi, async (m) => {
    if (/data-inlined-from/.test(m[1]!)) return null;
    return `${m[1]}${await k.css(m[2]!, htmlPath)}${m[3]}`;
  });

  // Scripts: classic and module, linked or inline.
  out = await replaceAsync(out, /<script\b([^>]*)>([\s\S]*?)<\/script\s*>/gi, async (m) => {
    const attrs = m[1] ?? "";
    if (/data-blackbox-preview-shim/.test(attrs)) return null;
    const isModule = /\btype\s*=\s*["']?module/i.test(attrs);
    const src = attr(attrs, "src");
    let code: string | null = m[2] ?? "";
    let from = htmlPath;
    let rest = attrs;
    if (src != null) {
      const abs = resolveLocalRef(htmlPath, src);
      code = abs ? await k.text(abs) : null;
      if (!abs || code == null) return null;
      from = abs;
      rest = attrs.replace(/\bsrc\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+)/i, "").replace(/\s+/g, " ").trimEnd();
    }
    await k.collectRuntime(code, htmlPath);
    if (isModule) code = await k.module(code, from);
    if (src == null && !isModule) return null;
    return `<script${rest}>\n${code.replace(/<\/script/gi, "<\\/script")}\n</script>`;
  });

  // Media and images: src / poster / data, and srcset candidates.
  out = await replaceAsync(out, /<(img|source|video|audio|track|input|embed|object|image)\b[^>]*>/gi, async (m) => {
    let tag = m[0];
    for (const name of ["src", "poster", "data", "href", "xlink:href"]) {
      const v = attr(tag, name.replace(":", "\\:"));
      if (!v || (name === "href" && m[1]!.toLowerCase() !== "image")) continue;
      const url = await k.localUrl(htmlPath, v);
      if (url) tag = setAttr(tag, name.replace(":", "\\:"), url);
    }
    const srcset = attr(tag, "srcset");
    if (srcset) {
      const parts = await Promise.all(
        srcset.split(",").map(async (cand) => {
          const [ref, ...desc] = cand.trim().split(/\s+/);
          const url = ref ? await k.localUrl(htmlPath, ref) : null;
          return [url ?? ref, ...desc].join(" ");
        }),
      );
      tag = setAttr(tag, "srcset", parts.join(", "));
    }
    return tag === m[0] ? null : tag;
  });

  // style="…url(…)…" attributes.
  out = await replaceAsync(out, /\bstyle\s*=\s*"([^"]*url\([^"]*)"/gi, async (m) => {
    const css = await k.css(m[1]!.replace(/&quot;/g, '"'), htmlPath);
    return `style="${css.replace(/"/g, "&quot;")}"`;
  });
  out = await replaceAsync(out, /\bstyle\s*=\s*'([^']*url\([^']*)'/gi, async (m) => {
    const css = await k.css(m[1]!, htmlPath);
    return `style='${css.replace(/'/g, "&#39;")}'`;
  });

  // Files scripts load at runtime: one shim at the very start of <head>.
  const shim = k.runtimeShim();
  if (shim) out = /<head\b[^>]*>/i.test(out) ? out.replace(/<head\b[^>]*>/i, (h) => `${h}\n${shim}`) : `${shim}\n${out}`;
  return out;
}

/** Inline the page's local assets, then publish it to the preview window. */
export async function publishPreviewWithAssets(doc: { html: string; path: string }, overrides: Record<string, string> = {}): Promise<void> {
  try {
    localStorage.setItem(LAST_SOURCE_KEY, doc.path);
  } catch {
    /* only live CSS / JS follow-up is lost */
  }
  publishPreview({ html: await inlineLocalAssets(doc.html, doc.path, overrides), path: doc.path });
}

/** The HTML page last sent to the preview (so editing its CSS / JS can refresh it). */
export function lastPreviewSource(): string | null {
  try {
    return localStorage.getItem(LAST_SOURCE_KEY);
  } catch {
    return null;
  }
}
