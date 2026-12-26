// Checks every internal link of the built site (dist/): href, src, poster and srcset in the HTML,
// links in the Markdown twins, the feed, llms.txt and the sitemap, plus `#fragment` targets.
//   pnpm run build && pnpm run check:links
import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { join, posix, relative } from "node:path";
import { ORIGIN, site } from "./lib/render.mjs";

const dist = join(site, "dist");
const walk = (d) =>
  readdirSync(d).flatMap((f) => {
    const p = join(d, f);
    return statSync(p).isDirectory() ? walk(p) : [p];
  });
const files = walk(dist);
const urlOf = (f) => "/" + relative(dist, f).replace(/\\/g, "/").replace(/(^|\/)index\.html$/, "$1");

const ids = new Map();
const idsOf = (file) => {
  if (!ids.has(file)) ids.set(file, new Set([...readFileSync(file, "utf8").matchAll(/\sid="([^"]*)"/g)].map((m) => m[1])));
  return ids.get(file);
};
// The wasm and its glue are built by build-play.sh, which a local build may not have run.
const built = (path) => !/^\/play\/.+\.(js|wasm)$/.test(path);
const resolve = (path) => {
  const p = join(dist, decodeURIComponent(path));
  if (existsSync(p) && statSync(p).isFile()) return p;
  const i = join(p, "index.html");
  return existsSync(i) ? i : null;
};

const broken = new Map();
let checked = 0;
for (const file of files.filter((f) => /\.(html|md|xml|txt)$/.test(f))) {
  const text = readFileSync(file, "utf8");
  const from = urlOf(file);
  let links;
  if (file.endsWith(".html")) {
    const markup = text.replace(/<pre[\s\S]*?<\/pre>|<code[\s\S]*?<\/code>|<script(?![^>]*\ssrc=)[\s\S]*?<\/script>/g, "");
    links = [...markup.matchAll(/\s(?:href|src|poster)="([^"]*)"/g)].map((m) => m[1]);
    for (const m of markup.matchAll(/\ssrcset="([^"]*)"/g)) links.push(...m[1].split(",").map((s) => s.trim().split(/\s+/)[0]));
    // Search engines also follow path-like strings in inline scripts: half a URL there is a 404 in their reports.
    for (const m of text.matchAll(/<script(?![^>]*(?:\ssrc=|ld\+json))[^>]*>([\s\S]*?)<\/script>/g))
      links.push(...[...m[1].matchAll(/["'`](\/(?:docs|blog|play)\/[^"'`$]*)["'`]/g)].map((x) => x[1]));
  } else {
    // Markdown, feed, sitemap, llms.txt: absolute links to this site (llms-full.txt quotes the repo docs as written)
    if (from === "/llms-full.txt") continue;
    links = [...text.matchAll(/https:\/\/space3d\.dev(\/[^\s)<>"'`\]*]*)/g)].map((m) => ORIGIN + m[1].replace(/[.,;:]+$/, ""));
  }
  for (let link of links) {
    link = link.replace(/&amp;/g, "&");
    if (link.startsWith(ORIGIN + "/")) link = link.slice(ORIGIN.length);
    else if (/^([a-z][a-z0-9+.-]*:|\/\/)/i.test(link)) continue;
    if (!link) continue;
    const [rest, hash] = link.split("#");
    let path = rest.split("?")[0];
    if (path.includes("<") || path.includes("{")) continue; // a URL pattern, e.g. /play/<id>/
    path = !path ? from : path.startsWith("/") ? path : posix.join(from.endsWith("/") ? from : posix.dirname(from), path);
    if (!built(path)) continue;
    checked++;
    const target = resolve(path);
    const why = !target ? "missing" : hash && target.endsWith(".html") && !idsOf(target).has(decodeURIComponent(hash)) ? `no #${hash}` : null;
    if (why) broken.set(`${path}${hash ? "#" + hash : ""} (${why})`, from);
  }
}
for (const [link, from] of broken) console.error(`BROKEN ${link} on ${from}`);
console.log(`check-links: ${checked} internal links, ${broken.size} broken`);
process.exit(broken.size ? 1 : 0);
