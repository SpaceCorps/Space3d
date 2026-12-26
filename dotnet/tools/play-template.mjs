// node tools/play-template.mjs <folder>: opens the page that `dotnet build` made of templates/basic in a
// headless Chrome, plays it with a key and with a finger, and takes a picture (artifacts/pictures).
import { mkdirSync } from "node:fs";
import path from "node:path";
import { artifacts, serveFolder } from "./parts.mjs";
import { open, sleep } from "./chrome.mjs";

const pictures = path.join(artifacts, "pictures");
mkdirSync(pictures, { recursive: true });
const server = await serveFolder(path.join(path.resolve(process.argv[2]), "bin/page"), 24801);
const chrome = await open(server.url, path.join(artifacts, "chrome-template"), { port: 24802 });
const PLAYER = 1; // the second thing of the scene file
const look = () => chrome.evaluate(`({ ...window.halves?.numbers(), player: window.halves?.things()[${PLAYER}], error: document.getElementById("error")?.textContent })`);
const until = async (what, is, ms = 60000) => {
  for (const end = Date.now() + ms; ; await sleep(20)) {
    const now = await look();
    if (now.error) throw new Error(now.error);
    if (now.ticks && is(now)) return now;
    if (Date.now() > end) throw new Error(`no ${what}: ${JSON.stringify(now)}`);
  }
};
const finger = (type, ...touchPoints) => chrome.send("Input.dispatchTouchEvent", { type, touchPoints }, chrome.page);

try {
  const start = await until("start", (now) => now.ticks > 60);
  console.log(`starts: ${start.things} things, the player at ${start.player.at.map((v) => v.toFixed(2))}`);
  await chrome.shot(path.join(pictures, "template.png"));
  await chrome.down("ArrowUp", "ArrowUp", 38);
  const key = await until("way up with a key", (now) => now.player.at[2] < start.player.at[2] - 1);
  await chrome.up("ArrowUp", "ArrowUp", 38);
  console.log(`a key moves the player from z ${start.player.at[2].toFixed(2)} to ${key.player.at[2].toFixed(2)}`);
  const before = await until("rest", (now) => Math.hypot(...now.player.speed) < 0.1);
  await finger("touchStart", { x: 400, y: 500 });
  await finger("touchMove", { x: 250, y: 500 });
  const dragged = await until("way to the left with a finger", (now) => now.player.at[0] < before.player.at[0] - 2);
  await finger("touchEnd");
  console.log(`a finger moves the player from x ${before.player.at[0].toFixed(2)} to ${dragged.player.at[0].toFixed(2)}`);
  await chrome.shot(path.join(pictures, "template-played.png"));
} catch (error) {
  console.log(String(error), chrome.lines.slice(-20).join("\n"));
  await chrome.shot("failed.png");
  process.exitCode = 1;
}
const bad = chrome.lines.filter((line) => /^(error|EXCEPTION)/.test(line) && !line.includes("favicon"));
console.log(`errors in the console: ${bad.length}`, bad.join("\n"));
if (bad.length) process.exitCode = 1;
await chrome.close();
server.close();
