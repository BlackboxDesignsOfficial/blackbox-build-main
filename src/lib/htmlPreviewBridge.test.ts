import { describe, expect, it } from "vitest";
import { inlineLocalAssets, resolveLocalRef } from "./htmlPreviewBridge";

const disk: Record<string, string> = {
  "C:\\os\\css\\theme.css": "body { background: navy; }",
  "C:\\os\\kernel.js": "function boot() { document.title = 'booted'; }\nconst s = '</script>';",
  "C:\\shared\\util.js": "window.util = 1;",
};
const read = async (abs: string) => disk[abs] ?? null;

const PAGE = `<!DOCTYPE html>
<html>
<head>
  <link rel="stylesheet" href="css/theme.css" media="screen">
  <link rel="icon" href="icon.png">
  <link rel="stylesheet" href="https://cdn.example.com/x.css">
</head>
<body>
  <script src="kernel.js" defer></script>
  <script src="../shared/util.js"></script>
  <script src="missing.js"></script>
  <script src="/root.js"></script>
  <script>inline();</script>
</body>
</html>`;

describe("live preview: the page's local CSS / JS", () => {
  it("resolves relative references against the page's folder only", () => {
    expect(resolveLocalRef("C:\\os\\index.html", "css/theme.css")).toBe("C:\\os\\css\\theme.css");
    expect(resolveLocalRef("C:\\os\\index.html", "./kernel.js?v=2#x")).toBe("C:\\os\\kernel.js");
    expect(resolveLocalRef("C:\\os\\index.html", "../shared/util.js")).toBe("C:\\shared\\util.js");
    expect(resolveLocalRef("C:\\os\\index.html", "https://cdn.example.com/x.css")).toBeNull();
    expect(resolveLocalRef("C:\\os\\index.html", "//cdn.example.com/x.js")).toBeNull();
    expect(resolveLocalRef("C:\\os\\index.html", "/root.js")).toBeNull();
    expect(resolveLocalRef("C:\\os\\index.html", "data:text/css,body{}")).toBeNull();
  });

  it("inlines linked stylesheets and scripts, leaving everything else as it was", async () => {
    const out = await inlineLocalAssets(PAGE, "C:\\os\\index.html", {}, read);
    expect(out).toContain('<style data-inlined-from="C:\\os\\css\\theme.css" media="screen">\nbody { background: navy; }\n</style>');
    expect(out).toContain("<script defer>\nfunction boot()");
    expect(out).toContain("const s = '<\\/script>';");
    expect(out).toContain("<script>\nwindow.util = 1;\n</script>");
    expect(out).toContain('<link rel="icon" href="icon.png">');
    expect(out).toContain('<link rel="stylesheet" href="https://cdn.example.com/x.css">');
    expect(out).toContain('<script src="missing.js"></script>');
    expect(out).toContain('<script src="/root.js"></script>');
    expect(out).toContain("<script>inline();</script>");
  });

  it("uses unsaved editor text over the file on disk", async () => {
    const out = await inlineLocalAssets(PAGE, "C:\\os\\index.html", { "c:\\os\\css\\theme.css": "body { background: red; }" }, read);
    expect(out).toContain("body { background: red; }");
    expect(out).not.toContain("navy");
  });
});

