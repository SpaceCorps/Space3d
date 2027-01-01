// Copies repo-owned sources (Claude Code integration, docs) into public/ so the site serves
// exactly what the repo ships, and builds llms-full.txt from docs/. Run before every build.
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const pub = join(root, "site", "public");
mkdirSync(join(pub, "claude"), { recursive: true });
cpSync(join(root, "integrations/claude-code/AGENTS.template.md"), join(pub, "claude/AGENTS.md"));
cpSync(join(root, "integrations/claude-code/skills/space3d-game/SKILL.md"), join(pub, "claude/SKILL.md"));
cpSync(join(root, "site/content/SETUP.md"), join(pub, "claude/SETUP.md"));

// Keep the site's search and copyable commands on the CLI's actual catalog revision.
const catalog = readFileSync(join(root, "crates/space3d-cli/src/commands/assets/catalog.tsv"), "utf8");
const evidence = [];
const assets = [];
let source;
for (const line of catalog.trimEnd().split(/\r?\n/)) {
  const fields = line.split("\t");
  const [id, author, , path] = fields;
  if (id.startsWith("@")) {
    const [, repo, revision, licence] = fields;
    source = `https://github.com/${repo}/blob/${revision}/${licence}`;
    continue;
  }
  if (!/^[a-z0-9-]+$/.test(id) || !source) throw new Error(`Invalid asset ID: ${id}`);
  // Khronos publishes separate licence evidence for each model, preserving its original case.
  const link = source.replace("{model}", path.split("/")[1]);
  if (!evidence.includes(link)) evidence.push(link);
  assets.push([id, author, path.split(".").pop(), evidence.indexOf(link)]);
}
writeFileSync(join(pub, "asset-index.json"), JSON.stringify({ assets, evidence }));

const docs = readdirSync(join(root, "docs")).filter((f) => f.endsWith(".md")).sort();
// The setup text first: an agent that reads only the start of the file learns how to begin.
const body = [readFileSync(join(root, "site/content/SETUP.md"), "utf8"), readFileSync(join(root, "..", "README.md"), "utf8")]
  .concat(docs.map((f) => `\n\n<!-- docs/${f} -->\n` + readFileSync(join(root, "docs", f), "utf8")))
  .join("\n");
writeFileSync(join(pub, "llms-full.txt"), body);
console.log(`sync: ${docs.length} docs -> llms-full.txt (${body.length} bytes)`);

