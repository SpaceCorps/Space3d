// node tools/measure/native.mjs [--rounds 5] [--ticks 2000] [--counts 1000,5000] [--modes a,b] [--cpus ffff]
//   [--before <older native library>] [--program <Space3d.Measure of a publish>] [--exec] [--to name]
// --before: each C# mode also runs on another build of the native library, in turns with this one.
// The harness starts through its own executable, as a shipped game does: on Windows .NET gives that the processor's
// shadow stack (CET). --exec starts it with `dotnet exec`, without one, and the rules then run faster.
// C# against Rust on desktop .NET (the JIT), without a window: tools/Space3d.Measure, one process for each run, in turns.
// Results in artifacts/measured/<name>.md (and .jsonl). Before it:
// bash tools/build-dotnet.sh
// cargo build --release -p space3d-dotnet-native -p space3d-dotnet-steer-bench -p space3d-dotnet-scene-bench
// "$SPACE3D_DOTNET" build tools/Space3d.Measure -c Release
import { execFile } from "node:child_process";
import { appendFileSync, copyFileSync, mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { promisify } from "node:util";
import { artifacts, compiler, dotnet, root } from "../parts.mjs";
import { busy, results, say } from "./common.mjs";

// Not the Sync one: common.mjs takes samples of the load while a run goes.
const execute = promisify(execFile);

const given = (name, other) => process.argv.includes(`--${name}`) ? process.argv[process.argv.indexOf(`--${name}`) + 1] : other;
const rounds = Number(given("rounds", 5)), ticks = Number(given("ticks", 2000));
const counts = given("counts", "1000,5000").split(",").map(Number);
const to = given("to", "native");

// Each mode of C# beside the Rust that does the same work: the circle for every thing ("each") or once a tick.
const MODES = given("modes", "behaviours,rust-scene-each,behaviours-once,rust-scene,rows,rust-rule,rows-each,rust-rule-each,entities,still").split(",");

// Copies of the libraries: other builds in a shared cargo folder can write them again.
const release = path.join(process.env.CARGO_TARGET_DIR ?? path.join(root, "..", "target"), "release");
const libraries = path.join(artifacts, "measured", "lib");
mkdirSync(libraries, { recursive: true });
const library = (name) => {
  const file = process.platform === "win32" ? `${name}.dll` : process.platform === "darwin" ? `lib${name}.dylib` : `lib${name}.so`;
  copyFileSync(path.join(release, file), path.join(libraries, file));
  return path.join(libraries, file);
};
const native = library("space3d_dotnet_native"), rule = library("space3d_dotnet_steer_bench"), scene = library("space3d_dotnet_scene_bench");

const before = given("before") && path.resolve(given("before"));

// The game as the compile service makes it for everybody.
const game = path.join(artifacts, "games", "bench", "game.dll");
mkdirSync(path.dirname(game), { recursive: true });
const roslyn = compiler();
const built = await roslyn.compile(path.join(root, "samples", "bench"), game);
roslyn.stop();
if (!built.ok) throw new Error(built.messages.join("\n"));

const harness = path.join(artifacts, "dotnet/bin/Space3d.Measure/release/Space3d.Measure");
const [program, first] = given("program") ? [path.resolve(given("program")), []]
  : process.argv.includes("--exec") ? [dotnet, ["exec", `${harness}.dll`]] : [process.platform === "win32" ? `${harness}.exe` : harness, []];
// The executable looks for .NET where installers put it, unless it is told.
if (path.isAbsolute(dotnet)) process.env.DOTNET_ROOT ??= path.dirname(dotnet);
const raw = path.join(results, `${to}.jsonl`);
writeFileSync(raw, "");
const runs = [];
say(`${to}.txt`, `\n${new Date().toISOString()} ${rounds} rounds of ${ticks} ticks, high priority${given("cpus") ? `, processors ${given("cpus")}` : ""}${before ? `, before: ${before}` : ""}; ${program} ${first.join(" ")}`);
for (let round = 1; round <= rounds; round++) {
  say(`${to}.txt`, `round ${round}: ${await busy()}`);
  // Turned round each time, so that no mode always comes after the same one.
  const all = before ? MODES.flatMap((mode) => mode.startsWith("rust-") ? [mode] : [`${mode}@before`, mode]) : MODES;
  const modes = round % 2 ? all : [...all].reverse();
  for (const count of counts) {
    for (const mode of modes) {
      const [name, old] = mode.split("@");
      const args = [...first, name, String(count), game, path.join(root, "samples", "bench"), "--ticks", String(ticks), "--high",
        "--rule", rule, "--scene", scene, ...given("cpus") ? ["--cpus", given("cpus")] : []];
      const env = { ...process.env, SPACE3D_NATIVE: old ? before : native };
      const { stdout } = await execute(program, args, { env, windowsHide: true, timeout: 600000 });
      const run = { ...JSON.parse(stdout.trim().split("\n").at(-1)), mode };
      appendFileSync(raw, `${JSON.stringify(run)}\n`);
      runs.push(run);
      say(`${to}.txt`, `  ${count} ${mode.padEnd(22)} tick ${run.tick.median} / ${run.tick.p99} / ${run.tick.worst} ms, rule ${run.rules.median}, bridge ${run.bridge.median}; CPU ${run.load} %, jitted ${run.jitted}, gcs ${run.collections}`);
    }
  }
}

// Equal work gives equal worlds: every run of one count that moved things ends the same.
const worlds = counts.map((count) => [count, new Set(runs.filter((run) => run.count === count && run.fingerprint && !run.mode.startsWith("still")).map((run) => run.fingerprint))]);
const middle = (values) => [...values].sort((a, b) => a - b)[values.length >> 1];
const of = (mode, count, part) => {
  const all = runs.filter((run) => run.mode === mode && run.count === count);
  if (!all.length) return null;
  return {
    median: middle(all.map((run) => run[part].median)),
    least: Math.min(...all.map((run) => run[part].median)),
    most: Math.max(...all.map((run) => run[part].median)),
    p99: middle(all.map((run) => run[part].p99)),
    worst: Math.max(...all.map((run) => run[part].worst)),
  };
};
const ms = (value) => value === null ? "-" : value < 0.01 ? value.toFixed(4) : value.toFixed(3);
const cell = (one) => one ? `${ms(one.median)} / ${ms(one.p99)} / ${ms(one.worst)}` : "-";
const times = (one, other) => one && other ? `${(one.median / other.median).toFixed(2)}x` : "-";
const out = [`${new Date().toISOString()}, ${rounds} rounds, ${ticks} ticks each. Median / p99 / worst in ms (median of the runs' medians and p99s, worst of all).`,
  `Worlds at the end: ${worlds.map(([count, all]) => `${count}: ${[...all].join(" ")}`).join("; ")}.`,
  `JIT compiled methods in the measured ticks: ${runs.reduce((sum, run) => sum + run.jitted, 0)}; collections: ${runs.reduce((sum, run) => sum + run.collections, 0)}; CPU load ${Math.min(...runs.map((run) => run.load))} to ${Math.max(...runs.map((run) => run.load))} %.`];
out.push("", "The rule (C#: into .NET, the rules, out; Rust: the loop in the engine, or alone)", "",
  "| Things | Circle | Rust, in engine | Rust, alone | C# rows | x | C# Behaviour | x |", "|---|---|---|---|---|---|---|---|");
for (const count of counts) {
  for (const [circle, scene, alone, rows, behaviour] of [
    ["once a tick", "rust-scene", "rust-rule", "rows", "behaviours-once"],
    ["for every thing", "rust-scene-each", "rust-rule-each", "rows-each", "behaviours"],
    ["for every thing, `Entity.Position`", "rust-scene-each", "rust-rule-each", null, "entities"]]) {
    const rust = of(scene, count, "rules");
    out.push(`| ${count} | ${circle} | ${cell(rust)} | ${cell(of(alone, count, "rules"))} | ${cell(of(rows, count, "rules"))} | ${times(of(rows, count, "rules"), rust)} | ${cell(of(behaviour, count, "rules"))} | ${times(of(behaviour, count, "rules"), rust)} |`);
  }
}
out.push("", "The engine side of the bridge (`pack` + `commands` + `rows`)", "",
  "| Things | Way | pack | rows | together |", "|---|---|---|---|---|");
for (const count of counts) {
  for (const way of ["still", "rows", "rows-each", "behaviours", "behaviours-once", "entities"].flatMap((way) => [`${way}@before`, way])) {
    if (of(way, count, "tick")) out.push(`| ${count} | ${way} | ${ms(of(way, count, "pack").median)} | ${ms(of(way, count, "rows").median)} | ${cell(of(way, count, "bridge"))} |`);
  }
}
out.push("", "The whole tick", "", "| Things | C# way | C# | Rust twin, same work | x | medians of the runs: C#, Rust |", "|---|---|---|---|---|---|");
// Not "still": nothing in Rust does as little.
for (const count of counts) {
  for (const [way, twin] of [["rows", "rust-scene"], ["behaviours-once", "rust-scene"], ["rows-each", "rust-scene-each"], ["behaviours", "rust-scene-each"], ["entities", "rust-scene-each"]]
    .flatMap(([way, twin]) => [[`${way}@before`, twin], [way, twin]])) {
    const [c, r] = [of(way, count, "tick"), of(twin, count, "tick")];
    if (c && r) out.push(`| ${count} | ${way} | ${cell(c)} | ${cell(r)} | ${times(c, r)} | ${ms(c.least)} to ${ms(c.most)}, ${ms(r.least)} to ${ms(r.most)} |`);
  }
}
writeFileSync(path.join(results, `${to}.md`), `${out.join("\n")}\n`);
console.log(out.join("\n"));
