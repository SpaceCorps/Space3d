// Renders ../docs/**/*.md to site/docs/ (vite inputs, see vite.config.ts), with the site's chrome:
//   /docs/                  a light index of every page (agents read it without truncation)
//   /docs/<page>/           one page per markdown file, with sidebar, outline, previous/next
//   /docs/<page>/part-<n>/  a page longer than LONG characters is split at its `##` headings into
//                           parts under the limit; /docs/<page>/ becomes the overview of its parts
//   /docs/all/              the nine guides on one long page (the "read everything" view, noindex)
// plus the markdown twins (public/docs/**/index.md), the search index and api/docs.json.
import { mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, posix, relative } from "node:path";
import { GH, ORIGIN, describe, esc, loadChrome, page, renderMarkdown, root, site } from "./lib/render.mjs";

const docsDir = join(root, "docs");
const outDir = join(site, "docs");
const pub = join(site, "public");

const walk = (d) =>
  readdirSync(d).flatMap((f) => {
    const p = join(d, f);
    return statSync(p).isDirectory() ? walk(p) : p.endsWith(".md") ? [p] : [];
  });
const files = walk(docsDir)
  .map((p) => relative(docsDir, p).replaceAll("\\", "/"))
  .sort();
const slugOf = (f) => f.replace(/\.md$/, "");
const urlOf = (f) => `/docs/${slugOf(f)}/`;

const chrome = loadChrome();

