// Runs after `vp build` on dist/: for every page it adds what agents and search engines look for
// (canonical URL, Open Graph + Twitter tags, JSON-LD, a Markdown twin), then writes sitemap.xml and robots.txt.
import { execSync } from "node:child_process";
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

let lastmod = new Date().toISOString().slice(0, 10);
try {
  lastmod = execSync("git log -1 --format=%cs", { cwd: site, stdio: ["ignore", "pipe", "ignore"] }).toString().trim() || lastmod;
} catch {
  // not a git checkout (Docker build): keep today's date
}

const turndown = new TurndownService({ headingStyle: "atx", codeBlockStyle: "fenced", bulletListMarker: "-" });
turndown.use(gfm);
turndown.remove(["script", "style", "noscript"]);
turndown.addRule("anchor-hash", { filter: (n) => n.nodeName === "A" && n.classList?.contains("anchor"), replacement: () => "" });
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
    out.push({ ...base, "@type": "TechArticle", headline: clean, description: desc, url: ORIGIN + path, inLanguage: "en", dateModified: lastmod, author: { "@id": `${ORIGIN}/#organization` }, publisher: { "@id": `${ORIGIN}/#organization` }, isPartOf: { "@id": `${ORIGIN}/#website` } });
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
for (const file of htmlFiles) {
  let html = readFileSync(file, "utf8");
  const path = urlOf(file);
  const title = titleOf(html);
  const desc = descOf(html);
  const isNotFound = path === "/404/";
  const noindex = /<meta name="robots" content="[^"]*noindex/.test(html) || isNotFound;
  if (html.includes("<!--LATEST_POSTS-->")) {
    const posts = JSON.parse(readFileSync(join(site, "public", "api", "posts.json"), "utf8")).posts.slice(0, 3);
    html = html.replace("<!--LATEST_POSTS-->", posts.map((p) => `<li><a href="${p.url.replace(ORIGIN, "")}">${esc(p.title)}</a>: ${esc(p.description)}</li>`).join(""));
    writeFileSync(file, html);
  }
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
  `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${sitemap
    .map((p) => `  <url><loc>${ORIGIN}${p}</loc><lastmod>${lastmod}</lastmod></url>`)
    .join("\n")}\n</urlset>\n`,
);
writeFileSync(join(dist, "robots.txt"), `User-agent: *\nAllow: /\nContent-Signal: search=yes, ai-input=yes, ai-train=yes\n\nSitemap: ${ORIGIN}/sitemap.xml\n`);
console.log(`postbuild: ${htmlFiles.length} pages, ${tagged} tagged, ${twins} markdown twins, ${sitemap.length} in sitemap`);
