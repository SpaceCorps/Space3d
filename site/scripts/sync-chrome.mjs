// Keeps the header and the footer of the hand-written pages (index.html, claude-code.html, examples.html)
// equal to templates/chrome.html, the one source of the page chrome. Every generated page (docs, blog,
// pricing, the content pages) takes the chrome from the template while it is built; these three are tracked
// HTML files, so they carry copies, and copies drift: examples.html lost its Pricing link that way.
//   node scripts/sync-chrome.mjs           rewrite the copies (runs first in `prebuild`; commit what it changes)
//   node scripts/sync-chrome.mjs --check   change nothing, exit 1 if a copy differs (CI: pnpm run check:chrome)
// Only the header and footer blocks are replaced. The link to the page itself gets aria-current="page".
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { chromeBlocks, markCurrent, site } from "./lib/render.mjs";

/** [file, the path the header's nav links to for it] */
const PAGES = [
  ["index.html", "/"],
  ["claude-code.html", "/claude-code.html"],
  ["examples.html", "/examples.html"],
];
const HEADER = /<header class="nav">[\s\S]*?<\/header>/g;
const FOOTER = /<footer class="foot">[\s\S]*?<\/footer>/g;

const check = process.argv.includes("--check");
const { header, footer } = chromeBlocks();
const swap = (file, text, re, block) => {
  const found = text.match(re)?.length ?? 0;
  if (found !== 1) throw new Error(`${file}: expected exactly one ${re.source.slice(0, 22)}..., found ${found}`);
  return text.replace(re, () => block);
};

const drifted = [];
for (const [file, current] of PAGES) {
  const path = join(site, file);
  const raw = readFileSync(path, "utf8");
  const text = raw.replace(/\r\n/g, "\n"); // a Windows checkout has CRLF; the repository has LF
  const next = swap(file, swap(file, text, HEADER, markCurrent(header, current)), FOOTER, footer);
  if (next === text) continue;
  drifted.push(file);
  if (!check) writeFileSync(path, raw.includes("\r\n") ? next.replace(/\n/g, "\r\n") : next);
}

if (check && drifted.length) {
  console.error(`sync-chrome: ${drifted.join(", ")} differ from templates/chrome.html. Run \`node scripts/sync-chrome.mjs\` and commit the result.`);
  process.exit(1);
}
console.log(`sync-chrome: ${PAGES.length} pages, ${drifted.length ? `${check ? "differ" : "updated"}: ${drifted.join(", ")}` : "in sync"}`);
