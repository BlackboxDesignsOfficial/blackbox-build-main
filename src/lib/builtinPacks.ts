/**
 * Built-in training sets, taught into the neurosymbolic memory once per
 * version (written to the app data folder, imported and taught through the
 * same pipeline as any other training set). Recalled by meaning on every send;
 * patterned rules are machine-checked on the files they name.
 *
 * Distilled guidance written for the pipeline, organised by the topics of the
 * coding books the user supplied (not quotations from them):
 *   web-dev-fundamentals       Nixon, Learning PHP, MySQL, JavaScript, CSS & HTML5 (3e);
 *                              HTML5 and CSS3 All-in-One For Dummies (3e), later books
 *   responsive-web-design-2025 Frain, Responsive Web Design with HTML5 and CSS (5e, 2025)
 *   html5-drawing              drawing objects at high quality in code (canvas / SVG / CSS)
 */

import { appDataDir, join } from "@tauri-apps/api/path";
import { isTauri } from "@/lib/api/host";
import { fsCreate, fsWriteText } from "@/lib/api/neuroFs";
import * as ws from "@/lib/api/neuroWorkspace";

type Kind = "rule" | "pattern" | "insight" | "lesson" | "failure";
type Entry = { id: string; type: Kind; content: string; tags: string[]; metadata: Record<string, unknown> };
export type BuiltinPack = { name: string; title: string; source: string; version: number; note: string; entries: Entry[] };

/** [type, "space separated tags", content, extra metadata?] */
type Row = [Kind, string, string, Record<string, unknown>?];

function pack(name: string, title: string, source: string, version: number, sections: Array<[string, Row[]]>): BuiltinPack {
  const entries: Entry[] = [];
  for (const [section, rows] of sections) {
    for (const [type, tags, content, extra] of rows) {
      entries.push({ id: `${name}-${entries.length + 1}`, type, content, tags: tags.split(" ").filter(Boolean), metadata: { source: section, ...(extra ?? {}) } });
    }
  }
  return { name, title, source, version, note: "Distilled guidance in the pipeline's own words, organised by topic; recalled by meaning (BM25 + code synonyms).", entries };
}

/* ------------------------------------------------------------------ */
/* Web development fundamentals (Nixon 3e; For Dummies 3e)             */
/* ------------------------------------------------------------------ */

