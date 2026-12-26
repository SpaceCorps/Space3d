// node tools/measure/ticks.mjs [slowdown]: what one tick costs in C# and at the border (artifacts/measured/ticks.txt).
import path from "node:path";
import { artifacts } from "../parts.mjs";
import { open, sleep } from "../chrome.mjs";
import { serve } from "../serve.mjs";
import { busy, load, ready, say, spread } from "./common.mjs";

const slowdown = Number(process.argv[2] ?? 1), TICKS = 1200;
const server = await serve("samples/bench");
const chrome = await open(server.url, path.join(artifacts, "chrome-ticks"));
const log = (line) => say("ticks.txt", line);
try {
  await ready(chrome);
  const gpu = await chrome.evaluate(`navigator.gpu.requestAdapter().then((a) => a.info.vendor + " " + a.info.architecture)`);
  log(`\n${new Date().toISOString()} ${gpu}, CPU slowdown ${slowdown}x; ${await busy()}`);
  log("ms per tick as median / 95 % / most, over at least 1,000 ticks. C# = the way into .NET and the rules; border = copies both ways + engine packs and reads rows and commands");
  if (slowdown > 1) await chrome.send("Emulation.setCPUThrottlingRate", { rate: slowdown }, chrome.page);
  const ways = [["still", 0], ["still", 100], ["still", 1000], ["still", 5000], ["touch", 100], ["touch", 1000], ["touch", 5000],
    ["behaviours", 100], ["behaviours", 1000], ["behaviours", 5000], ["entities", 1000], ["rows", 100], ["rows", 1000], ["rows", 5000], ["bodies", 100], ["bodies", 1000], ["rays", 1], ["bulk", 1]];
  for (const [way, count] of ways) {
    load();
    const notes = await chrome.evaluate(`(async () => {
      const text = await (await fetch("game/assets/scene.ron")).text();
      const scene = text.replace('"Count": 100, "Way": "behaviours"', '"Count": ${count}, "Way": "${way}"');
      if (scene === text && "${way}${count}" !== "behaviours100") throw new Error("the scene did not change");
      halves.file("assets/scene.ron", new TextEncoder().encode(scene));
      halves.play(halves.dll);
      const notes = [];
      // The first 300 ticks are not counted: the interpreter compiles its traces.
      await new Promise((done) => { let ticks = 0; halves.measure((note) => {
        if (++ticks > 300) notes.push([note.there, note.rules, note.back, note.pack, note.commands, note.rows, note.frame, note.young]);
        if (notes.length >= ${TICKS}) { halves.measure(); done(); }
      }); setTimeout(done, 240000); });
      return notes;
    })()`);
    const { things } = await chrome.evaluate("halves.numbers()");
    const error = await chrome.evaluate(`document.getElementById("error").textContent`);
    if (error) throw new Error(error);
    const rules = notes.map((n) => n[1]), border = notes.map((n) => n[0] + n[2] + n[3] + n[4] + n[5]);
    const both = notes.map((_, i) => rules[i] + border[i]);
    log(`${way.padEnd(10)} ${String(count).padStart(5)} (${things} things, ${notes.length} ticks)  C# ${spread(rules, 3).join(" / ")}  border ${spread(border, 3).join(" / ")}  both ${spread(both, 3).join(" / ")}  | to C# ${spread(notes.map((n) => n[0]), 3)[0]} back ${spread(notes.map((n) => n[2]), 3)[0]} engine ${spread(notes.map((n) => n[3] + n[4] + n[5]), 3)[0]}  frame on this thread ${spread(notes.map((n) => n[6])).join(" / ")}  collections ${notes.reduce((sum, n) => sum + n[7], 0)}  CPU ${load()} % busy`);
    if (way === "behaviours" && count === 1000 && slowdown === 1) await chrome.shot("thousand.png");
  }
  // The way into .NET and out again, and nothing else.
  const nothing = await chrome.evaluate(`(() => { const rounds = []; for (let r = 0; r < 50; r++) { const a = performance.now(); for (let i = 0; i < 1000; i++) halves.rules.Nothing(); rounds.push(performance.now() - a); } return rounds; })()`);
  log(`an empty call into C#: ${spread(nothing, 2)[0]} us (median of 50 rounds of 1,000)`);
  log(`after: ${await busy()}`);
} catch (error) {
  log(`FAILED ${error}\n${chrome.lines.slice(-10).join("\n")}`);
  process.exitCode = 1;
}
await chrome.close();
server.close();