describe("live preview: images, fonts, media, CSS url(), modules and runtime files", () => {
  const files: Record<string, string> = {
    "C:\\game\\css\\ui.css": '@import "base.css";\n.logo { background: url(../img/logo.png); }\n@font-face { font-family: Pix; src: url("../fonts/pix.woff2"); }',
    "C:\\game\\css\\base.css": "body { margin: 0; }",
    "C:\\game\\js\\main.js": 'import { boot } from "./engine.js";\nboot();',
    "C:\\game\\js\\engine.js": 'import "./util.js";\nexport function boot() {}',
    "C:\\game\\js\\util.js": "window.ready = true;",
    "C:\\game\\game.js": 'const hero = new Image(); hero.src = "img/hero.png";\nfetch("data/level.json").then((r) => r.json());',
    "C:\\game\\data\\level.json": '{"size": 3}',
  };
  const bin: Record<string, string> = {
    "C:\\game\\img\\logo.png": "TE9HTw==",
    "C:\\game\\img\\hero.png": "SEVSTw==",
    "C:\\game\\img\\a@2x.png": "QTJY",
    "C:\\game\\fonts\\pix.woff2": "Rk9OVA==",
    "C:\\game\\media\\poster.jpg": "UE9TVEVS",
  };
  const read = async (abs: string) => files[abs] ?? null;
  const readData = async (abs: string) => (bin[abs] ? { mime: abs.endsWith(".woff2") ? "font/woff2" : abs.endsWith(".jpg") ? "image/jpeg" : "image/png", base64: bin[abs]! } : null);

  const PAGE = `<!DOCTYPE html>
<html><head>
<link rel="stylesheet" href="css/ui.css">
<link rel="icon" href="img/logo.png">
</head><body>
<img src="img/logo.png" srcset="img/logo.png 1x, img/a@2x.png 2x" alt="Logo">
<video poster="media/poster.jpg" src="https://cdn.example.com/v.mp4"></video>
<div style="background: url('img/hero.png')"></div>
<img src="img/missing.png" alt="">
<script type="module" src="js/main.js"></script>
<script src="game.js"></script>
</body></html>`;

  it("brings every local asset inside the page", async () => {
    const out = await inlineLocalAssets(PAGE, "C:\\game\\index.html", {}, read, readData);
    // CSS from its own folder, @import inlined, fonts and images as data URLs
    expect(out).toContain("body { margin: 0; }");
    expect(out).toContain('url("data:image/png;base64,TE9HTw==")');
    expect(out).toContain('url("data:font/woff2;base64,Rk9OVA==")');
    // icon, img, srcset (descriptors kept), poster; remote src left alone
    expect(out).toContain('<link rel="icon" href="data:image/png;base64,TE9HTw==">');
    expect(out).toContain('<img src="data:image/png;base64,TE9HTw==" srcset="data:image/png;base64,TE9HTw== 1x, data:image/png;base64,QTJY 2x" alt="Logo">');
    expect(out).toContain('poster="data:image/jpeg;base64,UE9TVEVS" src="https://cdn.example.com/v.mp4"');
    // style="" url()
    expect(out).toContain("url(&quot;data:image/png;base64,SEVSTw==&quot;)");
    // missing file untouched
    expect(out).toContain('<img src="img/missing.png" alt="">');
    // module graph inlined (two levels) as data: modules
    expect(out).toMatch(/<script type="module">\nimport \{ boot \} from "data:text\/javascript;base64,[A-Za-z0-9+/=]+";\nboot\(\);\n<\/script>/);
    // runtime files for the canvas game: shim at the start of <head>
    expect(out).toMatch(/<head>\n<script data-blackbox-preview-shim>/);
    expect(out).toContain('"img/hero.png":{"t":"image/png","d":"data:image/png;base64,SEVSTw==","b":true}');
    expect(out).toContain('"data/level.json":{"t":"application/json","d":"{\\"size\\": 3}","b":false}');
  });

  it("decodes the inlined module graph back to the original modules", async () => {
    const out = await inlineLocalAssets(PAGE, "C:\\game\\index.html", {}, read, readData);
    const engineUrl = /from "data:text\/javascript;base64,([A-Za-z0-9+/=]+)"/.exec(out)![1]!;
    const engine = new TextDecoder().decode(Uint8Array.from(atob(engineUrl), (c) => c.charCodeAt(0)));
    expect(engine).toMatch(/^import "data:text\/javascript;base64,[A-Za-z0-9+/=]+";\nexport function boot\(\) \{\}$/);
  });
});
