// Shared by the build scripts: markdown -> HTML with the site's conventions, and the page chrome.
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import hljs from "highlight.js/lib/core";
import bash from "highlight.js/lib/languages/bash";
import ini from "highlight.js/lib/languages/ini";
import json from "highlight.js/lib/languages/json";
import rust from "highlight.js/lib/languages/rust";
import { Marked } from "marked";

hljs.registerLanguage("rust", rust);
hljs.registerLanguage("sh", bash);
hljs.registerLanguage("bash", bash);
hljs.registerLanguage("json", json);
hljs.registerLanguage("toml", ini);
hljs.registerLanguage("wgsl", rust);
hljs.registerLanguage("ron", rust);

export const site = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
export const root = resolve(site, "..");
export const ORIGIN = "https://space3d.dev";
export const GH = "https://github.com/SpaceCorps/Space3d";
export const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

/** The page chrome (head, header, footer) of templates/chrome.html, with the docs stylesheet. */
export function loadChrome() {
  const src = readFileSync(join(site, "templates", "chrome.html"), "utf8").replace(/\r\n/g, "\n");
  const headEnd = src.indexOf("<main");
  const footStart = src.indexOf("<footer");
  if (headEnd < 0 || footStart < 0) throw new Error("templates/chrome.html needs <main> and <footer>");
  const top = src
    .slice(0, headEnd)
    .replace("</head>", '<link rel="stylesheet" href="/src/docs.css"><script type="module" src="/src/docs.js"></script>@HEAD@</head>');
  return { top, bottom: src.slice(footStart) };
}

/** A full page: `inner` goes inside `<main>`; `head` is extra markup for `<head>`. */
export function page(chrome, { title, desc, inner, head = "", mainClass = "wrap" }) {
  return `${chrome.top
    .replace("@TITLE@", () => esc(title))
    .replace("@DESC@", () => esc(desc))
    .replace("@HEAD@", () => head)}<main id="main" class="${mainClass}">\n${inner}\n</main>\n${chrome.bottom}`;
}

/** First prose paragraph of a markdown text (a page description), 200 characters at most. */
export function describe(md, fallback) {
  const m = md.replace(/^```[\s\S]*?^```/gm, "").match(/^(?!#|\s|[-*>|`<!])(.{40,})$/m);
  return (m?.[1] ?? fallback).replace(/\[([^\]]*)\]\([^)]*\)/g, "$1").replace(/[`*[\]]/g, "").slice(0, 200);
}

const slugify = (text) =>
  text
    .toLowerCase()
    .replace(/<[^>]+>/g, "")
    .replace(/[^\p{L}\p{N}\s-]/gu, "")
    .trim()
    .replace(/\s+/g, "-") || "section";

/**
 * Render markdown. `slug`+`namespaced`: ids are `<slug>--<id>` and the `#` title becomes a
 * section heading one level down (the all-guides page); otherwise ids are plain.
 * Returns `{ html, toc }` (toc: the `##` headings as `[id, text]`).
 */
export function renderMarkdown(md, { slug, namespaced = false, fixLink = (h) => h, imageSrc = (h) => h, lazy = true }) {
  const toc = [];
  const used = new Set();
  let seenH1 = false;
  const marked = new Marked({
    gfm: true,
    renderer: {
      heading({ tokens, depth, text }) {
        const inner = this.parser.parseInline(tokens);
        const base = slugify(text);
        let id = base;
        let i = 1;
        while (used.has(id)) id = `${base}-${i++}`;
        used.add(id);
        const plain = text.replace(/[`*]/g, "");
        if (namespaced) {
          const full = depth === 1 ? slug : `${slug}--${id}`;
          if (depth === 2) toc.push([full, plain]);
          const d = Math.min(depth + 1, 6);
          return `<h${d} id="${full}"${depth === 1 ? ' class="sec-title"' : ""}><a class="anchor" href="#${full}" aria-label="Link to this section">#</a>${inner}</h${d}>\n`;
        }
        // one H1 per page: a second `#` in a source file becomes an H2
        if (depth === 1) {
          if (seenH1) depth = 2;
          seenH1 = true;
        }
        if (depth === 2) toc.push([id, plain]);
        return `<h${depth} id="${id}"><a class="anchor" href="#${id}" aria-label="Link to this section">#</a>${inner}</h${depth}>\n`;
      },
      link({ href, title, tokens }) {
        const inner = this.parser.parseInline(tokens);
        const h = fixLink(href);
        return `<a href="${esc(h)}"${title ? ` title="${esc(title)}"` : ""}${h.startsWith("http") ? ' rel="noopener"' : ""}>${inner}</a>`;
      },
      image({ href, text }) {
        return `<img src="${esc(imageSrc(href))}" alt="${esc(text)}"${lazy ? ' loading="lazy"' : ""}>`;
      },
      code({ text, lang }) {
        const l = (lang ?? "").split(/\s/)[0];
        const body = l && hljs.getLanguage(l) ? hljs.highlight(text, { language: l }).value : esc(text);
        return `<pre><code class="hljs${l ? " language-" + l : ""}">${body}</code></pre>\n`;
      },
      table({ header, rows }) {
        const cell = (c, tag) => `<${tag}${c.align ? ` style="text-align:${c.align}"` : ""}>${this.parser.parseInline(c.tokens)}</${tag}>`;
        const head = header.map((c) => cell(c, "th")).join("");
        const body = rows.map((r) => `<tr>${r.map((c) => cell(c, "td")).join("")}</tr>`).join("");
        return `<div class="table-wrap"><table><thead><tr>${head}</tr></thead><tbody>${body}</tbody></table></div>\n`;
      },
    },
  });
  return { html: marked.parse(md), toc };
}

/** Frontmatter (`---` block of `key: value` lines) of a markdown file. */
export function frontmatter(text) {
  const m = text.replace(/\r\n/g, "\n").match(/^---\n([\s\S]*?)\n---\n?([\s\S]*)$/);
  if (!m) return { data: {}, body: text };
  const data = {};
  for (const line of m[1].split("\n")) {
    const kv = line.match(/^([A-Za-z_][\w-]*):\s*(.*)$/);
    if (!kv) continue;
    let v = kv[2].trim();
    if (v.startsWith("[") && v.endsWith("]")) v = v.slice(1, -1).split(",").map((x) => x.trim().replace(/^["']|["']$/g, "")).filter(Boolean);
    else v = v.replace(/^["']|["']$/g, "");
    data[kv[1]] = v;
  }
  return { data, body: m[2] };
}