const WEB = pack("web-dev-fundamentals", "Web development fundamentals", "Nixon, Learning PHP, MySQL, JavaScript, CSS & HTML5 (3e); Harris, HTML5 and CSS3 All-in-One For Dummies (3e)", 3, [
  ["How the web works", [
    ["insight", "http request response server client", "Every page load is a request/response cycle: the browser asks for a URL, the server runs any server-side code (PHP) and returns HTML, then the browser fetches each linked CSS, JS and image as further requests."],
    ["insight", "php javascript server client split", "PHP runs once on the server before the page exists; JavaScript runs in the browser after it arrives. Anything secret or authoritative (prices, permissions, queries) belongs on the server; anything interactive belongs in the browser."],
    ["pattern", "development server wamp lamp localhost", "Develop against a local stack (Apache/nginx + PHP + MySQL, or the PHP built-in server `php -S localhost:8000`) and open pages through http://localhost, never file://, so PHP runs and fetch/XHR behave as in production."],
  ]],
  ["PHP language", [
    ["pattern", "php embed html tags", "PHP code lives between <?php and ?> inside an otherwise ordinary HTML file; a file that is pure PHP should omit the closing ?> so stray whitespace never leaks into the output."],
    ["insight", "php variables types casting", "PHP variables start with $, are loosely typed and convert implicitly ('5' + 3 is 8). Use === and !== to compare value and type, because == treats '0', 0, '' and null as loosely equal."],
    ["pattern", "php strings interpolation heredoc", "Double-quoted strings interpolate variables (\"Hi $name\", \"{$user['name']}\"); single quotes are literal. Heredoc (<<<END) suits multi-line HTML blocks; use sprintf/printf for formatted numbers and padding."],
    ["pattern", "php control flow loops switch", "PHP has if/elseif/else, switch, match (PHP 8, strict and returns a value), while, do...while, for and foreach; prefer foreach for arrays and match over switch when every branch returns a value."],
    ["pattern", "php functions defaults types", "Declare functions with typed parameters, defaults and return types (function total(array $items, float $tax = 0.2): float). Pass by reference (&$x) only when the function must change the caller's variable."],
    ["pattern", "php include require once", "Split shared code into files and pull them in with require_once (fatal if missing, loaded once); include only for optional pieces. Keep configuration and credentials in a file outside the web root."],
    ["pattern", "php oop class constructor visibility", "Model data with classes: typed properties, a constructor (constructor promotion in PHP 8), private/protected state behind public methods, static members for shared data, and interfaces or abstract classes for contracts."],
    ["pattern", "php arrays associative foreach", "PHP arrays are ordered maps: numeric (['a','b']) or associative (['name' => 'Ann']). Iterate with foreach ($arr as $key => $value); nest them for tables; count(), in_array(), array_keys(), array_map(), array_filter(), usort() and explode()/implode() cover most needs."],
    ["pattern", "php date time printf", "Format dates with date('Y-m-d H:i') or DateTime/DateTimeImmutable (timezones, arithmetic via modify/diff); set date_default_timezone_set once. Format money and padding with sprintf('%.2f', $x)."],
    ["pattern", "php files fopen file_get_contents locking", "Read and write files with file_get_contents/file_put_contents (LOCK_EX when several requests may write), or fopen/flock/fclose for streaming; check file_exists first and never build paths from raw user input."],
    ["rule", "php mysql deprecated mysqli pdo", "The old mysql_* functions were removed in PHP 7; use PDO or mysqli with prepared statements.", { pattern: "\\bmysql_(?:query|connect|pconnect|fetch_\\w+|real_escape_string|select_db|num_rows|error|close)\\s*\\(", polarity: "absent", files: "*.php", severity: "error" }],
    ["failure", "php system exec shell injection", "Passing user input to exec(), system(), shell_exec() or backticks lets anyone run commands on the server; avoid shelling out, or whitelist values and wrap arguments with escapeshellarg()."],
  ]],
  ["MySQL and data design", [
    ["insight", "mysql database table row column terms", "A database holds tables; a table has typed columns and rows; a primary key uniquely identifies each row; a foreign key column stores another table's primary key to relate them."],
    ["pattern", "mysql create table types keys", "Choose the narrowest correct types (INT UNSIGNED, DECIMAL for money, VARCHAR(n), TEXT, DATETIME), give every table an AUTO_INCREMENT primary key, use NOT NULL where a value is required, and utf8mb4 so any character (emoji included) fits."],
    ["pattern", "mysql select where order limit", "SELECT columns FROM table WHERE conditions ORDER BY column LIMIT n is the core query; name the columns you need instead of SELECT *, and use LIKE with %, IN (...), BETWEEN and IS NULL for filtering."],
    ["pattern", "mysql insert update delete", "INSERT INTO t (a, b) VALUES (?, ?); UPDATE t SET a = ? WHERE id = ?; DELETE FROM t WHERE id = ?. An UPDATE or DELETE without WHERE changes every row, so always check the WHERE clause first."],
    ["pattern", "mysql index performance explain", "Index the columns used in WHERE, JOIN and ORDER BY (primary keys are indexed automatically); confirm with EXPLAIN that a query uses an index instead of scanning every row."],
    ["pattern", "mysql normalization 1nf 2nf 3nf", "Normalize: one value per cell and no repeating column groups (1NF), every column depends on the whole key (2NF), and on nothing but the key (3NF). Store each fact once and relate tables with keys instead of copying data."],
    ["pattern", "mysql relationships join one many", "One-to-many: put the parent's id in the child table. Many-to-many: a link table holding both ids. Read related data with INNER JOIN (only matches) or LEFT JOIN (keep rows without a match)."],
    ["pattern", "mysql aggregate group by having", "COUNT, SUM, AVG, MIN and MAX summarise rows; GROUP BY makes one result per group; HAVING filters groups after aggregation, while WHERE filters rows before it."],
    ["pattern", "mysql transactions innodb", "Wrap changes that must succeed together (debit plus credit) in a transaction: BEGIN, the statements, then COMMIT, or ROLLBACK on any error. This needs the InnoDB engine."],
    ["pattern", "mysql backup mysqldump", "Back up with mysqldump (structure plus data as SQL) on a schedule and test restoring it; never let a live site's only copy of its data be the live database."],
  ]],
  ["PHP with MySQL, safely", [
    ["pattern", "pdo prepared statements sql injection", "Query through PDO with prepared statements: $st = $pdo->prepare('SELECT * FROM users WHERE email = ?'); $st->execute([$email]). Placeholders keep data out of the SQL text, which is what stops SQL injection."],
    ["failure", "sql injection string concatenation", "Building SQL by concatenating request values (\"... WHERE id = $_GET[id]\") is SQL injection waiting to happen; even escaping by hand is fragile. Use bound parameters every time."],
    ["pattern", "pdo errors exceptions fetch", "Create PDO with ERRMODE_EXCEPTION and FETCH_ASSOC as default options so failures throw instead of silently returning false; fetch rows with fetch() in a loop or fetchAll() for small results."],
    ["pattern", "mysqli prepared bind_param", "With mysqli, use prepare(), bind_param('si', $name, $id), execute() and get_result(); set mysqli_report(MYSQLI_REPORT_ERROR | MYSQLI_REPORT_STRICT) so errors become exceptions."],
  ]],
  ["Forms, validation and errors", [
    ["pattern", "forms get post method action", "Use method=\"post\" for anything that changes data or carries passwords and method=\"get\" for searches and filters that should be bookmarkable. Every control needs a name attribute to be submitted."],
    ["pattern", "php superglobals post sanitize", "Read input from $_POST/$_GET with defaults ($_POST['name'] ?? ''), trim it, validate type and length (filter_var for email, int, URL), and redisplay the form with messages instead of trusting the browser."],
    ["rule", "validation client server both", "Client-side validation (required, pattern, type=email, JavaScript checks) is for user convenience only; always validate again on the server, because requests can be sent without the page."],
    ["pattern", "xss htmlspecialchars output escaping", "Escape every value at output time: htmlspecialchars($v, ENT_QUOTES, 'UTF-8') in HTML, json_encode for JavaScript, urlencode in URLs. In JavaScript, set textContent rather than innerHTML for user text."],
    ["pattern", "javascript validation form submit", "In JavaScript, validate on the form's submit event, call event.preventDefault() when invalid, show the message next to the field (aria-describedby), and use the Constraint Validation API (checkValidity, setCustomValidity)."],
    ["pattern", "javascript errors try catch", "Wrap risky code (parsing JSON, network calls) in try/catch, report errors to the user in plain words, and log details to the console; an uncaught error stops the rest of that script."],
  ]],
  ["Cookies, sessions and authentication", [
    ["pattern", "php sessions session_start", "Call session_start() before any output, keep login state in $_SESSION, call session_regenerate_id(true) after a successful login, and destroy the session completely on logout."],
    ["pattern", "cookies setcookie httponly secure samesite", "Set cookies with expiry, path, Secure, HttpOnly and SameSite=Lax or Strict (setcookie options array). Never store passwords or trusted roles in a cookie; it is user-editable."],
    ["rule", "passwords password_hash verify", "Store passwords only as password_hash($pw, PASSWORD_DEFAULT) and check them with password_verify(); never store plain text, md5 or sha1 hashes, or anything reversible."],
    ["pattern", "csrf token forms", "Protect state-changing forms with a CSRF token: a random value kept in the session, sent in a hidden field, and compared with hash_equals() before acting."],
  ]],
  ["JavaScript language", [
    ["pattern", "javascript let const scope", "Declare with const by default and let when the value changes; avoid var. Both are block-scoped, and const only stops reassignment, not mutation of the object."],
    ["insight", "javascript types equality coercion", "Use === and !== to compare without type coercion; typeof, Array.isArray and Number.isNaN answer type questions reliably; null and undefined are both 'no value'."],
    ["pattern", "javascript functions arrow closures", "Functions are values: declare them, pass them as callbacks, return them. Arrow functions keep the surrounding this; closures let an inner function remember variables of the outer one (counters, factories)."],
    ["pattern", "javascript objects classes", "Group data and behaviour in object literals or classes (constructor, methods, static members, #private fields, extends/super); destructure with const { x, y } = point and copy with spread ({...obj}, [...arr])."],
    ["pattern", "javascript arrays methods", "Prefer array methods to manual loops: map (transform), filter (select), reduce (combine), find/findIndex, some/every, sort with a comparator ((a, b) => a - b), includes, and for...of for plain iteration."],
    ["pattern", "javascript strings template literals", "Build strings with template literals (`${name} has ${n} items`); split/join, slice, trim, padStart, toUpperCase and replaceAll cover common text work; Intl.NumberFormat and Intl.DateTimeFormat format numbers and dates."],
    ["pattern", "javascript modules import export", "Split scripts into ES modules (<script type=\"module\">, export/import); modules are deferred and strict, keep their own scope, and load each file once."],
    ["pattern", "javascript async await promises", "Use async/await for asynchronous work: await fetch(...), try/catch around it, Promise.all for parallel requests. Never block the page with long synchronous loops; split heavy work or move it to a Web Worker."],
  ]],
  ["The DOM and events", [
    ["pattern", "dom queryselector manipulate", "Select with document.querySelector / querySelectorAll, change content with textContent (or carefully built elements), attributes with setAttribute/dataset, and styling by toggling classes via classList instead of setting many inline styles."],
    ["pattern", "dom create elements append", "Create nodes with document.createElement, set their properties, and add them with append/prepend/before/after; build long lists in a DocumentFragment and insert once to avoid repeated layout."],
    ["pattern", "events addeventlistener delegation", "Attach handlers with addEventListener (never inline onclick attributes); for many similar children, listen once on the parent and use event.target.closest(...) (event delegation)."],
    ["pattern", "events load defer domcontentloaded", "Load scripts with defer (or type=module) so they run after the HTML is parsed; listen for DOMContentLoaded only if the script cannot be deferred."],
    ["pattern", "javascript css access style computed", "Read the effective style with getComputedStyle(el); change presentation with classList toggles and CSS custom properties (el.style.setProperty('--x', value)) rather than hard-coding styles in script."],
    ["rule", "javascript document write", "document.write wipes or blocks the page and is unsafe; build DOM nodes or set textContent instead.", { datalog: "no-document-write" }],
  ]],
  ["Ajax, JSON and jQuery", [
    ["pattern", "ajax fetch json", "Load data without reloading the page with fetch(url, { method, headers, body: JSON.stringify(data) }); check response.ok, then await response.json(). This replaces hand-written XMLHttpRequest code."],
    ["pattern", "php json api endpoint", "A PHP endpoint for Ajax sets header('Content-Type: application/json'), reads JSON input with json_decode(file_get_contents('php://input'), true), and replies with echo json_encode($result) and a suitable http_response_code()."],
    ["insight", "jquery legacy vanilla", "jQuery ($(selector), .on, .ajax, .animate) simplified cross-browser DOM work; modern browsers have native equivalents (querySelectorAll, addEventListener, fetch, CSS transitions), so reach for jQuery only in code that already uses it."],
    ["pattern", "loading states ajax ux", "Show a loading indicator while a request runs, disable the button to prevent double submits, and display a readable error with a retry when the request fails."],
  ]],
  ["CSS, layout and sites", [
    ["insight", "css cascade specificity inheritance", "When rules conflict, origin and !important come first, then specificity (ids > classes, attributes and pseudo-classes > elements), then source order. Keep specificity low and use classes so styles stay easy to override."],
    ["insight", "box model content padding border margin", "Each element is a box: content, padding, border and margin. Set box-sizing: border-box globally so width includes padding and border; vertical margins between blocks collapse."],
    ["insight", "css positioning static relative absolute fixed sticky", "position: relative offsets an element and becomes the containing block for absolutely positioned children; absolute leaves the flow; fixed sticks to the viewport; sticky behaves as relative until a scroll threshold."],
    ["pattern", "layout flexbox grid instead of floats", "Use flexbox for one-dimensional rows or columns and CSS Grid for two-dimensional page layouts; floats are only for wrapping text around an image, not for page structure."],
    ["pattern", "navigation menus lists", "Mark up navigation as a <nav> containing a list of links, styled horizontally with flexbox; indicate the current page with aria-current=\"page\" and make the clickable area generous."],
    ["pattern", "multipage site structure includes", "For a multi-page site, keep header, navigation and footer in one shared include (PHP include or a template) so every page stays consistent, and give each page a unique title and description."],
    ["pattern", "site planning content first", "Plan a site from its content and users: list the pages and their purpose, sketch wireframes, define a shared style guide (colors, type, spacing), then build mobile-first templates."],
  ]],
  ["HTML5 platform APIs", [
    ["pattern", "canvas 2d context drawing", "Draw on <canvas> through ctx = canvas.getContext('2d'): paths (beginPath, moveTo, lineTo, arc, bezierCurveTo, closePath, fill, stroke), fillStyle/strokeStyle, gradients, images (drawImage), text (fillText) and transforms (translate, rotate, scale)."],
    ["pattern", "canvas animation requestanimationframe", "Animate canvas with requestAnimationFrame: clear, update positions using the elapsed time (delta) so speed is frame-rate independent, then draw; stop the loop when the canvas is hidden."],
    ["pattern", "audio video html5 element", "Use <video controls> and <audio controls> with several <source> formats (MP4/WebM, MP3/Ogg), captions via <track kind=\"captions\">, and preload=\"none\" or metadata for large media; autoplay only when muted."],
    ["pattern", "geolocation localstorage webworkers", "Other HTML5 APIs: navigator.geolocation (needs user permission and HTTPS), localStorage/sessionStorage for small string data (JSON.stringify objects), IndexedDB for larger data, and Web Workers for heavy computation off the main thread."],
    ["pattern", "drag and drop html5", "Native drag and drop uses draggable=\"true\", dragstart (set dataTransfer data), dragover (call preventDefault to allow dropping) and drop; provide a keyboard alternative for accessibility."],
  ]],
]);

