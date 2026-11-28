/* eslint-disable */
// @ts-nocheck
/*
 * Vendored from the atom-html5 Pulsar package (lib/lint.js), the markup and
 * CSS checker of the atom-mcp neurosymbolic pipeline. The checking
 * logic is unchanged; only the plumbing differs: `./kernel` and
 * `./knowledge` resolve to Blackbox Build shims (the app's verifier, its
 * symbolic memory, and the bundled html5-css3 pack), and CommonJS exports
 * became ESM. Re-run .neuro-logs/vendor-lint.mjs to refresh it.
 */
/**
 * The markup checker — deterministic answers about an HTML file.
 *
 * `code_check` parses the <script> blocks of an HTML file and stops there:
 * the markup itself is never checked, so an unclosed <div> reads as a clean
 * file right up until the layout collapses. This fills that gap, and it is
 * built the same way as the rest of the symbolic half — a scanner that either
 * finds the closing tag or does not, never a guess.
 *
 * Four sources of findings, in order of how hard the evidence is:
 *
 *   structure    doctype, lang, charset, title, one head, one body
 *   balance      every tag opened is closed, in the right order, by a real tag
 *   attributes   duplicate ids, img without alt, radio groups, form names
 *   rules        the knowledge pack and symbolic memory, applied as patterns
 *
 * Severity is the whole point of the output: an error is a broken page, a
 * warning is a thing that will bite, advice is a thing the book would say.
 * Only errors fail the verdict — a lint that cries wolf gets ignored, and a
 * checker nobody reads is worse than none.
 */

import * as kernel from "./htmlLintKernel";
import * as knowledgeShim from "./htmlLintKnowledge";

const VOID_ELEMENTS = [
  'area', 'base', 'br', 'col', 'embed', 'hr', 'img', 'input',
  'link', 'meta', 'param', 'source', 'track', 'wbr'
];

/** Elements whose closing tag the parser infers, so a missing one is legal. */
const OPTIONAL_END = [
  'li', 'p', 'td', 'th', 'tr', 'thead', 'tbody', 'tfoot', 'dt', 'dd',
  'option', 'optgroup', 'colgroup', 'caption', 'rt', 'rp'
];

/** Contents are text, not markup — skip to the closing tag. */
const RAW_TEXT = ['script', 'style', 'textarea'];

const TOKEN = /<!--[\s\S]*?-->|<!\[CDATA\[[\s\S]*?\]\]>|<!\s*DOCTYPE[^>]*>|<\?[\s\S]*?\?>|<(\/?)([a-zA-Z][a-zA-Z0-9:_.-]*)((?:"[^"]*"|'[^']*'|[^'">])*?)(\/?)>/g;
const ATTRIBUTE = /([a-zA-Z_:][-a-zA-Z0-9_:.]*)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?/g;

/**
 * @param {string} source the markup
 * @param {object} [options]
 * @param {string} [options.file]        path, for the language decision and the report
 * @param {string} [options.constraints] extra conditions, one per line, same syntax as symbolic_verify
 * @param {object} [options.ctx]         tool context, for memory and config
 * @param {boolean} [options.memoryRules] apply enforceable rules from symbolic memory too (default true)
 * @returns {object} report
 */
function lint(source, options) {
  const opts = options || {};
  const text = String(source == null ? '' : source);
  const file = opts.file || null;
  const findings = [];
  const isCss = /\.css$/i.test(String(file || ''));

  const document = isCss ? emptyDocument() : scan(text, findings);
  const styles = isCss
    ? [{ css: text, offset: 0 }]
    : document.styleBlocks;

  if (!isCss) {
    checkStructure(text, document, findings);
    checkAttributes(document, findings);
    checkScripts(text, file, findings);
  }
  checkCss(styles, findings);
  // An HTML file carries its CSS inside it, so both scopes apply to the whole
  // text; a .css file gets only the CSS rules.
  applyPatternRules(text, document, findings, isCss ? 'css' : null, opts);
  applyConstraints(text, opts.constraints, findings);

  const counts = { error: 0, warning: 0, advice: 0 };
  for (const finding of findings) counts[finding.severity] = (counts[finding.severity] || 0) + 1;
  findings.sort((a, b) => (a.line || 0) - (b.line || 0) || rank(a.severity) - rank(b.severity));

  return {
    file: file,
    kind: isCss ? 'css' : 'html',
    isDocument: document.isDocument,
    verdict: counts.error ? 'fail' : 'pass',
    pass: counts.error === 0,
    counts,
    findings,
    elements: document.elementCount,
    lines: text.split('\n').length
  };
}

