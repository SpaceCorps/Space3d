// Runs after `vp build` on dist/: for every page it adds what agents and search engines look for
// (canonical URL, Open Graph + Twitter tags, JSON-LD, a Markdown twin), then writes sitemap.xml and robots.txt.
import { execSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import TurndownService from "turndown";
import { gfm } from "turndown-plugin-gfm";
import { GH, ORIGIN, esc, site } from "./lib/render.mjs";

const dist = join(site, "dist");
const walk = (d) =>
  readdirSync(d).flatMap((f) => {
    const p = join(d, f);
    return statSync(p).isDirectory() ? walk(p) : [p];
  });
const files = walk(dist);
const htmlFiles = files.filter((f) => f.endsWith(".html"));

const urlOf = (file) => {
  const rel = relative(dist, file).replace(/\\/g, "/");
  if (rel === "index.html") return "/";
  if (rel.endsWith("/index.html")) return "/" + rel.slice(0, -"index.html".length);
  return "/" + rel;
};
const twinOf = (file) => (file.endsWith("index.html") ? file.slice(0, -"index.html".length) + "index.md" : file.slice(0, -".html".length) + ".md");

// Dates must not move on a redeploy: Google reads sitemap <lastmod> and JSON-LD dateModified as
// "this page changed". The Docker build has no .git, so neither the build time nor `git log` can be
// the source. Blog posts use their front-matter date (`updated` or `date`). Every other page is
// matched by a hash of its <main> against site/lastmod.json, which a build in a git checkout keeps
// up to date (commit it with the change): an unchanged page keeps its date, a changed one gets the
// date of that build. A page with no recorded date gets no <lastmod> rather than a wrong one.
const manifestFile = join(site, "lastmod.json");
const manifest = existsSync(manifestFile) ? JSON.parse(readFileSync(manifestFile, "utf8")) : {};
const inGit = existsSync(join(site, "../..", ".git"));
const today = new Date().toISOString().slice(0, 10);
const git = (args) => {
  try {
    return execSync(`git log -1 --format=%cs ${args}`, { cwd: site, stdio: ["ignore", "pipe", "ignore"] }).toString().trim();
  } catch {
    return "";
  }
};
const allPosts = JSON.parse(readFileSync(join(site, "public", "api", "posts.json"), "utf8")).posts;
const postDates = new Map(allPosts.map((p) => [`/blog/${p.slug}/`, p.updated ?? p.date]));
const videos = new Map(allPosts.filter((p) => p.video).map((p) => [`/blog/${p.slug}/`, p.video]));
// The video extension of the sitemap: https://developers.google.com/search/docs/crawling-indexing/sitemaps/video-sitemaps
const videoXml = (v) =>
  v
    ? `<video:video><video:thumbnail_loc>${v.thumbnail}</video:thumbnail_loc><video:title>${esc(v.name)}</video:title><video:description>${esc(v.description)}</video:description><video:content_loc>${v.content}</video:content_loc><video:duration>${v.duration}</video:duration><video:publication_date>${v.uploaded}</video:publication_date></video:video>`
    : "";
// The file a page is made from, for the first date of a page that lastmod.json does not know yet.
const sourceOf = (path) => {
  const doc = path.match(/^\/docs\/(.+?)\/(part-\d+\/)?$/);
  if (doc && existsSync(join(site, "..", "docs", `${doc[1]}.md`))) return join("..", "docs", `${doc[1]}.md`);
  for (const f of [join(path.slice(1), "index.html"), `${path.slice(1).replace(/\/$/, "")}.html`]) if (f && existsSync(join(site, f))) return f;
  if (path.startsWith("/blog/")) return "content/blog";
  return ".";
};
const usedPaths = new Set();
let manifestChanged = false;
function lastmodOf(path, html) {
  if (postDates.has(path)) return postDates.get(path);
  usedPaths.add(path);
  const main = (html.match(/<main[^>]*>([\s\S]*?)<\/main>/)?.[1] ?? html).replace(/\s+/g, " ").trim();
  const hash = createHash("sha256").update(main).digest("hex").slice(0, 16);
  const known = manifest[path];
  if (known?.hash === hash) return known.date;
  if (!inGit) return undefined;
  const date = known ? today : git(`-- "${sourceOf(path)}"`) || today;
  manifest[path] = { hash, date };
  manifestChanged = true;
  return date;
}
let lastmod; // the date of the page being processed (set in the loop below)
const turndown = new TurndownService({ headingStyle: "atx", codeBlockStyle: "fenced", bulletListMarker: "-" });
turndown.use(gfm);
turndown.remove(["script", "style", "noscript"]);
turndown.addRule("anchor-hash", { filter: (n) => n.nodeName === "A" && n.classList?.contains("anchor"), replacement: () => "" });
// <details> (the questions on /pricing/): the question becomes a heading, so the twin reads like the page
turndown.addRule("summary", { filter: "summary", replacement: (content) => `\n\n### ${content.trim()}\n\n` });
turndown.addRule("code-lang", {
  filter: (n) => n.nodeName === "PRE" && n.firstChild?.nodeName === "CODE",
  replacement: (_, n) => {
    const code = n.firstChild;
    const lang = (code.className.match(/language-([\w-]+)/) ?? [])[1] ?? "";
    return `\n\n\`\`\`${lang}\n${code.textContent.replace(/\n$/, "")}\n\`\`\`\n\n`;
  },
});

const attr = (html, re) => (html.match(re)?.[1] ?? "").replace(/&quot;/g, '"').replace(/&amp;/g, "&").replace(/&lt;/g, "<").replace(/&gt;/g, ">");
const titleOf = (h) => attr(h, /<title>([^<]*)<\/title>/);
const descOf = (h) => attr(h, /<meta name="description" content="([^"]*)"/);

