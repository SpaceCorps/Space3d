// node tools/measure/start.mjs <dist/release of the Rust template>: start and memory of both games in turn, so
// that both meet the same load (artifacts/measured/start.txt).
import { existsSync, readFileSync, statSync } from "node:fs";
import { createServer } from "node:http";
import path from "node:path";
import { artifacts, brotli } from "../parts.mjs";
import { open, sleep } from "../chrome.mjs";
import { serve } from "../serve.mjs";
import { FIRST_FRAME, busy, held, load, say, spread } from "./common.mjs";

const folder = path.resolve(process.argv[2]), log = (line) => say("start.txt", line);
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".json": "application/json" };
const rust = createServer((request, response) => {
  const file = path.join(folder, decodeURIComponent(new URL(request.url, "http://localhost").pathname).replace(/\/$/, "/index.html"));
  const there = existsSync(file) && statSync(file).isFile(), small = existsSync(`${file}.br`);
  response.writeHead(there ? 200 : 404, { "content-type": TYPES[path.extname(file)] ?? "application/octet-stream", "cache-control": "no-cache",
    "cross-origin-opener-policy": "same-origin", "cross-origin-embedder-policy": "require-corp", ...(small ? { "content-encoding": "br" } : {}) });
  response.end(there ? readFileSync(small ? `${file}.br` : file) : "");
}).listen(24793, "127.0.0.1");
const csharp = await serve("samples/roll-and-collect");

log(`\n${new Date().toISOString()} ${await busy()}`);
const seen = { "C#": [], Rust: [] }, loads = { "C#": [], Rust: [] };
for (let i = 0; i < 10; i++)
  for (const [name, url] of [["C#", csharp.url], ["Rust", "http://localhost:24793/"]]) {
    const chrome = await open("about:blank", path.join(artifacts, "chrome-start"));
    await chrome.send("Page.addScriptToEvaluateOnNewDocument", { source: FIRST_FRAME }, chrome.page);
    load();
    await chrome.send("Page.navigate", { url }, chrome.page);
    let shown;
    for (const end = Date.now() + 120000; !shown;) {
      shown = await chrome.evaluate("window.shown").catch(() => null);
      if (Date.now() > end) throw new Error(`${name}: no picture: ${chrome.lines.slice(-5).join("\n")}`);
      await sleep(20);
    }
    loads[name].push(load());
    await sleep(i < 5 ? 60000 : 1000); // memory after a minute, five times
    console.log(name, i, Math.round(shown));
    seen[name].push([shown, i < 5 ? await held(chrome) : null]);
    if (i === 0) await chrome.shot(`${name === "Rust" ? "rust" : "csharp"}.png`);
    await chrome.close();
  }
for (const name in seen) {
  const starts = seen[name].map(([shown]) => shown), sizes = seen[name].map(([, size]) => size).filter(Boolean);
  log(`${name}: navigation to first picture, ms: ${starts.map(Math.round).join(", ")}; median ${spread(starts, 0)[0]}; CPU busy meanwhile, %: ${loads[name].join(", ")}. Private memory of the page's process after a minute, MB: ${sizes.join(", ")}; median ${spread(sizes, 0)[0]}`);
}
const both = seen["C#"].map(([shown], i) => shown - seen.Rust[i][0]);
log(`C# later than the Rust start next to it, ms: ${both.map(Math.round).join(", ")}; median ${spread(both, 0)[0]}`);
const wasm = readFileSync(path.join(folder, "rust_ball_bg.wasm"));
log(`Rust download: rust_ball_bg.wasm ${wasm.length} bytes, brotli ${brotli(wasm).length}`);
log(`after: ${await busy()}`);
csharp.close();
rust.closeAllConnections();
rust.close();
