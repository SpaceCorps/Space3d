// node tools/measure/steer.mjs: the steering of samples/bench in Rust, as wasm in Node (the same V8 as in Chrome). To
// compare with the C# column of ticks.mjs. Before it:
// RUSTC_WRAPPER= cargo build --release -p space3d-dotnet-steer-bench --target wasm32-unknown-unknown
import { readFileSync } from "node:fs";
import path from "node:path";
import { root } from "../parts.mjs";
import { busy, load, say, spread } from "./common.mjs";

const wasm = new WebAssembly.Module(readFileSync(path.join(process.env.CARGO_TARGET_DIR ?? path.join(root, "..", "target"), "wasm32-unknown-unknown/release/space3d_dotnet_steer_bench.wasm")));
// The engine's core has functions for the browser; none of them is called here.
const imports = {};
for (const { module, name, kind } of WebAssembly.Module.imports(wasm)) {
  if (kind !== "function") throw new Error(`${module}.${name} is a ${kind}`);
  (imports[module] ??= {})[name] = () => { throw new Error(`${name} was called`); };
}
const { begin, tick } = new WebAssembly.Instance(wasm, imports).exports;
const STEP = 1 / 60;
say("steer.txt", `\n${new Date().toISOString()} Rust as wasm in Node ${process.version}; ${await busy()}`);
for (const count of [100, 1000, 5000]) {
  load();
  begin(count);
  const notes = [];
  let sum = 0;
  // As in ticks.mjs: 300 ticks that are not counted, then 1,200.
  for (let i = 0; i < 1500; i++) {
    const from = performance.now();
    sum += tick(i * STEP, STEP);
    if (i >= 300) notes.push(performance.now() - from);
  }
  if (!Number.isFinite(sum)) throw new Error("the rule broke");
  say("steer.txt", `${String(count).padStart(5)} things, ${notes.length} ticks: ${spread(notes, 4).join(" / ")} ms (median / 95 % / most)  CPU ${load()} % busy`);
}
