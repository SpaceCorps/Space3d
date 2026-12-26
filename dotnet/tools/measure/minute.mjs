// node tools/measure/minute.mjs: one minute of play for the garbage collector and the memory
// (artifacts/measured/minute.txt).
import path from "node:path";
import { artifacts } from "../parts.mjs";
import { open } from "../chrome.mjs";
import { serve } from "../serve.mjs";
import { busy, held, ready, say, spread } from "./common.mjs";

const log = (line) => say("minute.txt", line);
const server = await serve("samples/bench");
const chrome = await open(server.url, path.join(artifacts, "chrome-minute"));
try {
  await ready(chrome);
  log(`\n${new Date().toISOString()} ${await busy()}`);
  for (const [way, count] of [["behaviours", 1000], ["garbage", 1000], ["churn", 200]]) {
    const { notes, before, after, made } = await chrome.evaluate(`(async () => {
      const text = await (await fetch("game/assets/scene.ron")).text();
      halves.file("assets/scene.ron", new TextEncoder().encode(text.replace('"Count": 100, "Way": "behaviours"', '"Count": ${count}, "Way": "${way}"')));
      halves.play(halves.dll);
      const state = () => ({ ...halves.memory(), inUse: halves.rules.InUse(), ...(({ things, entities, bodies, meshes }) => ({ things, entities, bodies, meshes }))(halves.numbers()) });
      await new Promise((done) => setTimeout(done, 5000));
      const before = state(), start = halves.rules.Made(), notes = [];
      halves.measure((note) => notes.push([note.rules, note.young, note.all, note.at]));
      await new Promise((done) => setTimeout(done, 60000));
      halves.measure();
      const made = halves.rules.Made() - start;
      return { notes, before, after: state(), made };
    })()`);
    const error = await chrome.evaluate(`document.getElementById("error").textContent`);
    if (error) throw new Error(error);
    const quiet = notes.filter((n) => !n[1] && !n[2]).map((n) => n[0]), collecting = notes.filter((n) => n[1] || n[2]);
    const [usual] = spread(quiet, 3);
    const pauses = collecting.map((n) => n[0] - usual);
    log(`${way} ${count}: ${notes.length} ticks in 60 s, ${collecting.reduce((s, n) => s + n[1], 0)} collections (${collecting.reduce((s, n) => s + n[2], 0)} of all objects), ${made ? `${Math.round(made / notes.length)} bytes made per tick` : "too little made to count"}`);
    log(`  C# in ticks without a collection ${spread(quiet, 2).join(" / ")} ms` + (pauses.length ? `; what a collection adds ${spread(pauses, 2).join(" / ")} ms, over 16 ms: ${pauses.filter((p) => p > 16).length}, over 8 ms: ${pauses.filter((p) => p > 8).length}` : ""));
    log(`  before ${JSON.stringify(before)}\n  after  ${JSON.stringify(after)}\n  the process of the page holds ${await held(chrome)} MB`);
  }
} catch (error) {
  log(`FAILED ${error}`);
  process.exitCode = 1;
}
await chrome.close();
server.close();
