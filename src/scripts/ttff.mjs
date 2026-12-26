// Time to first frame of web builds in headless Chrome (src/docs/web-size.md).
//   node src/scripts/ttff.mjs <chrome> <runs> <url>...
// Each URL is a served `ttff.html?bin=<name>` (src/scripts/ttff.html copied into the build). Every
// run starts a fresh headless Chrome with an empty profile (cold cache, WebGPU enabled), loads
// the page and reads `window.__ttff`; prints the median of `init` (wasm downloaded, compiled
// and started) and `first_frame` (first WebGPU submit / WebGL2 draw), in ms since navigation.
// MBPS=20 throttles the download to 20 Mbit/s with 40 ms latency (CDP network emulation; it
// counts the compressed bytes on the wire). Without it the page loads at localhost speed.
// Needs Node 22+ (global WebSocket and fetch); no npm packages.
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [chrome, runsArg, ...urls] = process.argv.slice(2);
if (!chrome || !urls.length) {
  console.error("usage: node src/scripts/ttff.mjs <chrome> <runs> <url>...");
  process.exit(2);
}
const runs = Number(runsArg) || 5;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const median = (xs) => { const s = [...xs].sort((a, b) => a - b); return s[Math.floor(s.length / 2)]; };

async function once(url, port) {
  const profile = mkdtempSync(join(tmpdir(), "ttff-"));
  const proc = spawn(chrome, [
    "--headless=new", `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`,
    "--enable-unsafe-webgpu", "--enable-features=Vulkan", "--no-first-run", "--no-default-browser-check",
    "--window-size=1280,720", "about:blank",
  ], { stdio: "ignore" });
  try {
    let target;
    for (let i = 0; i < 100 && !target; i++) {
      await sleep(100);
      try { target = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((t) => t.type === "page"); } catch {}
    }
    if (!target) throw new Error("chrome did not start");
    const ws = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
    let id = 0; const pending = new Map();
    ws.onmessage = (m) => { const d = JSON.parse(m.data); pending.get(d.id)?.(d); pending.delete(d.id); };
    const send = (method, params = {}) => new Promise((r) => { pending.set(++id, r); ws.send(JSON.stringify({ id, method, params })); });
    await send("Page.enable");
    if (process.env.MBPS) {
      const bps = Number(process.env.MBPS) * 125000;
      await send("Network.enable");
      await send("Network.emulateNetworkConditions", { offline: false, latency: 40, downloadThroughput: bps, uploadThroughput: bps });
    }
    await send("Page.navigate", { url });
    for (let i = 0; i < 600; i++) {
      await sleep(100);
      const v = (await send("Runtime.evaluate", { expression: "JSON.stringify(window.__ttff||null)", returnByValue: true })).result?.result?.value;
      const t = v && JSON.parse(v);
      if (t && t.init !== undefined && (t.first_frame !== undefined || t.error)) { ws.close(); return t; }
    }
    ws.close();
    throw new Error("timed out");
  } finally {
    proc.kill();
    await sleep(500);
    try { rmSync(profile, { recursive: true, force: true }); } catch {}
  }
}

// Runs are interleaved (every URL once, then again) so that load from other processes hits
// all variants alike; the output gives the median and the min-max range.
let port = 9330;
const results = urls.map(() => []);
for (let i = 0; i < runs; i++) {
  for (const [k, url] of urls.entries()) results[k].push(await once(url, port++));
}
for (const [k, url] of urls.entries()) {
  const all = results[k];
  const errors = all.filter((t) => t.error).map((t) => t.error);
  const range = (f) => { const xs = all.map(f).filter((x) => x !== undefined); return `${median(xs)} (${Math.min(...xs)}-${Math.max(...xs)})`; };
  const wasm = Object.entries(all[0].transfer).find(([n]) => n.endsWith(".wasm"))?.[1];
  console.log(JSON.stringify({
    url, runs, mbps: process.env.MBPS ? Number(process.env.MBPS) : "localhost", api: all[0].api,
    wasm_on_wire_kib: wasm ? Math.round(wasm.bytes / 1024) : undefined,
    init_ms: range((t) => t.init), first_frame_ms: range((t) => t.first_frame), errors: errors.length ? errors : undefined,
  }));
}
