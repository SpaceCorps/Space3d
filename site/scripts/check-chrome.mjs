// Checks that the page chrome is what it should be, on the built site (dist/) and in the sources:
//  - every page with the site header has the Log in and Get started buttons, before the theme toggle, and
//    Log in once more in the mobile menu, all pointing at Studio (scripts/lib/studio.mjs);
//  - every "Log in" and "Get started" link anywhere (the pricing page too) points at the right Studio URL;
//  - no @STUDIO_URL@ is left unreplaced, and no source file writes the address of Studio by hand;
//  - the hand-written pages carry the same header and footer as templates/chrome.html (sync-chrome --check).
//   pnpm run build && pnpm run check:chrome
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { site } from "./lib/render.mjs";
import { STUDIO_LOGIN, STUDIO_SIGNUP, STUDIO_URL } from "./lib/studio.mjs";

const walk = (d) =>
  readdirSync(d).flatMap((f) => {
    const p = join(d, f);
    return statSync(p).isDirectory() ? walk(p) : [p];
  });
const urlOf = (file, root) => "/" + relative(root, file).replace(/\\/g, "/").replace(/(^|\/)index\.html$/, "$1");
const problems = [];
const bad = (where, what) => problems.push(`${where}: ${what}`);

// ---- the built pages
const dist = join(site, "dist");
const pages = walk(dist).filter((f) => f.endsWith(".html"));
let withHeader = 0;
let buttons = 0;
for (const file of pages) {
  const html = readFileSync(file, "utf8");
  const url = urlOf(file, dist);
  if (html.includes("@STUDIO_URL@")) bad(url, "has an unreplaced @STUDIO_URL@");
  // every Log in / Get started link of the page, wherever it is
  for (const [, attrs, text] of html.matchAll(/<a\b([^>]*)>\s*(Log in|Get started)\s*<\/a>/g)) {
    const want = text === "Log in" ? STUDIO_LOGIN : STUDIO_SIGNUP;
    const href = attrs.match(/\shref="([^"]*)"/)?.[1];
    buttons++;
    if (href !== want) bad(url, `"${text}" goes to ${href}, expected ${want}`);
  }
  const header = html.match(/<header class="nav">[\s\S]*?<\/header>/)?.[0];
  if (!header) continue; // standalone pages (the examples under /play/) have no site header
  withHeader++;
  const count = (text) => [...header.matchAll(new RegExp(`<a\\b[^>]*>\\s*${text}\\s*</a>`, "g"))].length;
  if (count("Log in") !== 2) bad(url, `the header has ${count("Log in")} Log in links, expected 2 (the button and the one in the menu)`);
  if (count("Get started") !== 1) bad(url, `the header has ${count("Get started")} Get started links, expected 1`);
  const at = (needle) => header.indexOf(needle);
  if (!(at('class="nav-cta"') > at('class="nav-links"') && at('class="nav-cta"') < at("theme-btn"))) bad(url, "the buttons are not between the links and the theme toggle");
  if (!/<a class="panel-login"/.test(header)) bad(url, "no Log in link in the mobile menu");
}

// ---- the sources: the address of Studio is written in one place only
const sources = [
  ...["content", "templates", "scripts", "src"].flatMap((d) => walk(join(site, d))),
  ...readdirSync(site).filter((f) => f.endsWith(".html")).map((f) => join(site, f)),
].filter((f) => /\.(html|md|mjs|css|js|ts)$/.test(f) && !/scripts[\\/]lib[\\/]studio\.mjs$/.test(f));
for (const file of sources) {
  if (readFileSync(file, "utf8").includes(new URL(STUDIO_URL).host)) bad(relative(site, file).replace(/\\/g, "/"), `writes the address of Studio by hand: use @STUDIO_URL@ (the address is in scripts/lib/studio.mjs)`);
}

for (const p of problems) console.error(`CHROME ${p}`);
console.log(`check-chrome: ${pages.length} pages, ${withHeader} with the site header, ${buttons} Log in / Get started links, ${sources.length} sources, ${problems.length} problems`);
process.exit(problems.length ? 1 : 0);