// /play/<id>/index.html for every example in examples.json (the wasm is built by build-play.sh).
const examples = JSON.parse(readFileSync(join(root, "site", "examples.json"), "utf8"));
const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/"/g, "&quot;");
for (const e of examples) {
  const dir = e.path ?? e.id;
  mkdirSync(join(pub, "play", dir), { recursive: true });
  // For the loading bar: the server compresses on the way, so only the build knows the size.
  const wasm = join(pub, "play", dir, `${e.id}_bg.wasm`);
  const size = existsSync(wasm) ? statSync(wasm).size : 0;
  const editor = e.chrome === "editor";
  writeFileSync(join(pub, "play", dir, "index.html"), `<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover, user-scalable=no">
<title>${esc(e.title)} — Space3d example</title><meta name="description" content="${esc(e.blurb)} A playable Space3d example that runs in your browser on WebGPU or WebGL2."><link rel="icon" href="/favicon.svg">
<style>
@font-face{font-family:"Geist Variable";font-display:swap;font-weight:100 900;src:url("/fonts/geist-latin.woff2") format("woff2-variations")}
@font-face{font-family:"Geist Mono Variable";font-display:swap;font-weight:100 900;src:url("/fonts/geist-mono-latin.woff2") format("woff2-variations")}
html,body{margin:0;height:100%;background:#04070a;color:#fafafa;font:14px "Geist Variable",system-ui,sans-serif;overflow:hidden;overscroll-behavior:none}
/* The engine attaches to #space3d if present, else appends its own canvas to <body>: fill the viewport either way. */
canvas{position:fixed;inset:0;display:block;width:100vw!important;height:100vh!important;height:100dvh!important;touch-action:none;outline:none}
/* Site chrome lives in the bottom corners: the engine's own UI (F3 stats, panels, console) is top-left. */
#bar{z-index:10;position:fixed;right:12px;bottom:max(12px,env(safe-area-inset-bottom));display:flex;padding:4px;border-radius:99px;background:rgb(4 7 10 / .72);backdrop-filter:blur(12px);-webkit-backdrop-filter:blur(12px);border:1px solid rgb(255 255 255 / .16);pointer-events:none;font-weight:600}
#bar a{pointer-events:auto;display:inline-flex;align-items:center;min-height:32px;padding:0 12px;border-radius:99px;background:#00cc92;color:#000;text-decoration:none;font-weight:600}
#bar a:hover{box-shadow:0 0 0 3px rgb(0 204 146 / .3)}
#bar a:focus-visible,#by:focus-visible{outline:2px solid #fff;outline-offset:2px}
#by{z-index:10;position:fixed;right:12px;bottom:calc(max(12px,env(safe-area-inset-bottom)) + 50px);padding:5px 12px;border-radius:99px;background:rgb(4 7 10 / .72);border:1px solid rgb(255 255 255 / .16);color:#cfcfd6;font-size:12px;text-decoration:none}
#by:hover{color:#fff;text-decoration:underline}
#status{z-index:10;position:fixed;left:12px;bottom:max(12px,env(safe-area-inset-bottom));max-width:calc(100vw - 175px);transition:opacity .6s;padding:8px 14px;border-radius:12px;background:rgb(4 7 10 / .72);backdrop-filter:blur(12px);-webkit-backdrop-filter:blur(12px);border:1px solid rgb(255 255 255 / .16);color:#cfcfd6;font:12px/1.5 "Geist Mono Variable",ui-monospace,monospace;pointer-events:none}
#status.gone{opacity:0}
/* Over the canvas until the example has something to show. Only transforms move, so the bar
   keeps going while an example holds the page busy building its world. */
#load{z-index:5;position:fixed;inset:0;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:18px;padding:24px;text-align:center;background:#04070a;transition:opacity .4s}
#load.gone{opacity:0;pointer-events:none}
#load p{margin:0}
#load .name{font-size:clamp(26px,5vw,42px);font-weight:600}
#load .bar{width:min(320px,70vw);height:4px;border-radius:99px;background:rgb(255 255 255 / .12);overflow:hidden}
#load .bar i{display:block;height:100%;background:#00cc92;transform:scaleX(0);transform-origin:left;will-change:transform}
#load.busy .bar i{width:40%;animation:run 1.2s ease-in-out infinite}
@keyframes run{from{transform:translateX(-100%)}to{transform:translateX(250%)}}
#load .step{color:#cfcfd6;font:12px/1.6 "Geist Mono Variable",ui-monospace,monospace}
/* Over everything but the way back to the examples. */
#lost{z-index:8;position:fixed;inset:0;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:18px;padding:24px;text-align:center;background:#04070a}
#lost[hidden],#lost [hidden]{display:none}
#lost p{margin:0;max-width:34em;font-size:16px;line-height:1.5}
#lost a{color:#00cc92}
#lost a:focus-visible{outline:2px solid #fff;outline-offset:2px}
.sr{position:absolute;width:1px;height:1px;margin:-1px;padding:0;overflow:hidden;clip:rect(0 0 0 0);white-space:nowrap;border:0}
</style><noscript><style>#load{display:none}</style></noscript></head><body${editor ? ' class="editor"' : ""}>
<main class="sr"><h1>${esc(e.title)}: a Space3d example</h1>
<p>${esc(e.blurb)} This page runs the example in your browser with the Space3d engine, compiled from Rust to WebAssembly. It needs a browser with WebGPU or WebGL2 and JavaScript enabled.</p>
<p>Controls: ${esc(e.controls)}.</p>
<p>Read how it works in the <a href="/docs/">Space3d docs</a>, see all <a href="/examples.html">playable examples</a>, or browse the <a href="https://github.com/SpaceCorps/Space3d/tree/main/src/examples">source on GitHub</a>.</p>
<noscript><p>This example is a real-time 3D program and cannot run without JavaScript. Enable JavaScript to play it.</p></noscript></main>
<div id="bar"><a href="/examples.html" aria-label="Back to examples">← Examples</a></div>${e.author ? `
<a id="by" rel="author" href="${esc(e.author.url)}">By ${esc(e.author.name)}</a>` : ""}
<div id="load" role="status"><p class="name">${esc(e.title)}</p><div class="bar"><i></i></div><p class="step">Loading…</p></div>
<div id="status" class="gone"></div>
<div id="lost" role="alert" hidden><p>The graphics card stopped responding, so the example can't go on.</p>${editor ? `
<p>The links below start the editor again without your scene. To keep it, press Ctrl+S (⌘S on a Mac) first.</p>` : ""}
<p id="lighter"><a href="?webgl2">Try the lighter version (WebGL2)</a></p><p><a href="">Reload the page</a></p></div>
<script type="module">
import init from "./${e.id}.js";
// ?webgl2 hides WebGPU so wgpu falls back to WebGL2 (to compare the two paths).
if (new URLSearchParams(location.search).has("webgl2")) Object.defineProperty(navigator, "gpu", { value: undefined, configurable: true });
// A lost GPU device does not come back: say so instead of leaving the page black.
// lighter: it ran on WebGPU, so there is a lighter version to offer.
function showLost(lighter) {
  const lost = document.getElementById("lost");
  if (!lost.hidden) return;
  document.getElementById("lighter").hidden = !lighter;
  lost.hidden = false;
  status.hidden = true;
  // A game may hold the mouse, and the links need it.
  document.exitPointerLock?.();
${editor ? `  // The editor itself goes on, and Ctrl+S saves the scene while the canvas has the focus: keep it
  // there, also when someone clicks beside the links.
  lost.addEventListener("mousedown", (event) => event.preventDefault());
  document.querySelector("canvas")?.focus();` : `  // The canvas keeps Tab to itself: go to the links, and leave it out of the round.
  for (const canvas of document.querySelectorAll("canvas")) canvas.tabIndex = -1;
  lost.querySelector("p:not([hidden]) > a").focus();`}
}
if (globalThis.GPUAdapter) {
  const requestDevice = GPUAdapter.prototype.requestDevice;
  GPUAdapter.prototype.requestDevice = async function (...args) {
    const device = await requestDevice.apply(this, args);
    // "destroyed": the engine let go of it itself.
    device.lost.then((info) => { if (info.reason !== "destroyed") showLost(true); });
    return device;
  };
}
// It does not bubble, and the engine may have made the canvas itself: listen on the way down.
document.addEventListener("webglcontextlost", () => showLost(false), true);
const status = document.getElementById("status");
const load = document.getElementById("load");
const fill = load.querySelector("i");
const step = load.querySelector(".step");
const size = ${size};
// An example that goes on building after it starts says when its first picture is up.
const signals = ${Boolean(e.signalsReady)};
let shown = false;
function reveal() {
  if (shown) return;
  shown = true;
  load.classList.add("gone");
  setTimeout(() => load.remove(), 500);
  status.textContent = ${JSON.stringify(e.controls)};
  status.classList.remove("gone");
  setTimeout(() => status.classList.add("gone"), 10000);
}
function busy() {
  load.classList.add("busy");
  fill.style.transform = "";
  step.textContent = signals ? "Building the world… this takes a few seconds" : "Starting…";
}
// The engine, counted as it arrives.
async function download() {
  const response = await fetch("./${e.id}_bg.wasm");
  if (!response.ok || !response.body || !size) { load.classList.add("busy"); return response; }
  let got = 0;
  const counted = response.body.pipeThrough(new TransformStream({
    transform(chunk, out) {
      got += chunk.byteLength;
      const part = Math.min(got / size, 1);
      fill.style.transform = "scaleX(" + part + ")";
      step.textContent = "Downloading… " + Math.round(part * 100) + "%";
      out.enqueue(chunk);
    },
    flush: busy,
  }));
  return new Response(counted, { status: response.status, headers: response.headers });
}
if (signals) addEventListener("space3d:ready", reveal, { once: true });
download().then((module_or_path) => init({ module_or_path })).then(() => {
  // Should the signal never come, do not hide a running example for good.
  if (signals) setTimeout(reveal, 60000);
  else { busy(); requestAnimationFrame(() => requestAnimationFrame(reveal)); }
}).catch((err) => {
  load.classList.remove("busy");
  step.textContent = "Failed to start: " + err + " (needs WebGPU or WebGL2)";
  console.error(err);
});
</script></body></html>
`);
}
