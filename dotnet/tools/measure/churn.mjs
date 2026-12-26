// node tools/measure/churn.mjs [minutes]: about 1,000 things a second come and go; does anything grow?
// (artifacts/measured/churn.txt)
import path from "node:path";
import { artifacts } from "../parts.mjs";
import { open, sleep } from "../chrome.mjs";
import { serve } from "../serve.mjs";
import { busy, ready, say } from "./common.mjs";

const log = (line) => say("churn.txt", line);
const server = await serve("samples/bench");
const chrome = await open(server.url, path.join(artifacts, "chrome-churn"));
await ready(chrome);
log(`\n${new Date().toISOString()} ${await busy()}`);
await chrome.evaluate(`(async () => {
  const text = await (await fetch("game/assets/scene.ron")).text();
  halves.file("assets/scene.ron", new TextEncoder().encode(text.replace('"Count": 100, "Way": "behaviours"', '"Count": 200, "Way": "churn"')));
  halves.play(halves.dll);
})()`);
const start = await chrome.evaluate("halves.numbers().ticks");
for (let i = 0; i <= 2 * Number(process.argv[2] ?? 5); i++) {
  const now = await chrome.evaluate("({ ...halves.numbers(), ...halves.memory() })");
  log(`${String(i * 30).padStart(4)} s: ${Math.round((now.ticks - start) * 16)} came and went; ${now.things} things, ${now.entities} entities, ${now.bodies} bodies, ${now.meshes} meshes; memory of the engine ${now.engine}, of .NET ${now.dotnet}`);
  await sleep(30000);
}
log(`error: "${await chrome.evaluate(`document.getElementById("error").textContent`)}"`);
await chrome.close();
server.close();
