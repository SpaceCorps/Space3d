// Shared by the measurements.
import { execSync } from "node:child_process";
import { appendFileSync, mkdirSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { artifacts } from "../parts.mjs";
import { sleep } from "../chrome.mjs";

export const results = path.join(artifacts, "measured");
mkdirSync(results, { recursive: true });

export const at = (sorted, part) => sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * part))];
/** Median, 95th percentile, most. */
export const spread = (values, digits = 2) => {
  const sorted = [...values].sort((a, b) => a - b);
  return [at(sorted, 0.5), at(sorted, 0.95), sorted.at(-1)].map((value) => Number(value.toFixed(digits)));
};

const sum = () => os.cpus().reduce(([idle, all], { times }) => [idle + times.idle, all + Object.values(times).reduce((a, b) => a + b)], [0, 0]);

/** Percent of all processors in use since `load` was asked the last time (with our own part in it). */
let before = sum();
export function load() {
  const [idle, all] = before;
  before = sum();
  return Math.round(100 * (1 - (before[0] - idle) / Math.max(1, before[1] - all)));
}

// Other people's builds come and go within one measurement: the load of every two seconds, written at its end.
const loads = [];
let last = sum(), file;
setInterval(() => {
  const now = sum();
  loads.push(100 * (1 - (now[0] - last[0]) / Math.max(1, now[1] - last[1])));
  last = now;
}, 2000).unref();
process.on("exit", () => {
  if (!file || !loads.length) return;
  const sorted = loads.sort((a, b) => a - b);
  say(file, `load during all of it: CPU ${Math.round(at(sorted, 0.5))} % busy at the median, 5 % to 95 % of the time ${Math.round(at(sorted, 0.05))} to ${Math.round(at(sorted, 0.95))} %, ${2 * loads.length} s`);
});

/** How busy this computer is, over one second. */
export async function busy() {
  const [idle, all] = sum();
  await sleep(1000);
  const [idle2, all2] = sum();
  // `tasklist` takes minutes on a full computer; this takes a second.
  const names = process.platform !== "win32" ? "" : execSync('powershell -NoProfile -Command "(Get-Process).ProcessName"', { windowsHide: true, maxBuffer: 1e8 }).toString().toLowerCase();
  const count = (name) => names.split(/\r?\n/).filter((one) => one === name).length;
  return `CPU ${Math.round(100 * (1 - (idle2 - idle) / (all2 - all)))} % busy, ${count("rustc")} rustc, ${count("link") + count("rust-lld")} linkers, ${count("chrome-headless-shell")} chrome-headless-shell, ${count("node")} node`;
}

/** MB that the process of the page holds for itself, as Windows counts it (private bytes): everything is in it. */
export async function held(chrome) {
  const { processInfo } = await chrome.send("SystemInfo.getProcessInfo");
  const ids = processInfo.filter((one) => one.type === "renderer").map((one) => one.id);
  const sizes = execSync(`powershell -NoProfile -Command "(Get-Process -Id ${ids.join(",")} -ErrorAction SilentlyContinue).PrivateMemorySize64"`, { windowsHide: true }).toString();
  return Math.round(Math.max(...sizes.trim().split(/\s+/).map(Number)) / 1048576);
}

export const say = (to, line) => {
  file = to;
  console.log(line);
  appendFileSync(path.join(results, to), `${line}\n`);
};

/**
 * For a page before it loads: `shown` is the time of the first picture that goes to the canvas (in a C#
 * game: of the first after the first tick), and `frame` is called with it, for each new game again.
 */
export const FIRST_FRAME = `
  window.shown = null;
  let drawn = false, of = null;
  const texture = GPUCanvasContext.prototype.getCurrentTexture, submit = GPUQueue.prototype.submit;
  GPUCanvasContext.prototype.getCurrentTexture = function () { drawn = true; return texture.call(this); };
  GPUQueue.prototype.submit = function (...given) {
    const done = submit.apply(this, given);
    const game = document.getElementById("error") ? window.halves?.marks.tick : 0;
    if (drawn && game !== undefined && of !== game) { of = game; window.shown = performance.now(); window.frame?.(String(window.shown)); }
    drawn = false;
    return done;
  };`;

export const ready = async (chrome, ticks = 5) => {
  for (const end = Date.now() + 90000; ;) {
    const [count, error] = await chrome.evaluate(`[window.halves?.numbers?.().ticks ?? 0, document.getElementById("error")?.textContent ?? ""]`);
    if (error) throw new Error(error);
    if (count >= ticks) return;
    if (Date.now() > end) throw new Error(`the page does not play: ${chrome.lines.slice(-5).join("\n")}`);
    await sleep(20);
  }
};