// Agents read a page's extracted text into a context window; past ~100K characters it is cut off.
// A source file longer than LONG is served as an overview plus parts of at most PART characters.
const LONG = 90_000;
const PART = 60_000;
/** Split markdown at its `##` headings: `{ intro, parts: [{ md, first, last }] }`, or null if short. */
function splitLong(md) {
  if (md.length <= LONG) return null;
  const fence = /^```/;
  const lines = md.split("\n");
  const chunks = [[]];
  let inCode = false;
  for (const line of lines) {
    if (fence.test(line)) inCode = !inCode;
    if (!inCode && /^## /.test(line)) chunks.push([]);
    chunks[chunks.length - 1].push(line);
  }
  const [introLines, ...sections] = chunks.map((c) => c.join("\n"));
  if (sections.length < 2) return null;
  const parts = [];
  for (const sec of sections) {
    const cur = parts[parts.length - 1];
    if (cur && cur.md.length + sec.length + 1 <= PART) cur.md += "\n" + sec;
    else parts.push({ md: sec });
  }
  for (const part of parts) {
    const heads = [...part.md.matchAll(/^## (.+)$/gm)].map((m) => m[1].replace(/[`*]/g, ""));
    part.first = heads[0];
    part.last = heads[heads.length - 1];
  }
  return { intro: introLines, parts };
}
const titles = {};
const parsed = files.map((f) => {
  const md = readFileSync(join(docsDir, f), "utf8").replace(/\r\n/g, "\n");
  const title = (md.match(/^#\s+(.+)$/m)?.[1] ?? slugOf(f)).replace(/[`*]/g, "");
  titles[f] = title;
  return { f, md, title, desc: describe(md, title) };
});

// The nine top-level guides also appear on the one long page.
const MAIN = ["getting-started.md", "platforms.md", "graphics.md", "networking.md", "server.md", "testing.md", "ui.md", "storybook.md", "performance.md"].filter((f) => files.includes(f));
const isMain = (f) => MAIN.includes(f);

/** Where a markdown link of `from` points on the site (`all`: the long page keeps its anchors). */
function fixLink(href, from, all) {
  if (/^(https?:|mailto:)/.test(href)) return href;
  if (href.startsWith("#")) return all ? `#${slugOf(from)}--${href.slice(1)}` : href;
  const [path, hash = ""] = href.split("#");
  const frag = hash ? "#" + hash : "";
  const target = posix.normalize(posix.join(posix.dirname(from), path)); // relative to docs/
  if (target.startsWith("..")) return `${GH}/blob/main/${posix.normalize(posix.join("src/docs", posix.dirname(from), path))}${frag}`;
  if (all && isMain(target)) return `#${slugOf(target)}${hash ? "--" + hash : ""}`;
  if (target.endsWith(".md") && files.includes(target)) return `${urlOf(target)}${frag}`;
  return `${GH}/blob/main/src/docs/${target}${frag}`;
}
const imageSrc = (f) => (h) => (/^https?:/.test(h) ? h : `https://raw.githubusercontent.com/SpaceCorps/Space3d/main/${posix.normalize(posix.join("src/docs", posix.dirname(f), h))}`);

const groups = [
  ["Guides", MAIN],
  ["Graphics reference", files.filter((f) => f.startsWith("graphics/"))],
  ["Design documents", files.filter((f) => f.startsWith("design/"))],
];
const known = new Set(groups.flatMap(([, l]) => l));
const rest = files.filter((f) => !known.has(f));
if (rest.length) groups.push(["More", rest]);
const order = groups.flatMap(([, l]) => l).filter((f) => titles[f]);

const sidebar = (cur) =>
  `<button class="doc-drawer-btn" type="button" aria-expanded="false" aria-controls="doc-nav">Docs menu</button>
<nav class="doc-nav" id="doc-nav" aria-label="Docs"><label class="doc-search"><span class="sr">Search the docs</span><input type="search" placeholder="Search the docs" autocomplete="off" spellcheck="false"></label><div class="doc-results" role="listbox" hidden></div><ul><li><a href="/docs/"${cur === "index" ? ' aria-current="page"' : ""}>Docs home</a></li><li><a href="/cli/">CLI reference</a></li></ul>${groups
    .filter(([, l]) => l.length)
    .map(
      ([g, l]) =>
        `<h4>${g}</h4><ul>${l
          .filter((f) => titles[f])
          .map((f) => `<li><a href="${cur === "all" && isMain(f) ? "#" + slugOf(f) : urlOf(f)}"${f === cur ? ' aria-current="page"' : ""}>${esc(titles[f])}</a></li>`)
          .join("")}</ul>`,
    )
    .join("")}${cur === "all" ? "" : '<ul><li><a href="/docs/all/">All guides on one page</a></li></ul>'}</nav>`;

const write = (rel, html) => {
  const out = join(outDir, rel, "index.html");
  mkdirSync(dirname(out), { recursive: true });
  writeFileSync(out, html);
};
const writeTwin = (rel, md) => {
  const out = join(pub, "docs", rel, "index.md");
  mkdirSync(dirname(out), { recursive: true });
  writeFileSync(out, md);
};

/** A long page: an overview at /docs/<page>/ and each part at /docs/<page>/part-<n>/. */
function writeSplit({ f, md, title, desc, slug, split }) {
  const n = split.parts.length;
  const partUrl = (i) => `${urlOf(f)}part-${i + 1}/`;
  const partTitle = (p, i) => `${title}, part ${i + 1} of ${n}: ${p.first}${p.last !== p.first ? ` to ${p.last}` : ""}`;
  // First pass: which heading ids each part holds, so `#id` links reach the right part.
  const where = {};
  split.parts.forEach((p, i) => {
    for (const [, id] of renderMarkdown(p.md, { slug }).html.matchAll(/ id="([^"]+)"/g)) where[id] ??= i;
  });
  const linkFor = (h) => (h.startsWith("#") && where[h.slice(1)] !== undefined ? `${partUrl(where[h.slice(1)])}${h}` : fixLink(h, f, false));
  const k = order.indexOf(f);
  const pn = (url, label, lab) =>
    url ? `<a class="${lab === "Previous" ? "prev" : "next"}" href="${url}" rel="${lab === "Previous" ? "prev" : "next"}"><small>${lab}</small><span>${esc(label)}</span></a>` : "<span></span>";
  const pager = (prev, next) => `<nav class="doc-pager" aria-label="Previous and next">${prev}${next}</nav>`;
  const absLink = (h) => {
    const x = linkFor(h);
    return x.startsWith("/") ? ORIGIN + x : x;
  };
  const twinOf = (text) => text.replace(/(!?\[[^\]]*\]\()([^)\s]+)(\))/g, (m, a, h, c) => (a.startsWith("!") ? `${a}${imageSrc(f)(h)}${c}` : `${a}${absLink(h)}${c}`));

  // The overview: the intro and the list of parts. Old links to /docs/<page>/#id are sent to their part.
  const list = split.parts.map((p, i) => [partUrl(i), partTitle(p, i), [...p.md.matchAll(/^## (.+)$/gm)].map((m) => m[1].replace(/[`*]/g, ""))]);
  const intro = renderMarkdown(split.intro, { slug, fixLink: linkFor, imageSrc: imageSrc(f) });
  const listHtml = `<h2 id="parts">Parts</h2>\n<p>This document is long, so it is split into ${n} parts. Each part is also Markdown at its URL plus <code>index.md</code>.</p>\n<ol class="doc-list">${list
    .map(([u, t, heads]) => `<li><a href="${u}"><strong>${esc(t)}</strong></a><br><small>${heads.map(esc).join(" · ")}</small></li>`)
    .join("\n")}</ol>\n<script>(function(){var h=location.hash.slice(1);var w=${JSON.stringify(where)};var p=${JSON.stringify(split.parts.map((_, i) => partUrl(i)))};if(h&&w[h]!==undefined)location.replace(p[w[h]]+"#"+h)})()</script>`;
  searchIndex.push({ s: slug, u: urlOf(f), t: title, h: [["parts", "Parts"]], x: split.intro.replace(/[#*`>|]/g, " ").replace(/\s+/g, " ").slice(0, 6000) });
  write(
    slug,
    page(chrome, {
      title: `${title} — Space3d docs`,
      desc,
      mainClass: "wrap doc-layout",
      inner: `${sidebar(f)}\n<article class="doc">${intro.html}${listHtml}<p class="doc-edit"><a href="${GH}/edit/main/src/docs/${f}">Edit this document on GitHub</a></p>${pager(
        order[k - 1] ? pn(urlOf(order[k - 1]), titles[order[k - 1]], "Previous") : "<span></span>",
        pn(partUrl(0), partTitle(split.parts[0], 0), "Next"),
      )}</article>`,
    }),
  );
  writeTwin(
    slug,
    `${twinOf(split.intro).trimEnd()}\n\n## Parts\n\nThis document is long, so it is split into ${n} parts:\n\n${list
      .map(([u, t]) => `- [${t}](${ORIGIN}${u}index.md)`)
      .join("\n")}\n\n---\nCanonical: ${ORIGIN}${urlOf(f)} · Source: ${GH}/blob/main/src/docs/${f} · All docs: ${ORIGIN}/docs/\n`,
  );

  split.parts.forEach((p, i) => {
    const t = partTitle(p, i);
    const { html: body, toc } = renderMarkdown(`# ${t}\n\n${p.md}`, { slug, fixLink: linkFor, imageSrc: imageSrc(f) });
    const plain = body.replace(/<pre>[\s\S]*?<\/pre>/g, " ").replace(/<[^>]+>/g, " ").replace(/&[a-z#0-9]+;/g, " ").replace(/\s+/g, " ");
    searchIndex.push({ s: `${slug}/part-${i + 1}`, u: partUrl(i), t, h: toc, x: plain.slice(0, 6000) });
    const tocHtml =
      toc.length > 2 ? `<aside class="doc-toc" aria-label="On this page"><h4>On this page</h4><ul>${toc.map(([id, x]) => `<li><a href="#${id}">${esc(x)}</a></li>`).join("")}</ul></aside>` : "";
    const prev = pn(i === 0 ? urlOf(f) : partUrl(i - 1), i === 0 ? `${title}: overview` : partTitle(split.parts[i - 1], i - 1), "Previous");
    const next = i + 1 < n ? pn(partUrl(i + 1), partTitle(split.parts[i + 1], i + 1), "Next") : order[k + 1] ? pn(urlOf(order[k + 1]), titles[order[k + 1]], "Next") : "<span></span>";
    write(
      `${slug}/part-${i + 1}`,
      page(chrome, {
        title: `${t} — Space3d docs`,
        desc: `Part ${i + 1} of ${n} of ${title}: ${list[i][2].join(", ")}`.slice(0, 200),
        mainClass: "wrap doc-layout",
        inner: `${sidebar(f)}\n<article class="doc"><p class="doc-crumb"><a href="${urlOf(f)}">${esc(title)}</a>, part ${i + 1} of ${n}</p>${body}<p class="doc-edit"><a href="${GH}/edit/main/src/docs/${f}">Edit this document on GitHub</a></p>${pager(prev, next)}</article>\n${tocHtml}`,
      }),
    );
    writeTwin(
      `${slug}/part-${i + 1}`,
      `# ${t}\n\n${twinOf(p.md).trimEnd()}\n\n---\nPart ${i + 1} of ${n} of ${ORIGIN}${urlOf(f)} · Source: ${GH}/blob/main/src/docs/${f} · All docs: ${ORIGIN}/docs/\n`,
    );
  });
}

rmSync(outDir, { recursive: true, force: true });
rmSync(join(pub, "docs"), { recursive: true, force: true });
const searchIndex = [];
const sections = [];

for (const { f, md, title, desc } of parsed) {
  const slug = slugOf(f);
  const split = splitLong(md);
  if (split) {
    writeSplit({ f, md, title, desc, slug, split });
    continue;
  }
  const { html: body, toc } = renderMarkdown(md, { slug, fixLink: (h) => fixLink(h, f, false), imageSrc: imageSrc(f) });
  const plain = body.replace(/<pre>[\s\S]*?<\/pre>/g, " ").replace(/<[^>]+>/g, " ").replace(/&[a-z#0-9]+;/g, " ").replace(/\s+/g, " ");
  searchIndex.push({ s: slug, u: urlOf(f), t: title, h: toc, x: plain.slice(0, 6000) });
  if (isMain(f)) {
    const all = renderMarkdown(md, { slug, namespaced: true, fixLink: (h) => fixLink(h, f, true), imageSrc: imageSrc(f), lazy: false });
    sections.push({ f, slug, title, body: all.html, toc: all.toc });
  }
  const k = order.indexOf(f);
  const pn = (g, lab) =>
    g
      ? `<a class="${lab === "Previous" ? "prev" : "next"}" href="${urlOf(g)}" rel="${lab === "Previous" ? "prev" : "next"}"><small>${lab}</small><span>${esc(titles[g])}</span></a>`
      : "<span></span>";
  const pager = `<nav class="doc-pager" aria-label="Previous and next">${pn(order[k - 1], "Previous")}${pn(order[k + 1], "Next")}</nav>`;
  const tocHtml =
    toc.length > 2
      ? `<aside class="doc-toc" aria-label="On this page"><h4>On this page</h4><ul>${toc.map(([id, t]) => `<li><a href="#${id}">${esc(t)}</a></li>`).join("")}</ul></aside>`
      : "";
  write(
    slug,
    page(chrome, {
      title: `${title} — Space3d docs`,
      desc,
      mainClass: "wrap doc-layout",
      inner: `${sidebar(f)}\n<article class="doc">${body}<p class="doc-edit"><a href="${GH}/edit/main/src/docs/${f}">Edit this page on GitHub</a></p>${pager}</article>\n${tocHtml}`,
    }),
  );
  // The markdown twin: the source, with its links made absolute.
  const absLink = (h) => {
    const x = fixLink(h, f, false);
    return x.startsWith("/") ? ORIGIN + x : x;
  };
  const twin = md.replace(/(!?\[[^\]]*\]\()([^)\s]+)(\))/g, (m, a, h, c) => (a.startsWith("!") ? `${a}${imageSrc(f)(h)}${c}` : `${a}${absLink(h)}${c}`));
  writeTwin(slug, `${twin.trimEnd()}\n\n---\nCanonical: ${ORIGIN}${urlOf(f)} · Source: ${GH}/blob/main/src/docs/${f} · All docs: ${ORIGIN}/docs/\n`);
}

// /docs/ : the index.
const li = (f) => {
  const p = parsed.find((x) => x.f === f);
  return `<li><a href="${urlOf(f)}"><strong>${esc(p.title)}</strong></a> — ${esc(p.desc)}</li>`;
};
const indexBody = `<h1>Space3d docs and API reference</h1>
<p class="lead">Documentation for the Space3d game engine (Rust, wgpu): guides for desktop, web, Android and iOS, the graphics reference, the dedicated server, testing with golden screenshots, and the <a href="/cli/"><code>space3d</code> command-line tool</a>. Every page is also available as Markdown: add <code>index.md</code> to its URL or send <code>Accept: text/markdown</code>.</p>
<p><a href="/docs/getting-started/">Start with Getting started</a> · <a href="/cli/">CLI reference</a> · <a href="/docs/all/">all nine guides on one long page</a> · <a href="/llms.txt">llms.txt</a> · <a href="/api/docs.json">docs as JSON</a> · <a href="${GH}">source on GitHub</a></p>
${groups
  .filter(([, l]) => l.length)
  .map(([g, l]) => `<h2 id="${g.toLowerCase().replace(/\s+/g, "-")}">${g}</h2>\n<ul class="doc-list">${l.map(li).join("\n")}</ul>`)
  .join("\n")}
<h2 id="machine-readable">Machine-readable</h2>
<ul class="doc-list"><li><a href="/llms.txt">llms.txt</a> — the index for agents, with when to use Space3d</li><li><a href="/llms-full.txt">llms-full.txt</a> — the README and every doc in one file</li><li><a href="/openapi.json">openapi.json</a> — the read-only JSON endpoints under <code>/api/</code></li><li><a href="/sitemap.xml">sitemap.xml</a></li></ul>
<script>(function(){var h=location.hash.slice(1);if(!h)return;var g=h.split("--");var ok=${JSON.stringify(MAIN.map(slugOf))};if(ok.indexOf(g[0])>=0)location.replace("/docs/"+g[0]+"/"+(g[1]?"#"+g[1]:""))})()</script>`;
write(
  "",
  page(chrome, {
    title: "Space3d docs and API reference",
    desc: "Documentation for the Space3d game engine: guides, graphics reference, dedicated server, testing and the space3d CLI.",
    mainClass: "wrap doc-layout",
    inner: `${sidebar("index")}\n<article class="doc">${indexBody}</article>`,
  }),
);
writeTwin(
  "",
  `# Space3d docs and API reference\n\nDocumentation for the Space3d game engine (Rust, wgpu). Each page is Markdown at its URL plus \`index.md\`.\n\n${groups
    .filter(([, l]) => l.length)
    .map(([g, l]) => `## ${g}\n\n${l.map((f) => `- [${titles[f]}](${ORIGIN}${urlOf(f)}index.md): ${parsed.find((x) => x.f === f).desc}`).join("\n")}`)
    .join("\n\n")}\n\n## More\n\n- [space3d CLI](${ORIGIN}/cli/index.md)\n- [llms.txt](${ORIGIN}/llms.txt)\n- [llms-full.txt](${ORIGIN}/llms-full.txt): everything in one file\n- [openapi.json](${ORIGIN}/openapi.json)\n- [Source](${GH})\n`,
);

// /docs/all/ : the nine guides on one page (noindex: the same text lives at the page URLs above).
const art = sections
  .map((x) => `<section class="doc-sec" id="sec-${x.slug}" data-sec="${x.slug}">${x.body}<p class="doc-edit"><a href="${GH}/edit/main/src/docs/${x.f}">Edit this section on GitHub</a></p></section>`)
  .join("\n");
const outline = sections
  .map((x) => `<ul data-for="${x.slug}" hidden>${x.toc.map(([id, t]) => `<li><a href="#${id}">${esc(t)}</a></li>`).join("")}</ul>`)
  .join("");
write(
  "all",
  page(chrome, {
    title: "All Space3d guides on one page",
    desc: "The nine Space3d guides (getting started, platforms, graphics, networking, server, testing, UI, storybook, performance) on one long page.",
    mainClass: "wrap doc-layout",
    head: '<meta name="robots" content="noindex, follow"><link rel="canonical" href="https://space3d.dev/docs/">',
    inner: `${sidebar("all")}\n<article class="doc doc-all">${art}</article>\n<aside class="doc-toc" aria-label="On this page"><h4>On this page</h4>${outline}</aside>`,
  }),
);
writeTwin(
  "all",
  `# All Space3d guides\n\nThis long page exists for people; for agents each guide is its own Markdown page:\n\n${MAIN.map((f) => `- [${titles[f]}](${ORIGIN}${urlOf(f)}index.md)`).join("\n")}\n\nEverything in one file: ${ORIGIN}/llms-full.txt\n`,
);

mkdirSync(join(pub, "api"), { recursive: true });
writeFileSync(join(pub, "docs-search.json"), JSON.stringify(searchIndex));
writeFileSync(
  join(pub, "api", "docs.json"),
  JSON.stringify(
    {
      docs: parsed.map(({ f, title, desc }) => ({
        slug: slugOf(f),
        title,
        description: desc,
        group: groups.find(([, l]) => l.includes(f))?.[0] ?? "More",
        url: `${ORIGIN}${urlOf(f)}`,
        markdown_url: `${ORIGIN}${urlOf(f)}index.md`,
        source_url: `${GH}/blob/main/src/docs/${f}`,
      })),
    },
    null,
    2,
  ),
);
console.log(`docs: ${files.length} pages + index + all-guides page -> site/docs/`);