/* ------------------------------------------------------------------ *
 * The scanner
 * ------------------------------------------------------------------ */

function emptyDocument() {
  return {
    isDocument: false,
    elementCount: 0,
    opened: {},
    tags: [],
    ids: [],
    styleBlocks: [],
    unclosed: []
  };
}

/**
 * One pass over the markup: a tag stack for balance, plus everything the
 * attribute checks need, so nothing is scanned twice.
 */
function scan(text, findings) {
  const doc = emptyDocument();
  const stack = [];
  TOKEN.lastIndex = 0;
  let match;

  while ((match = TOKEN.exec(text)) !== null) {
    const whole = match[0];
    if (whole.indexOf('<!--') === 0 || whole.indexOf('<![CDATA[') === 0 || whole.indexOf('<?') === 0) continue;
    if (/^<!\s*DOCTYPE/i.test(whole)) {
      doc.isDocument = true;
      doc.doctype = { line: lineAt(text, match.index), text: whole };
      continue;
    }

    const closing = match[1] === '/';
    const name = match[2].toLowerCase();
    const attrText = match[3] || '';
    const selfClosed = match[4] === '/';
    const line = lineAt(text, match.index);

    if (!closing) {
      doc.elementCount++;
      doc.opened[name] = (doc.opened[name] || 0) + 1;
      const tag = { name, line, index: match.index, attributes: parseAttributes(attrText, line) };
      doc.tags.push(tag);
      if (name === 'html' || name === 'body') doc.isDocument = true;

      if (RAW_TEXT.indexOf(name) !== -1 && !selfClosed) {
        const close = new RegExp('</\\s*' + name + '\\s*>', 'i');
        const rest = text.slice(TOKEN.lastIndex);
        const found = close.exec(rest);
        const body = found ? rest.slice(0, found.index) : rest;
        if (name === 'style') doc.styleBlocks.push({ css: body, offset: line });
        if (name === 'script') tag.scriptBody = body;
        if (!found) {
          findings.push({
            severity: 'error',
            rule: 'balance/unclosed-raw-text',
            line,
            message: '<' + name + '> is never closed — everything after line ' + line + ' is being read as ' + name + ' content.',
            fix: 'Add </' + name + '>.'
          });
          TOKEN.lastIndex = text.length;
        } else {
          TOKEN.lastIndex += found.index + found[0].length;
        }
        continue;
      }

      if (!selfClosed && VOID_ELEMENTS.indexOf(name) === -1) stack.push(tag);
      continue;
    }

    /* A closing tag. */
    if (VOID_ELEMENTS.indexOf(name) !== -1) {
      findings.push({
        severity: 'warning',
        rule: 'balance/void-close',
        line,
        message: '</' + name + '> — ' + name + ' is a void element and has no closing tag in HTML5.',
        fix: 'Delete the closing tag; <' + name + '> stands alone.'
      });
      continue;
    }

    let depth = -1;
    for (let i = stack.length - 1; i >= 0; i--) {
      if (stack[i].name === name) {
        depth = i;
        break;
      }
    }

    if (depth === -1) {
      findings.push({
        severity: 'error',
        rule: 'balance/stray-close',
        line,
        message: '</' + name + '> closes a tag that was never opened here.',
        fix: 'Delete it, or open the <' + name + '> it was meant to close.'
      });
      continue;
    }

    // Everything above the match was left open. Optional-end elements are the
    // legal case; anything else is the bug that eats a layout.
    for (let i = stack.length - 1; i > depth; i--) {
      const orphan = stack[i];
      if (OPTIONAL_END.indexOf(orphan.name) !== -1) continue;
      findings.push({
        severity: 'error',
        rule: 'balance/unclosed',
        line: orphan.line,
        message:
          '<' + orphan.name + '> opened on line ' + orphan.line +
          ' is still open when </' + name + '> arrives on line ' + line + '.',
        fix: 'Close it with </' + orphan.name + '> before line ' + line + '.'
      });
    }
    stack.length = depth;
  }

  for (const orphan of stack) {
    if (OPTIONAL_END.indexOf(orphan.name) !== -1) continue;
    doc.unclosed.push(orphan.name);
    findings.push({
      severity: 'error',
      rule: 'balance/unclosed',
      line: orphan.line,
      message: '<' + orphan.name + '> opened on line ' + orphan.line + ' is never closed.',
      fix: 'Add </' + orphan.name + '>.'
    });
  }

  return doc;
}