/* ------------------------------------------------------------------ */
/* Responsive Web Design with HTML5 and CSS, 5th ed. (2025)            */
/* ------------------------------------------------------------------ */

const RWD = pack("responsive-web-design-2025", "Responsive web design (2025)", "Frain, Responsive Web Design with HTML5 and CSS, 5th edition (2025)", 3, [
  ["Essentials", [
    ["insight", "responsive design fluid mobile first", "A responsive design is one layout that adapts to any viewport: fluid widths, flexible media, and breakpoints chosen where the content breaks, not at particular device sizes. Start from the small-screen layout and add complexity upward."],
    ["pattern", "viewport meta tag", "Every page needs <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"> or mobile browsers render a zoomed-out desktop page."],
    ["rule", "viewport zoom accessibility", "Never block zooming in the viewport meta tag (user-scalable=no or maximum-scale=1); people with low vision rely on it.", { datalog: "viewport-zoom" }],
    ["insight", "ai assisted coding verify", "AI-generated front-end code still needs a human check: validate the markup, test keyboard use and screen-reader labels, and check the layout at many widths rather than trusting the first result."],
  ]],
  ["HTML markup and accessibility", [
    ["pattern", "html document start lang charset", "Start pages with <!DOCTYPE html>, <html lang=\"…\">, <meta charset=\"utf-8\"> first in the head, the viewport tag, and a unique <title>."],
    ["pattern", "semantic elements landmarks", "Structure pages with landmarks: <header>, <nav>, <main> (once per page), <article> for self-contained content, <section> for themed groups with a heading, <aside> for tangential content, <footer>. They give structure to assistive technology for free."],
    ["pattern", "headings hierarchy outline", "Use one <h1> for the page topic and nest h2 to h6 in order without skipping levels; headings are how screen-reader users skim a page."],
    ["pattern", "text level semantics", "Use text-level elements for meaning, not looks: <strong> for importance, <em> for stress, <mark> for highlights, <time datetime> for dates, <abbr title> for abbreviations, <small> for fine print, <cite> and <q> for quotations."],
    ["pattern", "links buttons anchor", "Use <a href> for navigation and <button> for actions; a whole card can be one link wrapping block content. Never put click handlers on divs: they are not focusable or announced."],
    ["pattern", "wcag aria accessible names", "Follow WCAG: give every control an accessible name (label, aria-label or aria-labelledby), keep color contrast at least 4.5:1 for body text, make focus visible, and prefer native elements over ARIA roles (the first rule of ARIA)."],
    ["pattern", "dialog element modal", "Use the native <dialog> element with showModal() for modals: it traps focus, closes on Esc, renders on the top layer and gets ::backdrop styling."],
    ["pattern", "loading lazy images iframes", "Add loading=\"lazy\" to off-screen images and iframes (never to the hero image) and always set width and height so the browser reserves space and avoids layout shift."],
    ["pattern", "media embed sources", "Offer alternate media sources (<source type> inside <video>/<audio>/<picture>) so each browser picks a format it supports, and include captions or transcripts."],
  ]],
  ["Media and container queries", [
    ["pattern", "media queries syntax ranges", "Write media queries with the range syntax: @media (width >= 48rem) { … }; combine with and, use em/rem breakpoints, and add breakpoints where the content needs them."],
    ["pattern", "media queries user preferences", "Respect user preferences with media features: prefers-reduced-motion (tone down animation), prefers-color-scheme (dark theme), prefers-contrast, plus hover/pointer to adapt interactions to touch or mouse."],
    ["pattern", "container queries container-type", "Container queries let a component respond to its own space: set container-type: inline-size (optionally container-name) on the parent, then @container (width > 30rem) { … }; cqi units size things relative to the container."],
    ["insight", "media vs container queries", "Use media queries for page-level layout and user preferences, container queries for reusable components that appear in sidebars, grids and full-width areas."],
  ]],
  ["Fluid layout and flexbox", [
    ["pattern", "fluid layout proportional percentages", "Convert fixed designs to fluid ones by expressing widths as proportions (target / context = result) or with fr, %, min(), max() and clamp(), and cap line length with max-inline-size around 60 to 75ch."],
    ["pattern", "flexbox container items", "display: flex lays children out on one axis: flex-direction picks the axis, justify-content aligns along it, align-items across it, gap spaces items, and flex: 1 1 0 lets items grow and shrink."],
    ["pattern", "flex wrap responsive", "flex-wrap: wrap plus flex: 1 1 15rem makes card rows that reflow at any width without media queries."],
    ["insight", "flexbox order accessibility", "order and row-reverse change only the visual order, not the reading or tab order; reorder the source when the logical order changes."],
    ["pattern", "inline-flex centering", "Center anything with display: flex (or grid) and place-items: center, or margin: auto on a flex child; inline-flex aligns icons and text inside buttons."],
  ]],
  ["CSS Grid", [
    ["pattern", "grid template columns fr", "display: grid with grid-template-columns (repeat(3, 1fr), minmax(), auto-fit/auto-fill) defines tracks; gap sets gutters; fr shares the remaining space."],
    ["pattern", "grid auto-fit minmax responsive", "grid-template-columns: repeat(auto-fit, minmax(min(100%, 16rem), 1fr)) builds a responsive grid that changes column count without media queries."],
    ["pattern", "grid template areas", "Name regions with grid-template-areas (\"header header\" \"nav main\") and place items with grid-area; rearrange the whole layout per breakpoint by changing only the areas."],
    ["pattern", "grid placement span lines", "Place items explicitly with grid-column / grid-row line numbers or span (grid-column: 1 / -1 spans the full width); auto-placement fills the rest."],
    ["pattern", "subgrid nested alignment", "grid-template-columns: subgrid lets nested elements align to the parent grid's tracks (card titles and footers lining up across a row); display: contents is the older, less accessible workaround."],
  ]],
  ["Modern CSS: nesting, layers, selectors, units", [
    ["pattern", "css nesting ampersand", "Native CSS nesting groups related rules: .card { & h2 { … } &:hover { … } @media (…) { … } }. Keep nesting shallow (two or three levels) so specificity stays low."],
    ["pattern", "cascade layers @layer", "@layer reset, base, components, utilities; sets precedence by layer order instead of specificity: later layers win, and unlayered styles beat all layers. It makes third-party CSS easy to override."],
    ["pattern", "has selector parent", ":has() selects by descendants or following siblings (form:has(:invalid), .card:has(img)); :is() and :where() group selectors, and :where() adds zero specificity."],
    ["pattern", "structural pseudo classes nth", ":nth-child(odd), :nth-child(3n + 1), :nth-last-child(), :first-child, :only-child, :empty and :not() select by position or state without extra classes; :nth-child(… of .selector) filters first."],
    ["pattern", "combinators child sibling", "Combinators: A > B (direct child), A + B (next sibling), A ~ B (any later sibling), A B (descendant). The owl selector * + * spaces stacked elements evenly."],
    ["pattern", "@scope proximity", "@scope (.card) to (.card-content) { … } limits styles to a subtree and stops at a lower boundary, avoiding long selectors and leaks into nested components."],
    ["pattern", "viewport units dvh svh lvh", "Use dvh (dynamic), svh (small) and lvh (large) viewport units instead of vh on mobile, where browser toolbars resize the viewport; min-height: 100dvh fits full-screen sections."],
    ["pattern", "@supports feature queries", "@supports (display: grid) { … } and @supports selector(:has(a)) { … } apply styles only where a feature exists, so new CSS can be used as progressive enhancement."],
    ["pattern", "logical properties", "Use logical properties (margin-inline, padding-block, inset-inline-start, inline-size) so layouts adapt to right-to-left and vertical writing modes."],
  ]],
  ["Web typography", [
    ["pattern", "system font stack", "A system font stack (system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif) renders instantly with no download."],
    ["pattern", "font-face woff2 font-display", "Load web fonts with @font-face in WOFF2, font-display: swap (or optional), preload only the most critical file, and subset fonts to the characters you need."],
    ["pattern", "fluid typography clamp", "Scale type fluidly with clamp(): font-size: clamp(1rem, 0.9rem + 0.5vw, 1.25rem). Keep a rem component so user zoom and font settings still work."],
    ["pattern", "text-wrap balance pretty", "text-wrap: balance evens out headline lines; text-wrap: pretty avoids single-word last lines in paragraphs; text-box trims the space above and below text for exact alignment."],
    ["pattern", "variable fonts axes", "Variable fonts hold many weights and widths in one file; set them with font-weight: 100 900 ranges, font-stretch or font-variation-settings, and animate between them if needed."],
  ]],
  ["CSS color", [
    ["pattern", "color oklch hsl modern", "Prefer oklch() for palettes: perceptually even lightness, wide-gamut colors and easy tints (change only L). hsl() and rgb() use space-separated syntax with an optional / alpha."],
    ["pattern", "color-mix relative colors", "Derive variations instead of hard-coding them: color-mix(in oklch, var(--brand) 70%, white) for tints, and relative syntax oklch(from var(--brand) calc(l - 0.1) c h) for a darker shade."],
    ["pattern", "color fallbacks contrast-color", "Give a fallback declaration before newer color syntax for older browsers; contrast-color() can pick black or white text for a background automatically where supported."],
  ]],
  ["Aesthetics: shadows, gradients, effects", [
    ["pattern", "box-shadow layered realistic", "Layer several soft box-shadows (small and sharp plus large and diffuse) for realistic depth, and use inset shadows for pressed or recessed surfaces; text-shadow adds glow or legibility over images."],
    ["pattern", "gradients linear radial conic", "Backgrounds can stack several gradients: linear-gradient (with angles and color stops), radial-gradient (spots and vignettes), conic-gradient (pie charts, color wheels), and repeating-* for stripes."],
    ["pattern", "filters clip-path mask blend", "filter (blur, brightness, contrast, drop-shadow, grayscale), backdrop-filter for frosted glass, clip-path (polygon, circle, path) for shapes, mask-image for soft fades, and mix-blend-mode for compositing."],
    ["insight", "css effects performance", "Large blurs, heavy box-shadows and filters on big or animated areas are expensive to paint; test on low-end devices and animate only transform and opacity where possible."],
  ]],
  ["Responsive images", [
    ["pattern", "srcset sizes resolution switching", "Serve the right image size with srcset (width descriptors 480w, 960w…) plus sizes describing the layout width (sizes=\"(width > 60rem) 50vw, 100vw\"); the browser picks the best file for the screen."],
    ["pattern", "picture element formats art direction", "Use <picture> with <source type=\"image/avif\"> and <source type=\"image/webp\"> before a JPEG/PNG <img> fallback for modern formats, or with media attributes for art direction (different crops per layout)."],
    ["pattern", "image formats avif webp", "AVIF usually gives the smallest photos, WebP is a widely supported middle ground, and SVG is best for icons and illustrations; always keep alt text and intrinsic width and height on the <img>."],
    ["pattern", "object-fit aspect-ratio", "aspect-ratio: 16 / 9 reserves space and object-fit: cover crops images to fill a box without distortion (object-position chooses the focal point)."],
  ]],
  ["SVG", [
    ["pattern", "svg inline viewbox", "Inline SVG with a viewBox scales crisply at any size and can be styled with CSS (fill: currentColor so icons follow the text color); give meaningful graphics a <title> and role=\"img\"."],
    ["pattern", "svg symbol use sprites", "Define reusable icons once as <symbol id> inside an <svg> sprite and draw them with <use href=\"#id\">."],
    ["pattern", "svg insertion methods", "Insert SVG inline (full CSS and JS control), as <img> (simple and cached, but not styleable), as a CSS background or mask-image (decoration; masks can be recolored with background-color), or with <object> (keeps internal scripts)."],
    ["pattern", "svg optimize", "Optimize exported SVGs (SVGO): remove editor metadata, round coordinates, merge paths; hand-edit simple shapes for small, readable files."],
  ]],
  ["Transitions, transforms and animations", [
    ["pattern", "transitions properties timing", "transition: transform 200ms ease-out, opacity 200ms; animate only what changes and prefer transform and opacity, which skip layout and paint."],
    ["pattern", "transforms 2d 3d", "Transforms move, rotate, scale and skew without affecting layout (translate, rotate, scale properties or the transform function list); 3D needs perspective on the parent and transform-style: preserve-3d."],
    ["pattern", "keyframes animation", "@keyframes plus animation (duration, timing function, iteration-count, direction, fill-mode) runs multi-step motion; pause with animation-play-state and wrap motion in a prefers-reduced-motion query."],
    ["pattern", "starting-style entry transitions", "@starting-style { opacity: 0 } lets elements transition in when they are added or shown (including display: none to block with transition-behavior: allow-discrete); interpolate-size: allow-keywords or calc-size() animates to height: auto."],
  ]],
  ["Custom properties and CSS functions", [
    ["pattern", "custom properties design tokens", "Store design tokens in custom properties on :root (--space-m, --brand, --radius), override them in components or themes, and read them with var(--x, fallback); they cascade and can be changed from JavaScript."],
    ["pattern", "@property typed custom properties", "@property --angle { syntax: '<angle>'; inherits: false; initial-value: 0deg; } registers a typed custom property so it can be animated (rotating gradients, smooth number changes)."],
    ["pattern", "css math functions", "Use calc(), min(), max() and clamp() for fluid sizes, round()/mod() for stepped values, and trigonometric functions (sin, cos) for circular layouts."],
  ]],
  ["Forms", [
    ["pattern", "html5 input types attributes", "Use the specific input types (email, tel, url, number, date, time, range, color, search) and attributes (required, min, max, step, pattern, autocomplete, inputmode) to get the right mobile keyboards and built-in validation."],
    ["pattern", "form labels fieldset", "Every input needs a <label for> (or a wrapping label); group related fields in <fieldset> with a <legend>; put hints in an element referenced by aria-describedby."],
    ["pattern", "styling forms user-invalid accent", "Style forms with :focus-visible, :user-invalid/:user-valid (errors only after interaction), accent-color for checkboxes, radios and ranges, and appearance: none for full custom controls."],
  ]],
  ["Cutting-edge platform features", [
    ["pattern", "popover api", "The popover attribute (popover, popovertarget on a button) creates menus, tooltips and toasts on the top layer with light-dismiss and no JavaScript."],
    ["pattern", "anchor positioning", "CSS anchor positioning tethers an element to another: anchor-name: --btn on the anchor, position-anchor: --btn plus position-area or anchor() on the popup, and position-try-fallbacks to flip it when it would overflow."],
    ["pattern", "scroll driven animations", "animation-timeline: scroll() or view() ties keyframes to scroll position (reading progress bars, reveal-on-scroll) without JavaScript; keep it subtle and respect reduced motion."],
    ["pattern", "view transitions", "View transitions animate between states or pages: document.startViewTransition(() => updateDOM()) for single-page apps, @view-transition { navigation: auto } for multi-page sites, and view-transition-name to morph matching elements."],
    ["pattern", "truncating text line clamp", "Truncate a single line with overflow: hidden; white-space: nowrap; text-overflow: ellipsis, or several lines with line-clamp / -webkit-line-clamp."],
    ["pattern", "horizontal scrolling panels scroll snap", "Horizontal panels use overflow-x: auto with flex or grid auto-flow column, scroll-snap-type: x mandatory on the scroller and scroll-snap-align on items; keep a visible affordance and keyboard access."],
  ]],
]);

/* ------------------------------------------------------------------ */
/* Drawing objects at high quality in code                             */
/* ------------------------------------------------------------------ */

const DRAW = pack("html5-drawing", "Drawing objects at high quality (canvas / SVG / CSS)", "Blackbox Build drawing guidance", 3, [
  ["Method", [
    ["rule", "drawing method parts silhouette light", "Before coding a drawing, note its parts, proportions, materials and one light direction in a short comment (a few lines, not a long plan). Then draw in layers: silhouette, base colors, form shading, details, highlights, and outline last."],
    ["pattern", "drawing reusable functions parameters size", "Write each object as a reusable function, drawThing(ctx, x, y, size, options), with every measurement a fraction of size, so it scales cleanly and takes variants (colors, poses, styles) through options."],
    ["pattern", "drawing back to front painter order", "Draw back to front (painter's algorithm): background, cast shadows, far parts, body, near parts, then effects. Wrap each part in ctx.save()/ctx.restore() so transforms and styles never leak between parts."],
    ["pattern", "drawing bezier curves organic shapes", "Build organic and manufactured curves with bezierCurveTo/quadraticCurveTo (or SVG cubic paths), not just rectangles and circles. Keep paths closed and smooth: matching control-point directions at joins avoid kinks."],
    ["pattern", "drawing level of detail", "Scale detail with size: small sprites need a clear silhouette and two or three tones; large renders get texture, secondary highlights and fine edges. Too much detail at small sizes reads as noise."],
    ["lesson", "drawing check two sizes", "Check a drawing at two sizes and on light and dark backgrounds before calling it done: silhouette readability, edge quality and contrast problems show up immediately."],
  ]],
  ["Crispness and rendering", [
    ["rule", "canvas devicepixelratio crisp hidpi", "Size canvases for the screen's pixel density: canvas.width = cssWidth * devicePixelRatio (same for height), set the CSS size separately, then ctx.scale(dpr, dpr). Otherwise drawings blur on high-DPI displays."],
    ["pattern", "canvas line quality joins", "Smooth line art: lineJoin = 'round', lineCap = 'round', strokes slightly darker than their fill, and lines thinner on far or small details. Offset 1px axis-aligned lines by 0.5px for crisp edges."],
    ["pattern", "canvas clip shading inside silhouette", "Keep shading inside a shape: draw the silhouette path, call ctx.clip(), then paint gradients, folds and texture freely; restore() afterwards. In SVG use clipPath or a mask."],
    ["pattern", "canvas offscreen cache path2d", "Reuse geometry with Path2D objects and cache complex static parts on an offscreen canvas (or OffscreenCanvas), drawing them with drawImage each frame instead of rebuilding paths."],
    ["pattern", "canvas compositing blend modes", "Use globalCompositeOperation for lighting: 'multiply' for shadows and dirt, 'screen' or 'lighter' for glows and highlights, 'source-atop' to paint only on existing pixels (textures on a shape)."],
  ]],
  ["Light, color and materials", [
    ["rule", "drawing single light source consistency", "Pick one light direction (for example top-left) and keep every highlight, shade and cast shadow consistent with it across all parts of the scene."],
    ["pattern", "drawing gradients form shading", "Give surfaces form with gradients instead of flat fills: radial gradients for round forms (offset toward the light), linear gradients for cylinders and planes, and several stops: highlight, light tone, midtone, core shadow, reflected light at the edge."],
    ["pattern", "drawing shadows contact ambient", "Ground objects with a soft contact shadow (a dark, blurred ellipse right under them) and ambient occlusion where parts meet; use shadowBlur/shadowColor (or an SVG feDropShadow filter) for soft drop shadows."],
    ["pattern", "drawing color palette harmony hsl", "Derive tones from one base hue: shadows shift darker, more saturated and slightly cooler; highlights lighter, less saturated and warmer. Outline with a dark version of the fill color, not pure black."],
    ["pattern", "drawing texture noise patterns", "Add material texture subtly: a small noise or pattern canvas via createPattern, at low globalAlpha, clipped to the shape. Texture should be felt more than seen."],
    ["insight", "drawing material cues specular", "Materials read through their highlights: matte surfaces have broad, soft gradients; glossy plastic a sharp white highlight on a saturated color; metal high-contrast bands reflecting the surroundings; glass bright edges with faint fill and things visible through it."],
  ]],
  ["Clothing and fabric", [
    ["rule", "clothing follows body form gravity", "Draw clothing over the body's form and pose: garments wrap around volumes (hems and stripes curve around the body, not straight across) and hang with gravity from support points such as shoulders, waist and hips."],
    ["pattern", "clothing folds tension compression", "Place folds where fabric is stressed: tension folds radiate from pull points (armpits, elbows, knees, buttons), compression folds bunch at bent joints and sleeve ends, hanging folds fall straight below supports. Draw each fold as a tapered curve, shaded on one side and highlighted on the other."],
    ["pattern", "clothing fabric types rendering", "Fabric type changes the shading: cotton has soft, broad gradients and rounded folds; silk and satin have sharp, high-contrast highlights and many thin folds; denim gets a twill texture, top-stitching and worn lighter edges; leather gets glossy streaks and stiff, few folds; knits get ribbing lines at cuffs and hems."],
    ["pattern", "clothing construction details", "Construction details make clothes believable: seams (thin darker lines), dashed top-stitching (setLineDash), hems and cuffs, collars, plackets, buttons with highlights and shadows, zippers, pockets with inner shadow, and belt loops."],
    ["pattern", "clothing patterns follow folds", "Prints on cloth (stripes, plaid, florals) must follow the folds: draw the pattern clipped to the garment and bend or offset it along fold curves, then shade over it with semi-transparent fold shadows."],
    ["pattern", "clothing layering overlap shadows", "Layer garments in wearing order (undershirt, shirt, jacket, accessories); each upper layer casts a soft inner shadow on the layer below where they overlap."],
    ["pattern", "dress up sprites layers anchors", "For dress-up or avatar games, draw every garment as its own layer on the same canvas size and anchor points as the base body (shared origin, same pose), so items composite interchangeably; keep layer order (back hair, body, under, top, outer, hair, accessories) explicit."],
  ]],
  ["Jewelry and gems", [
    ["pattern", "jewelry metal gold silver gradients", "Render metals with high-contrast multi-stop gradients that imitate reflected surroundings: gold runs dark amber to bright yellow to near-white to amber; silver and platinum run cool grays to white with sharp dark bands; rose gold uses warm pinks. Finish with a thin darker edge and tiny bright specular dots."],
    ["pattern", "gems facets brilliance", "Draw cut gems from facets: a polygonal table on top, crown facets around it, pavilion facets below, each facet its own shade of the stone color (light facets toward the light, deep ones away). Add a few white sparkle stars and a faint rainbow fringe on diamonds."],
    ["pattern", "pearls rendering", "Pearls are a radial gradient with an off-center soft highlight, a subtle pink or blue sheen, a slightly darker rim and a small contact shadow; strands touch with slight overlap."],
    ["pattern", "jewelry chains settings", "Draw chains as repeated small links alternating in rotation along a drooping curve (a quadratic curve approximates the catenary); seat stones in visible prongs or bezels that cast small shadows onto the stone."],
    ["insight", "jewelry scale readability", "Jewelry is small relative to the wearer; exaggerate highlights and simplify facets so it still reads, and let the metal's brightest point sit where the light direction says it should."],
  ]],
  ["Cars and vehicles", [
    ["rule", "cars proportions side profile", "Start a car from its side profile and proportions: wheelbase and overhangs first, wheels about a third to two fifths of body height, wheel arches clearing the tires, and the window area (greenhouse) about a third of total height, lower and sleeker for sports cars."],
    ["pattern", "cars body reflections paint", "Car paint reads through reflections: a bright sky band along the upper body, a sharp highlight on the shoulder line running the car's length, darker ground reflection on the lower doors, and a clearcoat white streak at low opacity. Metallic paints add fine noise flakes."],
    ["pattern", "cars wheels detail", "Wheels: a dark tire with a slightly lighter sidewall, a rim built with rotational symmetry (loop over spokes with rotate), a hub, a visible brake disc or caliper behind the spokes, and deep inner shadow; in three-quarter views wheels are ellipses that narrow with angle."],
    ["pattern", "cars glass lights details", "Windows are dark with a diagonal reflection gradient; headlights get a lens gradient with an inner reflector shape and a bright hotspot; add taillights, door seams, handles, mirrors and a grille pattern, then a soft ground shadow under the body."],
    ["insight", "vehicles perspective consistency", "In perspective, all vehicle lines recede toward shared vanishing points; keep wheel ellipses, body lines and window edges consistent with the same viewpoint."],
  ]],
  ["Other common subjects", [
    ["pattern", "characters faces proportions", "Faces: eyes sit about halfway down the head, about one eye-width apart; eyes get an iris gradient, a pupil, a white catchlight and a lid shadow; skin uses warm midtones with cooler shadows and blush on cheeks and nose."],
    ["pattern", "hair rendering strands", "Hair is drawn as large clumped shapes first, then a few strand strokes following the flow, and a highlight band that curves around the head's form; avoid drawing every strand."],
    ["pattern", "plants leaves organic", "Leaves: a bezier outline, a central vein with side veins, lighter toward the tip, slight color variation per leaf, and random-but-seeded rotation and size so foliage does not look stamped."],
    ["pattern", "glass water transparency", "Glass and water: low-opacity fill, strong bright edge highlights, a darker edge on the shadow side, and things behind them distorted or tinted; water adds a light gradient band and ripple highlights."],
    ["pattern", "fire glow effects additive", "Glow, fire and magic: radial gradients from white core to saturated color to transparent, drawn with 'lighter' compositing and shadowBlur; animate size and alpha with gentle noise."],
    ["pattern", "wood stone metal textures", "Wood: base gradient plus wavy grain lines and knots; stone: noise-textured gray with darker cracks and lighter top edges; brushed metal: fine parallel streaks with a broad reflection band."],
    ["pattern", "buildings perspective windows", "Buildings: establish the horizon and vanishing points, keep window grids aligned to them, shade one face darker than the other, and add a lit-window pattern and ambient occlusion at the base for night scenes."],
    ["pattern", "animation easing motion quality", "Animate with requestAnimationFrame and elapsed time; ease in and out instead of moving linearly, follow arcs for natural motion, and add squash and stretch or a small overshoot for liveliness."],
  ]],
  ["SVG and CSS art", [
    ["pattern", "svg defs gradients filters", "In SVG, define gradients, patterns and filters once in <defs> (linearGradient/radialGradient with gradientUnits, feGaussianBlur for soft shadows, feSpecularLighting or feTurbulence for texture) and reference them by id; build objects from grouped <path>s with stroke-linejoin=\"round\"."],
    ["pattern", "css art shapes", "CSS-only drawing uses layered gradients, border-radius blobs, box-shadow stacks and clip-path polygons on a few elements; it suits icons, UI ornaments and simple illustrations, while detailed objects belong in SVG or canvas."],
  ]],
]);

export const BUILTIN_PACKS: BuiltinPack[] = [WEB, RWD, DRAW];

/** Write, import and teach each built-in pack once per version. */
export async function installBuiltinPacks(): Promise<string> {
  if (!isTauri()) return "";
  const dir = await join(await appDataDir(), "packs");
  try {
    await fsCreate(dir, true);
  } catch {
    /* already there */
  }
  const taught: string[] = [];
  for (const p of BUILTIN_PACKS) {
    const flag = `blackbox-build.builtin-pack.${p.name}`;
    try {
      if (localStorage.getItem(flag) === String(p.version)) continue;
      const file = await join(dir, `${p.name}.json`);
      await fsWriteText(file, JSON.stringify(p, null, 1), undefined, true);
      for (const imported of await ws.packImport(file)) await ws.packTeach(imported.name);
      localStorage.setItem(flag, String(p.version));
      taught.push(`${p.title} (${p.entries.length})`);
    } catch {
      /* retried next time the workspace opens */
    }
  }
  return taught.length ? `Built-in training sets taught: ${taught.join(", ")}` : "";
}
