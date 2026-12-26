// node tools/measure/change.mjs: from a changed line of C# to the first frame of the new game, the compiler
// alone, the download and the start (artifacts/measured/change.txt).
import { cpSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { artifacts, compiler } from "../parts.mjs";
import { open, sleep } from "../chrome.mjs";
import { serve } from "../serve.mjs";
import { FIRST_FRAME, busy, held, load, ready, say, spread } from "./common.mjs";

const log = (line) => say("change.txt", line);
// A copy of the game: the sample itself is not touched.
const game = path.join(artifacts, "changed/roll-and-collect");
rmSync(game, { recursive: true, force: true });
cpSync("samples/roll-and-collect", game, { recursive: true });
const source = path.join(game, "src/Game.cs");
const original = readFileSync(source, "utf8");

log(`\n${new Date().toISOString()} ${await busy()}`);

// 1. The compiler alone, a new process each time: starts, reads the bundle, compiles.
const cold = [];
for (let i = 0; i < 5; i++) {
  const start = performance.now();
  const one = compiler();
  const answer = await one.compile(game, path.join(artifacts, "changed/cold.dll"));
  cold.push(performance.now() - start);
  if (!answer.ok) throw new Error(answer.messages.join("\n"));
  one.stop();
}
log(`compile with a cold compiler, ms: ${cold.map(Math.round).join(", ")}; CPU ${load()} % busy`);

const server = await serve(game);
const out = path.join(artifacts, "chrome-change");

// 2. The start of the page, each time with an empty profile, and the bytes of the first one.
const starts = [];
for (let i = 0; i < 5; i++) {
  const chrome = await open("about:blank", out);
  await chrome.send("Page.addScriptToEvaluateOnNewDocument", { source: FIRST_FRAME }, chrome.page);
  await chrome.send("Page.navigate", { url: server.url }, chrome.page);
  await ready(chrome);
  // The engine plays its first ticks before the renderer is ready.
  while (!(await chrome.evaluate("window.shown"))) await sleep(20);
  const marks = await chrome.evaluate(`({ shown: window.shown, engine: halves.marks.engine, dotnet: halves.marks.dotnet,
    files: performance.getEntriesByType("resource").map((r) => [new URL(r.name).pathname, r.encodedBodySize, r.decodedBodySize]) })`);
  await sleep(10000);
  marks.held = await held(chrome);
  starts.push(marks);
  if (i === 0) {
    const part = (name) => name.startsWith("/engine") ? "engine" : name.includes("Space3d") ? "Space3d library" : name.startsWith("/_framework") ? ".NET" : name === "/game/game.dll" ? "game dll" : name.startsWith("/game/") ? "game assets" : "loader";
    const sums = {};
    for (const [name, small, big] of new Map(marks.files.map((file) => [file[0], file])).values()) { const sum = sums[part(name)] ??= [0, 0]; sum[0] += small; sum[1] += big; }
    let all = 0;
    for (const [name, [small, big]] of Object.entries(sums)) { log(`first download, ${name}: ${small} bytes (${big} unpacked)`); all += small; }
    log(`first download, all but index.html: ${all} bytes`);
  }
  await chrome.close();
}
log(`start with an empty profile, ms from navigation to the first tick with a frame: ${starts.map((s) => Math.round(s.shown)).join(", ")} (engine ready ${starts.map((s) => Math.round(s.engine)).join(", ")}; .NET ready ${starts.map((s) => Math.round(s.dotnet)).join(", ")}); the process of the page holds after 10 s ${starts.map((s) => s.held).join(", ")} MB`);

// 3. A changed line, the page stays.
const chrome = await open("about:blank", out);
await chrome.send("Runtime.addBinding", { name: "frame" }, chrome.page);
await chrome.send("Page.addScriptToEvaluateOnNewDocument", { source: FIRST_FRAME }, chrome.page);
let shown = () => {};
chrome.on("Runtime.bindingCalled", () => shown());
await chrome.send("Page.navigate", { url: `${server.url}?live` }, chrome.page);
await ready(chrome);
await sleep(3000);
const memory = () => chrome.evaluate(`halves.rules.InUse() && ({ ...halves.memory(), used: halves.rules.InUse(), entities: halves.numbers().entities, meshes: halves.numbers().meshes, bodies: halves.numbers().bodies })`);
const before = await memory();
const change = async (i) => {
  const frame = new Promise((done, fail) => { shown = done; setTimeout(() => fail(new Error("no new frame")), 60000); });
  const start = performance.now();
  writeFileSync(source, original.replace("$\"Score {Score}\"", `$"Score {Score}, change ${i}"`));
  await frame;
  const took = performance.now() - start;
  // It has to be this change, and not one before it. Texts in a dll can begin at an odd byte.
  const right = await chrome.evaluate(`[0, 1].some((odd) => new TextDecoder("utf-16le").decode(halves.dll.subarray(odd)).includes(", change ${i}"))`);
  if (!right) throw new Error(`the frame was not of change ${i}`);
  return took;
};
load();
const changes = [];
for (let i = 1; i <= 50; i++) {
  changes.push(await change(i));
  if (i === 1 || i === 10) log(`memory after ${i} change(s): ${JSON.stringify(await memory())}`);
  await sleep(300);
}
log(`changed line to the first frame of the new game, ms, median / 95 % / most of 50: ${spread(changes, 0).join(" / ")}; the first five: ${changes.slice(0, 5).map(Math.round).join(", ")}; CPU ${load()} % busy`);
log(`memory before ${JSON.stringify(before)}, after 50 changes ${JSON.stringify(await memory())}; the process of the page holds ${await held(chrome)} MB`);
await chrome.shot("changed.png");

load();
const colds = [];
for (let i = 1; i <= 5; i++) {
  await sleep(1000);
  server.cold();
  colds.push(await change(`cold ${i}`));
}
log(`the same when the compiler was not running, ms: ${colds.map(Math.round).join(", ")}; CPU ${load()} % busy`);

// 4. The warm compiler alone, in this same hour.
load();
const warm = [];
for (let i = 0; i < 30; i++) warm.push((await server.build()).ms);
log(`compile with a warm compiler, ms, median / 95 % / most of 30: ${spread(warm, 0).join(" / ")}; CPU ${load()} % busy`);

// 5. A mistake: the old game plays on and the page says where.
const ticks = await chrome.evaluate("halves.numbers().ticks");
writeFileSync(source, original.replace("public int Score;", "public int Score"));
await sleep(3000);
log(`a mistake shows: ${await chrome.evaluate(`document.getElementById("error").textContent`)}; the old game went on for ${await chrome.evaluate("halves.numbers().ticks") - ticks} ticks`);
await chrome.shot("mistake.png");
log(`after: ${await busy()}`);
await chrome.close();
server.close();
rmSync(path.join(artifacts, "changed"), { recursive: true, force: true });