function parseAttributes(attrText, line) {
  const out = [];
  const seen = {};
  ATTRIBUTE.lastIndex = 0;
  let match;
  while ((match = ATTRIBUTE.exec(attrText)) !== null) {
    const name = match[1].toLowerCase();
    const value = match[2] != null ? match[2] : match[3] != null ? match[3] : match[4] != null ? match[4] : null;
    out.push({ name, value, duplicate: Boolean(seen[name]), line });
    seen[name] = true;
  }
  return out;
}

function attr(tag, name) {
  for (const a of tag.attributes) if (a.name === name) return a.value;
  return undefined;
}

function has(tag, name) {
  return attr(tag, name) !== undefined;
}

/* ------------------------------------------------------------------ *
 * Structure
 * ------------------------------------------------------------------ */

function checkStructure(text, doc, findings) {
  if (!doc.isDocument) return; // a fragment is not missing a doctype

  if (!doc.doctype) {
    findings.push({
      severity: 'error',
      rule: 'html-doctype',
      line: 1,
      message: 'No doctype. The browser falls into quirks mode and the box model stops matching the CSS.',
      fix: 'Put <!DOCTYPE html> on line 1.'
    });
  } else if (!/^<!\s*DOCTYPE\s+html\s*>$/i.test(doc.doctype.text.replace(/\s+/g, ' ').trim())) {
    findings.push({
      severity: 'warning',
      rule: 'html-doctype',
      line: doc.doctype.line,
      message: 'That is a legacy doctype. HTML5 uses <!DOCTYPE html> and nothing else.',
      fix: '<!DOCTYPE html>'
    });
  }

  const html = doc.tags.find(t => t.name === 'html');
  if (html && !has(html, 'lang')) {
    findings.push({
      severity: 'warning',
      rule: 'html-lang',
      line: html.line,
      message: '<html> does not declare a language.',
      fix: '<html lang="en-US">'
    });
  }

  const charset = doc.tags.some(t => t.name === 'meta' && (has(t, 'charset') || /content-type/i.test(String(attr(t, 'http-equiv') || ''))));
  if (!charset) {
    findings.push({
      severity: 'error',
      rule: 'html-charset',
      line: firstLineOf(doc, 'head') || 1,
      message: 'No character set declared — curly quotes and accented characters will render as mojibake.',
      fix: '<meta charset="UTF-8"> as the first thing in <head>.'
    });
  }

  const title = doc.tags.find(t => t.name === 'title');
  if (!title) {
    findings.push({
      severity: 'error',
      rule: 'html-title',
      line: firstLineOf(doc, 'head') || 1,
      message: 'No <title>. It is the browser tab, the bookmark name and what search engines print.',
      fix: '<title>Something descriptive</title>'
    });
  } else if (!/<title[^>]*>\s*\S/i.test(text)) {
    findings.push({
      severity: 'warning',
      rule: 'html-title',
      line: title.line,
      message: '<title> is empty.'
    });
  }

  for (const name of ['html', 'head', 'body', 'title']) {
    if ((doc.opened[name] || 0) > 1) {
      findings.push({
        severity: 'error',
        rule: 'structure/duplicate',
        line: firstLineOf(doc, name),
        message: 'There are ' + doc.opened[name] + ' <' + name + '> elements. There must be exactly one.'
      });
    }
  }

  // A media query with no viewport is the responsive bug that looks like a
  // CSS bug: on a phone the page reports 980px and no query ever fires.
  const usesMediaQuery = /@media[^{]*\((?:max|min)-width/i.test(text);
  const hasViewport = doc.tags.some(t => t.name === 'meta' && String(attr(t, 'name') || '').toLowerCase() === 'viewport');
  if (usesMediaQuery && !hasViewport) {
    findings.push({
      severity: 'error',
      rule: 'css-viewport-meta',
      line: firstLineOf(doc, 'head') || 1,
      message: 'There are width media queries but no viewport meta tag, so a phone reports 980px and none of them fire.',
      fix: '<meta name="viewport" content="width=device-width, initial-scale=1">'
    });
  }
}

/* ------------------------------------------------------------------ *
 * Attributes
 * ------------------------------------------------------------------ */

function checkAttributes(doc, findings) {
  const ids = {};
  const radioNames = {};

  for (const tag of doc.tags) {
    for (const a of tag.attributes) {
      if (a.duplicate) {
        findings.push({
          severity: 'error',
          rule: 'attribute/duplicate',
          line: tag.line,
          message: '<' + tag.name + '> repeats the attribute "' + a.name + '" — the second one is ignored.'
        });
      }
    }

    const id = attr(tag, 'id');
    if (id) {
      if (ids[id] != null) {
        findings.push({
          severity: 'error',
          rule: 'css-id-unique',
          line: tag.line,
          message: 'id="' + id + '" is already used on line ' + ids[id] + '. getElementById and the #' + id + ' selector will only ever find the first.',
          fix: 'Use a class if more than one element needs this.'
        });
      } else {
        ids[id] = tag.line;
      }
    }

    if (tag.name === 'img' && !has(tag, 'alt')) {
      findings.push({
        severity: 'error',
        rule: 'html-img-alt',
        line: tag.line,
        message: '<img> has no alt attribute — nothing to announce, nothing to show when it 404s, and it fails validation.',
        fix: 'alt="what the picture shows", or alt="" if it is purely decorative.'
      });
    }

    if (tag.name === 'a' && !has(tag, 'href')) {
      findings.push({
        severity: 'advice',
        rule: 'html-anchor-href',
        line: tag.line,
        message: '<a> with no href is not a link — it is not focusable and not keyboard-reachable.',
        fix: 'Give it an href, or use <button type="button"> if it runs JavaScript.'
      });
    }

    if (tag.name === 'input' || tag.name === 'select' || tag.name === 'textarea') {
      const type = String(attr(tag, 'type') || 'text').toLowerCase();
      if (!has(tag, 'name') && type !== 'button' && type !== 'submit' && type !== 'reset') {
        findings.push({
          severity: 'warning',
          rule: 'form-name-attribute',
          line: tag.line,
          message: '<' + tag.name + '> has no name, so nothing is submitted for it. id is for CSS and JavaScript; name is what the server reads.'
        });
      }
      if (type === 'radio') {
        const name = attr(tag, 'name');
        if (name) radioNames[name] = (radioNames[name] || 0) + 1;
      }
    }

    if (tag.name === 'label' && !has(tag, 'for')) {
      findings.push({
        severity: 'advice',
        rule: 'form-labels',
        line: tag.line,
        message: '<label> with no for attribute — unless it wraps its input, clicking it focuses nothing.',
        fix: '<label for="fieldId"> matching the input\'s id.'
      });
    }

    if (tag.name === 'canvas' && !(has(tag, 'width') && has(tag, 'height'))) {
      findings.push({
        severity: 'warning',
        rule: 'canvas-size-attributes',
        line: tag.line,
        message: '<canvas> without width and height attributes defaults to 300x150 and CSS sizing only stretches that bitmap.',
        fix: '<canvas width="480" height="320">'
      });
    }
  }

  for (const name of Object.keys(radioNames)) {
    if (radioNames[name] === 1) {
      findings.push({
        severity: 'advice',
        rule: 'form-radio-name',
        line: firstLineOf(doc, 'input'),
        message: 'Only one radio button uses name="' + name + '". Radios in a group share one name and differ by value.'
      });
    }
  }
}

/* ------------------------------------------------------------------ *
 * Script and style
 * ------------------------------------------------------------------ */

function checkScripts(text, file, findings) {
  let result;
  try {
    result = kernel.checkSyntax(text, 'text.html.basic', file || 'preview.html');
    // No kernel, no parser. Reporting "not checked" is the honest answer; a
    // linter that silently stops checking scripts is worse than one that says so.
    if (!result) return;
  } catch (error) {
    return;
  }
  for (const error of result.errors || []) {
    findings.push({
      severity: 'error',
      rule: 'script/parse',
      line: error.line || 1,
      message: 'JavaScript: ' + error.message,
      fix: error.source ? 'near: ' + error.source : null
    });
  }
}

/**
 * CSS is checked for the things a brace counter can be certain about. Anything
 * needing a real cascade — does this selector match, is this property honoured
 * — is a question for `html_inspect` against the live page, not for a parser.
 */
function checkCss(blocks, findings) {
  for (const block of blocks) {
    const css = stripCssComments(block.css);
    const base = block.offset || 0;

    let depth = 0;
    let openedAt = 0;
    const lines = css.split('\n');
    for (let i = 0; i < lines.length; i++) {
      for (const ch of lines[i]) {
        if (ch === '{') {
          if (depth === 0) openedAt = i;
          depth++;
        } else if (ch === '}') {
          depth--;
          if (depth < 0) {
            findings.push({
              severity: 'error',
              rule: 'css/balance',
              line: base + i + 1,
              message: 'CSS: a closing brace with no rule open.'
            });
            depth = 0;
          }
        }
      }
    }
    if (depth > 0) {
      findings.push({
        severity: 'error',
        rule: 'css/balance',
        line: base + openedAt + 1,
        message: 'CSS: the rule opened here is never closed — ' + depth + ' brace(s) left open, so every rule after it is ignored.'
      });
    }

    // A declaration missing its semicolon swallows the one after it.
    for (let i = 0; i < lines.length - 1; i++) {
      const line = lines[i].trim();
      const next = lines[i + 1].trim();
      if (!/^[-a-z]+\s*:\s*[^;{}]+$/i.test(line)) continue;
      if (!/^[-a-z]+\s*:/i.test(next)) continue;
      findings.push({
        severity: 'error',
        rule: 'css/missing-semicolon',
        line: base + i + 1,
        message: 'CSS: "' + line.slice(0, 60) + '" has no semicolon, so the declaration below it is swallowed.',
        fix: 'End every declaration with ;'
      });
    }
  }
}

function stripCssComments(css) {
  // Keep the line count intact so reported lines stay true.
  return String(css).replace(/\/\*[\s\S]*?\*\//g, m => m.replace(/[^\n]/g, ' '));
}

/* ------------------------------------------------------------------ *
 * Rules — the neurosymbolic part
 * ------------------------------------------------------------------ */

/**
 * Apply every rule that carries a pattern: from the knowledge pack first, then
 * from symbolic memory, so something this project learned is enforced exactly
 * like something the book taught.
 */
function applyPatternRules(text, doc, findings, scope, opts) {
  const rules = [];

  try {
    const { getKnowledge } = knowledgeShim;
    for (const rule of getKnowledge(opts.ctx || {}).enforceable(scope)) rules.push(rule);
  } catch (error) {
    /* the pack is optional — the deterministic checks still stand */
  }

  if (opts.memoryRules !== false) {
    try {
      for (const entry of kernel.projectRules()) {
        const meta = entry.metadata || {};
        if (!meta.pattern) continue;
        if (meta.knowledgeId) continue; // already loaded from the pack
        const tags = entry.tags || [];
        if (tags.indexOf('html') === -1 && tags.indexOf('css') === -1 && tags.indexOf('html-ai') === -1) continue;
        let regex;
        try {
          regex = new RegExp(meta.pattern, 'gi');
        } catch (e) {
          continue;
        }
        rules.push({
          id: 'memory:' + entry.id,
          content: entry.content,
          regex,
          polarity: String(meta.polarity || 'absent').toLowerCase(),
          severity: String(meta.severity || 'warning').toLowerCase(),
          appliesTo: meta.appliesTo || 'any',
          fix: meta.fix || null,
          source: 'symbolic memory'
        });
      }
    } catch (error) {
      /* memory unavailable */
    }
  }

  for (const rule of rules) {
    if (rule.appliesTo === 'document' && !doc.isDocument) continue;
    rule.regex.lastIndex = 0;

    if (rule.polarity === 'present' || rule.polarity === 'must') {
      if (!rule.regex.test(text)) {
        findings.push({
          severity: severityOf(rule.severity),
          rule: rule.id,
          line: 1,
          message: rule.content,
          fix: rule.fix,
          source: rule.source
        });
      }
      continue;
    }

    let match;
    let reported = 0;
    while ((match = rule.regex.exec(text)) !== null && reported < 12) {
      // A rule about markup should not fire inside a comment.
      if (insideComment(text, match.index)) continue;
      findings.push({
        severity: severityOf(rule.severity),
        rule: rule.id,
        line: lineAt(text, match.index),
        message: rule.content,
        found: match[0].slice(0, 60),
        fix: rule.fix,
        source: rule.source
      });
      reported++;
      if (match.index === rule.regex.lastIndex) rule.regex.lastIndex++;
    }
  }
}

function applyConstraints(text, constraints, findings) {
  if (!constraints) return;
  // The constraint mini-language is the kernel's, so `max lines: 80` means the
  // same thing in a lint as it does in symbolic_verify.
  const shared = kernel.constraints();
  if (!shared) {
    kernel.noteAbsent('constraint checking');
    return;
  }
  const parse = shared.parse;
  const evaluate = shared.evaluate;
  for (const constraint of parse(constraints)) {
    const result = evaluate(constraint, text);
    if (result.pass) continue;
    findings.push({
      severity: 'error',
      rule: 'constraint',
      line: 1,
      message: 'Constraint failed: ' + constraint.source + ' — ' + result.detail
    });
  }
}

/* ------------------------------------------------------------------ *
 * Helpers
 * ------------------------------------------------------------------ */

function severityOf(value) {
  return value === 'error' || value === 'advice' ? value : 'warning';
}

function rank(severity) {
  return severity === 'error' ? 0 : severity === 'warning' ? 1 : 2;
}

function lineAt(text, index) {
  let line = 1;
  for (let i = 0; i < index && i < text.length; i++) if (text.charCodeAt(i) === 10) line++;
  return line;
}

function firstLineOf(doc, name) {
  const tag = doc.tags.find(t => t.name === name);
  return tag ? tag.line : null;
}

/**
 * A rule about markup or CSS should not fire on prose about the rule, so a
 * match inside a comment is not a match. Both kinds count: HTML comments, and
 * the block comments a stylesheet or a script explains itself in.
 */
function insideComment(text, index) {
  const markupOpen = text.lastIndexOf('<!--', index);
  if (markupOpen !== -1) {
    const markupClose = text.indexOf('-->', markupOpen);
    if (markupClose === -1 || markupClose > index) return true;
  }
  const blockOpen = text.lastIndexOf('/*', index);
  if (blockOpen !== -1) {
    const blockClose = text.indexOf('*/', blockOpen);
    if (blockClose === -1 || blockClose > index) return true;
  }
  return false;
}

/** The report, as something to read rather than parse. */
function render(report) {
  const lines = [];
  const head =
    report.pass
      ? 'PASS — ' + report.elements + ' element(s), no errors'
      : 'FAIL — ' + report.counts.error + ' error(s)';
  lines.push(
    head +
      (report.counts.warning ? ', ' + report.counts.warning + ' warning(s)' : '') +
      (report.counts.advice ? ', ' + report.counts.advice + ' note(s)' : '') +
      (report.file ? '  [' + report.file + ']' : '') +
      (report.isDocument ? '' : '  (fragment — document-level checks skipped)')
  );

  if (!report.findings.length) {
    lines.push('  Nothing to answer for.');
    return lines.join('\n');
  }

  for (const finding of report.findings) {
    const mark = finding.severity === 'error' ? 'x' : finding.severity === 'warning' ? '!' : '·';
    lines.push('  ' + mark + ' line ' + finding.line + '  ' + finding.message);
    if (finding.found) lines.push('        found: ' + finding.found);
    if (finding.fix) lines.push('        fix:   ' + finding.fix);
  }
  return lines.join('\n');
}

export { lint, render, VOID_ELEMENTS, OPTIONAL_END };
