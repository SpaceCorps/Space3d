// Blog: site/content/blog/*.md (frontmatter: title, description, date, tags, slug) ->
//   site/blog/index.html, site/blog/page/<n>/index.html (the index, PER_PAGE posts a page),
//   site/blog/<slug>/index.html, site/blog/tag/<tag>/index.html   (vite inputs)
//   public/blog/**/index.md (Markdown twins), public/feed.xml, public/api/posts.json     (served as they are)
// Every generated path is git-ignored (site/.gitignore).
// `author:` and `author_url:` name the person who wrote a post; without them it is by SpaceCorps.
// A post with `video:` shows the video at the top (a "watch page") instead of its picture, with VideoObject
// markup and a video sitemap entry (postbuild.mjs); it then needs the other video_* keys below.
import { mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { GH, ORIGIN, esc, frontmatter, loadChrome, page, renderMarkdown, site } from "./lib/render.mjs";

const dir = join(site, "content", "blog");
const pub = join(site, "public");
const chrome = loadChrome();
const tagSlug = (t) => t.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
const dateFmt = (d) => new Date(d + "T00:00:00Z").toLocaleDateString("en-US", { year: "numeric", month: "long", day: "numeric", timeZone: "UTC" });
const md2 = (p, text) => {
  mkdirSync(join(p, ".."), { recursive: true });
  writeFileSync(p, text);
};

const posts = [];
for (const f of readdirSync(dir).filter((x) => x.endsWith(".md")).sort()) {
  const { data, body } = frontmatter(readFileSync(join(dir, f), "utf8"));
  for (const k of ["title", "description", "date", "slug"]) if (!data[k]) throw new Error(`${f}: frontmatter needs ${k}`);
  if (!/^\d{4}-\d{2}-\d{2}$/.test(data.date)) throw new Error(`${f}: date must be YYYY-MM-DD`);
  if (!Array.isArray(data.tags) || !data.tags.length) throw new Error(`${f}: tags must be a list, e.g. tags: [rust, webgpu]`);
  if (data.author_url && (!data.author || !/^https:\/\//.test(data.author_url))) throw new Error(`${f}: author_url needs an author and must start with https://`);
  if (data.image) for (const k of ["alt", "image_width", "image_height"]) if (!data[k]) throw new Error(`${f}: an image needs ${k}`);
  if (data.video) for (const k of ["video_name", "video_description", "video_poster", "video_width", "video_height", "video_duration"]) if (!data[k]) throw new Error(`${f}: a video needs ${k}`);
  if (/^#\s/m.test(body)) throw new Error(`${f}: the title comes from the frontmatter; start the body at ## headings`);
  posts.push({ ...data, body, words: body.split(/\s+/).length });
}
posts.sort((a, b) => b.date.localeCompare(a.date) || a.slug.localeCompare(b.slug));
if (new Set(posts.map((p) => p.slug)).size !== posts.length) throw new Error("duplicate blog slug");

const url = (p) => `/blog/${p.slug}/`;
const tagHtml = (tags) => `<ul class="tags">${tags.map((t) => `<li><a href="/blog/tag/${tagSlug(t)}/">${esc(t)}</a></li>`).join("")}</ul>`;
const card = (p) =>
  `<li class="post-card"><h2><a href="${url(p)}">${esc(p.title)}</a></h2><p class="post-meta"><time datetime="${p.date}">${dateFmt(p.date)}</time> · ${Math.max(1, Math.round(p.words / 220))} min read</p><p>${esc(p.description)}</p>${tagHtml(p.tags)}</li>`;
const imgUrl = (p) => (p.image ? ORIGIN + p.image : `${ORIGIN}/img/og.png`);
// The video of a watch page: what search engines are told about it (VideoObject, video sitemap).
const videoOf = (p) =>
  p.video && {
    name: p.video_name,
    description: p.video_description,
    thumbnail: ORIGIN + p.video_poster,
    content: ORIGIN + p.video,
    duration: Number(p.video_duration),
    uploaded: `${p.video_date ?? p.date}T12:00:00+00:00`,
  };
const isoDuration = (s) => `PT${Math.floor(s / 60)}M${s % 60}S`;
const videoHtml = (p) =>
  `<figure class="post-hero post-video"><video controls playsinline preload="none" poster="${esc(p.video_poster)}" width="${p.video_width}" height="${p.video_height}"><source src="${esc(p.video)}" type="video/mp4"><a href="${esc(p.video)}">Download the video (MP4)</a></video><figcaption>${esc(p.video_description)}</figcaption></figure>\n`;
const hero = (p) =>
  p.image
    ? `<figure class="post-hero"><img src="${esc(p.image)}" alt="${esc(p.alt ?? p.title)}" width="${p.image_width}" height="${p.image_height}" fetchpriority="high">${p.alt ? `<figcaption>${esc(p.alt)}</figcaption>` : ""}</figure>\n`
    : "";
const feedLink = `<link rel="alternate" type="application/rss+xml" title="Space3d blog" href="${ORIGIN}/feed.xml">`;
const ld = (o) => `<script type="application/ld+json">${JSON.stringify(o).replace(/</g, "\\u003c")}</script>`;
const crumb = (items) => ({ "@context": "https://schema.org", "@type": "BreadcrumbList", itemListElement: items.map(([name, u], i) => ({ "@type": "ListItem", position: i + 1, name, item: ORIGIN + u })) });
const org = { "@type": "Organization", name: "SpaceCorps", url: "https://spacecorps.tech" };
const authorLd = (p) => (p.author ? { "@type": "Person", name: p.author, url: p.author_url } : org);
const authorHtml = (p) => (!p.author ? '<a href="/about/">SpaceCorps</a>' : p.author_url ? `<a href="${esc(p.author_url)}">${esc(p.author)}</a>` : esc(p.author));

rmSync(join(site, "blog"), { recursive: true, force: true });
rmSync(join(pub, "blog"), { recursive: true, force: true });
const out = (rel, html) => {
  mkdirSync(join(site, rel), { recursive: true });
  writeFileSync(join(site, rel, "index.html"), html);
};

// posts
posts.forEach((p, i) => {
  const { html } = renderMarkdown(p.body, { slug: p.slug, lazy: true });
  const newer = posts[i - 1];
  const older = posts[i + 1];
  const related = posts
    .filter((q) => q !== p)
    .map((q) => ({ q, n: q.tags.filter((t) => p.tags.includes(t)).length }))
    .filter((x) => x.n > 0)
    .sort((a, b) => b.n - a.n || b.q.date.localeCompare(a.q.date))
    .slice(0, 3)
    .map((x) => x.q);
  const inner = `<article class="doc page post">
<p class="crumb"><a href="/blog/">Blog</a></p>
<h1>${esc(p.title)}</h1>
${p.video ? videoHtml(p) : ""}<p class="post-meta"><time datetime="${p.date}">${dateFmt(p.date)}</time> · ${Math.max(1, Math.round(p.words / 220))} min read · by ${authorHtml(p)}</p>
${tagHtml(p.tags)}
${p.video ? "" : hero(p)}${html}
${related.length ? `<aside class="related"><h2>Related posts</h2><ul>${related.map((q) => `<li><a href="${url(q)}">${esc(q.title)}</a></li>`).join("")}</ul></aside>` : ""}
<nav class="doc-pager" aria-label="Posts">${older ? `<a class="prev" href="${url(older)}"><small>Older</small>${esc(older.title)}</a>` : "<span></span>"}${newer ? `<a class="next" href="${url(newer)}"><small>Newer</small>${esc(newer.title)}</a>` : ""}</nav>
<p class="post-meta">Read this post <a href="${url(p)}index.md">as Markdown</a>, follow the <a href="/feed.xml">RSS feed</a>, or see <a href="${GH}/releases">the releases on GitHub</a>.</p>
</article>`;
  const jsonld =
    ld({
      "@context": "https://schema.org",
      "@type": "BlogPosting",
      headline: p.title,
      description: p.description,
      datePublished: p.date,
      dateModified: p.updated ?? p.date,
      url: ORIGIN + url(p),
      mainEntityOfPage: ORIGIN + url(p),
      image: [imgUrl(p), ...[...p.body.matchAll(/!\[[^\]]*\]\((\/img\/[^)\s]+)\)/g)].map((m) => ORIGIN + m[1])],
      keywords: p.tags.join(", "),
      inLanguage: "en",
      wordCount: p.words,
      author: authorLd(p),
      publisher: { ...org, logo: { "@type": "ImageObject", url: `${ORIGIN}/favicon.svg` } },
    }) +
    (p.video
      ? ld(((v) => ({ "@context": "https://schema.org", "@type": "VideoObject", name: v.name, description: v.description, thumbnailUrl: [v.thumbnail], uploadDate: v.uploaded, duration: isoDuration(v.duration), contentUrl: v.content, publisher: org }))(videoOf(p)))
      : "") + ld(crumb([["Space3d", "/"], ["Blog", "/blog/"], [p.title, url(p)]]));
  out(`blog/${p.slug}`, page(chrome, { title: `${p.title} — Space3d`, desc: p.description, inner, head: `<link rel="canonical" href="${ORIGIN}${url(p)}"><meta property="og:type" content="article"><meta property="article:published_time" content="${p.date}">${p.image ? `<meta property="og:image" content="${imgUrl(p)}"><meta property="og:image:alt" content="${esc(p.alt)}"><meta name="twitter:image" content="${imgUrl(p)}">` : ""}${p.video ? `<meta property="og:video" content="${ORIGIN}${p.video}"><meta property="og:video:type" content="video/mp4"><meta property="og:video:width" content="${p.video_width}"><meta property="og:video:height" content="${p.video_height}">` : ""}${feedLink}${jsonld}`, mainClass: "wrap" }));
  const related_md = related.map((q) => `- [${q.title}](${ORIGIN}${url(q)})`).join("\n");
  md2(
    join(pub, "blog", p.slug, "index.md"),
    `# ${p.title}\n\n*${dateFmt(p.date)}${p.author ? ` · by ${p.author_url ? `[${p.author}](${p.author_url})` : p.author}` : ""} · tags: ${p.tags.join(", ")} · ${ORIGIN}${url(p)}*\n\n${p.video ? `Video: [${p.video_name}](${ORIGIN}${p.video})\n\n` : ""}${p.body.trim().replace(/\]\((\/[^)\s]*)\)/g, (_, x) => `](${ORIGIN}${x})`)}\n${related.length ? `\n## Related posts\n\n${related_md}\n` : ""}`,
  );
});

// index: /blog/, /blog/page/2/, ... each a static page with its own canonical URL and links to all the others
const PER_PAGE = 12;
const pages = Math.max(1, Math.ceil(posts.length / PER_PAGE));
const pageUrl = (n) => (n === 1 ? "/blog/" : `/blog/page/${n}/`);
const blogDesc = "Release notes, new examples and engineering write-ups from the Space3d Rust game engine";
const pager = (n) => {
  if (pages < 2) return "";
  const num = (i) => `<li><a href="${pageUrl(i)}"${i === n ? ' aria-current="page"' : ""} aria-label="Page ${i}">${i}</a></li>`;
  const step = (i, rel, label) => (i >= 1 && i <= pages ? `<li><a href="${pageUrl(i)}" rel="${rel}">${label}</a></li>` : "");
  return `<nav class="pagination" aria-label="Blog pages"><ul>${step(n - 1, "prev", "Newer")}${Array.from({ length: pages }, (_, i) => num(i + 1)).join("")}${step(n + 1, "next", "Older")}</ul></nav>`;
};
for (let n = 1; n <= pages; n++) {
  const ps = posts.slice((n - 1) * PER_PAGE, n * PER_PAGE);
  const first = n === 1;
  const trail = [["Space3d", "/"], ["Blog", "/blog/"], ...(first ? [] : [[`Page ${n}`, pageUrl(n)]])];
  const blogLd = { "@context": "https://schema.org", "@type": "Blog", name: "Space3d blog", url: ORIGIN + "/blog/", description: `${blogDesc}.`, publisher: org, blogPost: ps.map((p) => ({ "@type": "BlogPosting", headline: p.title, url: ORIGIN + url(p), datePublished: p.date })) };
  out(
    first ? "blog" : `blog/page/${n}`,
    page(chrome, {
      title: first ? "Space3d blog: Rust game engine releases, examples and engineering notes" : `Space3d blog, page ${n} of ${pages}: Rust game engine posts`,
      desc: first
        ? `${blogDesc}: WebGPU rendering, deterministic simulation, golden-screenshot tests and Claude Code.`
        : `Page ${n} of ${pages} of the Space3d blog: posts from ${dateFmt(ps.at(-1).date)} to ${dateFmt(ps[0].date)} about the Rust game engine.`,
      inner: `<article class="doc page">${first ? "" : '<p class="crumb"><a href="/blog/">Blog</a></p>'}<h1>Space3d blog${first ? "" : `, page ${n}`}</h1><p class="lead">Patch notes, new examples and engineering write-ups from the <a href="${GH}">Space3d</a> Rust game engine. Every post links to the pull requests it describes. <a href="/feed.xml">RSS feed</a>.</p><ul class="post-list">${ps.map(card).join("\n")}</ul>${pager(n)}</article>`,
      head: `<link rel="canonical" href="${ORIGIN}${pageUrl(n)}">${feedLink}${ld(blogLd)}${ld(crumb(trail))}`,
    }),
  );
  // the first page's twin below lists every post
  if (!first) md2(join(pub, "blog", "page", String(n), "index.md"), `# Space3d blog, page ${n} of ${pages}\n\n${ps.map((p) => `- [${p.title}](${ORIGIN}${url(p)}) (${p.date}): ${p.description}`).join("\n")}\n\nAll posts: ${ORIGIN}/blog/index.md\n`);
}
md2(join(pub, "blog", "index.md"), `# Space3d blog\n\nPatch notes, new examples and engineering write-ups from the Space3d Rust game engine. RSS: ${ORIGIN}/feed.xml\n\n${posts.map((p) => `- [${p.title}](${ORIGIN}${url(p)}) (${p.date}): ${p.description}`).join("\n")}\n`);

// tag pages
const tags = [...new Set(posts.flatMap((p) => p.tags))].sort();
for (const t of tags) {
  const ps = posts.filter((p) => p.tags.includes(t));
  const slug = tagSlug(t);
  out(
    `blog/tag/${slug}`,
    page(chrome, {
      title: `Space3d blog posts tagged ${t}`,
      desc: `Space3d blog posts about ${t}: ${ps.length} ${ps.length === 1 ? "post" : "posts"} from the Rust game engine's release notes and engineering write-ups.`,
      inner: `<article class="doc page"><p class="crumb"><a href="/blog/">Blog</a></p><h1>Posts tagged “${esc(t)}”</h1><ul class="post-list">${ps.map(card).join("\n")}</ul><p class="post-meta">All tags: ${tags.map((x) => `<a href="/blog/tag/${tagSlug(x)}/">${esc(x)}</a>`).join(", ")}</p></article>`,
      head: `<link rel="canonical" href="${ORIGIN}/blog/tag/${slug}/">${ps.length < 2 ? '<meta name="robots" content="noindex, follow">' : ""}${feedLink}${ld(crumb([["Space3d", "/"], ["Blog", "/blog/"], [t, `/blog/tag/${slug}/`]]))}`,
    }),
  );
  md2(join(pub, "blog", "tag", slug, "index.md"), `# Posts tagged ${t}\n\n${ps.map((p) => `- [${p.title}](${ORIGIN}${url(p)}) (${p.date})`).join("\n")}\n`);
}

// feed and JSON
const rfc = (d) => new Date(d + "T12:00:00Z").toUTCString();
writeFileSync(
  join(pub, "feed.xml"),
  `<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">
<channel>
<title>Space3d blog</title>
<link>${ORIGIN}/blog/</link>
<description>Release notes, new examples and engineering write-ups from the Space3d Rust game engine.</description>
<language>en</language>
<lastBuildDate>${rfc(posts[0].date)}</lastBuildDate>
<atom:link href="${ORIGIN}/feed.xml" rel="self" type="application/rss+xml"/>
${posts
  .map((p) => `<item><title>${esc(p.title)}</title><link>${ORIGIN}${url(p)}</link><guid isPermaLink="true">${ORIGIN}${url(p)}</guid><pubDate>${rfc(p.date)}</pubDate><description>${esc(p.description)}</description>${p.image ? `<enclosure url="${imgUrl(p)}" type="${/\.png$/.test(p.image) ? "image/png" : /\.jpe?g$/.test(p.image) ? "image/jpeg" : "image/webp"}" length="0"/>` : ""}${p.tags.map((t) => `<category>${esc(t)}</category>`).join("")}</item>`)
  .join("\n")}
</channel>
</rss>
`,
);
mkdirSync(join(pub, "api"), { recursive: true });
writeFileSync(
  join(pub, "api", "posts.json"),
  JSON.stringify({ count: posts.length, posts: posts.map((p) => ({ slug: p.slug, title: p.title, description: p.description, date: p.date, updated: p.updated, video: videoOf(p) || undefined, tags: p.tags, image: p.image ? imgUrl(p) : undefined, url: ORIGIN + url(p), markdown: `${ORIGIN}${url(p)}index.md` })) }, null, 2) + "\n",
);
console.log(`blog: ${posts.length} posts, ${tags.length} tags`);