const org = {
  "@type": "Organization",
  "@id": `${ORIGIN}/#organization`,
  name: "SpaceCorps",
  legalName: "SpaceCorps Technology AB",
  url: "https://spacecorps.tech",
  // only the country is public (spacecorps.tech: "SpaceCorps Technology AB · Sweden"); no street address is published
  address: { "@type": "PostalAddress", addressCountry: "SE" },
  logo: `${ORIGIN}/favicon.svg`,
  sameAs: ["https://github.com/SpaceCorps"],
  contactPoint: [{ "@type": "ContactPoint", contactType: "customer support", email: "support@spacecorpstechnology.com", url: `${ORIGIN}/contact/` }],
};
const crumbs = (path, title) => {
  const parts = path.split("/").filter(Boolean);
  const items = [{ name: "Space3d", url: ORIGIN + "/" }];
  if (parts[0] === "docs" && parts.length > 1) items.push({ name: "Docs", url: ORIGIN + "/docs/" });
  if (parts[0] === "play") items.push({ name: "Examples", url: ORIGIN + "/examples.html" });
  items.push({ name: title.replace(/ — Space3d.*$/, ""), url: ORIGIN + path });
  return { "@type": "BreadcrumbList", itemListElement: items.map((it, i) => ({ "@type": "ListItem", position: i + 1, name: it.name, item: it.url })) };
};
function jsonLd(path, title, desc) {
  const clean = title.replace(/ — Space3d.*$/, "");
  const base = { "@context": "https://schema.org" };
  if (path === "/")
    return [
      {
        ...base,
        "@type": "SoftwareApplication",
        name: "Space3d",
        description: desc,
        applicationCategory: "DeveloperApplication",
        applicationSubCategory: "Game engine",
        operatingSystem: "Windows, macOS, Linux, Web, Android, iOS",
        url: ORIGIN + "/",
        codeRepository: GH,
        programmingLanguage: "Rust",
        license: "https://www.apache.org/licenses/LICENSE-2.0",
        offers: { "@type": "Offer", price: "0", priceCurrency: "USD" },
        author: { "@id": `${ORIGIN}/#organization` },
        publisher: { "@id": `${ORIGIN}/#organization` },
      },
      { ...base, ...org },
      { ...base, "@type": "WebSite", "@id": `${ORIGIN}/#website`, name: "Space3d", url: ORIGIN + "/", description: desc, publisher: { "@id": `${ORIGIN}/#organization` }, inLanguage: "en" },
    ];
  const out = [];
  if (path.startsWith("/docs/") && path !== "/docs/" && path !== "/docs/all/")
    out.push({ ...base, "@type": "TechArticle", headline: clean, description: desc, url: ORIGIN + path, inLanguage: "en", ...(lastmod ? { dateModified: lastmod } : {}), author: { "@id": `${ORIGIN}/#organization` }, publisher: { "@id": `${ORIGIN}/#organization` }, isPartOf: { "@id": `${ORIGIN}/#website` } });
  else if (path.startsWith("/play/"))
    out.push({ ...base, "@type": "WebApplication", name: clean, description: desc, url: ORIGIN + path, applicationCategory: "GameApplication", operatingSystem: "Any (WebGPU or WebGL2 browser)", offers: { "@type": "Offer", price: "0", priceCurrency: "USD" }, author: { "@id": `${ORIGIN}/#organization` } });
  else
    out.push({ ...base, "@type": path === "/about/" ? "AboutPage" : path === "/contact/" ? "ContactPage" : "WebPage", name: clean, description: desc, url: ORIGIN + path, inLanguage: "en", isPartOf: { "@id": `${ORIGIN}/#website` }, publisher: { "@id": `${ORIGIN}/#organization` } });
  if (path !== "/404/") out.push({ ...base, ...crumbs(path, title) });
  return out;
}

let tagged = 0;
let twins = 0;
const sitemap = [];
const dates = new Map();
for (const file of htmlFiles) {
  let html = readFileSync(file, "utf8");
  const path = urlOf(file);
  const title = titleOf(html);
  const desc = descOf(html);
  const isNotFound = path === "/404/";
  const noindex = /<meta name="robots" content="[^"]*noindex/.test(html) || isNotFound;
  if (html.includes("<!--LATEST_POSTS-->")) {
    const posts = allPosts.slice(0, 3);
    html = html.replace("<!--LATEST_POSTS-->", posts.map((p) => `<li><a href="${p.url.replace(ORIGIN, "")}">${esc(p.title)}</a>: ${esc(p.description)}</li>`).join(""));
    writeFileSync(file, html);
  }
  lastmod = noindex ? undefined : lastmodOf(path, html);
  dates.set(path, lastmod);
  const add = [];
  const canonical = /<link rel="canonical"/.test(html) ? null : isNotFound ? null : ORIGIN + path;
  if (canonical) add.push(`<link rel="canonical" href="${canonical}">`);
  if (isNotFound && !/name="robots"/.test(html)) add.push('<meta name="robots" content="noindex">');
  const has = (p) => html.includes(`property="${p}"`) || html.includes(`name="${p}"`);
  const og = { "og:type": path === "/" ? "website" : html.includes('"BlogPosting"') ? "article" : "website", "og:site_name": "Space3d", "og:title": title, "og:description": desc, "og:url": ORIGIN + path, "og:image": ORIGIN + "/img/og.png" };
  for (const [k, v] of Object.entries(og)) if (!has(k)) add.push(`<meta property="${k}" content="${esc(v)}">`);
  if (!html.includes("application/rss+xml")) add.push(`<link rel="alternate" type="application/rss+xml" title="Space3d blog" href="${ORIGIN}/feed.xml">`);
  if (!has("twitter:card")) add.push('<meta name="twitter:card" content="summary_large_image">');
  if (!has("twitter:title")) add.push(`<meta name="twitter:title" content="${esc(title)}">`);
  if (!has("twitter:description")) add.push(`<meta name="twitter:description" content="${esc(desc)}">`);
  if (!has("twitter:image")) add.push(`<meta name="twitter:image" content="${ORIGIN}/img/og.png">`);
  if (!html.includes("application/ld+json") && !isNotFound)
    for (const o of jsonLd(path, title, desc)) add.push(`<script type="application/ld+json">${JSON.stringify(o).replace(/</g, "\\u003c")}</script>`);
  if (add.length) {
    html = html.replace("</head>", add.join("\n") + "\n</head>");
    writeFileSync(file, html);
    tagged++;
  }
  // Markdown twin, unless the build already wrote a hand-made one (docs, blog)
  const twin = twinOf(file);
  if (!existsSync(twin)) {
    const main = html.match(/<main[^>]*>([\s\S]*?)<\/main>/)?.[1] ?? html.match(/<body[^>]*>([\s\S]*?)<\/body>/)?.[1] ?? "";
    let md = turndown.turndown(main).replace(/\n{3,}/g, "\n\n").trim();
    if (!/^#\s/m.test(md.split("\n").slice(0, 3).join("\n"))) md = `# ${title.replace(/ — Space3d.*$/, "")}\n\n${md}`;
    md = md.replace(/\]\((\/[^)\s]*)\)/g, (_, p) => `](${ORIGIN}${p})`);
    mkdirSync(dirname(twin), { recursive: true });
    writeFileSync(twin, `${md}\n`);
    twins++;
  }
  if (!noindex) sitemap.push(path);
}

sitemap.sort((a, b) => (a === "/" ? -1 : b === "/" ? 1 : a.localeCompare(b)));
writeFileSync(
  join(dist, "sitemap.xml"),
  `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:video="http://www.google.com/schemas/sitemap-video/1.1">\n${sitemap
    .map((p) => `  <url><loc>${ORIGIN}${p}</loc>${dates.get(p) ? `<lastmod>${dates.get(p)}</lastmod>` : ""}${videoXml(videos.get(p))}</url>`)
    .join("\n")}\n</urlset>\n`,
);
if (inGit) {
  for (const p of Object.keys(manifest)) if (!usedPaths.has(p)) (delete manifest[p], (manifestChanged = true));
  if (manifestChanged) writeFileSync(manifestFile, JSON.stringify(Object.fromEntries(Object.entries(manifest).sort()), null, 1) + "\n");
}
writeFileSync(join(dist, "robots.txt"), `User-agent: *\nAllow: /\nContent-Signal: search=yes, ai-input=yes, ai-train=yes\n\nSitemap: ${ORIGIN}/sitemap.xml\n`);
console.log(`postbuild: ${htmlFiles.length} pages, ${tagged} tagged, ${twins} markdown twins, ${sitemap.length} in sitemap`);
