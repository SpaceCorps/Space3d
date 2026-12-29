// node tools/try-ios.mjs <app bundle>
// Gem Hunt's iOS app (of the template and the bundle's iOS part, or src/Space3d.iOS) on a new iPhone simulator of the
// newest iOS runtime, on a Mac with Xcode: installed and started, until C# says in its log that it ticks, then says it
// again, and a picture of the screen shows the game: the orange of the ball and the crates, and the red of the gate. The
// app's output, the system's log of the app, the picture and any crash report go to artifacts/pictures. When the
// simulator does not come up or take the app, or hangs while the picture is taken, one more is tried, which GitHub's
// runners need now and then (actions/runner-images#15374). What the app does wrong is not tried again.
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { inflateSync } from "node:zlib";
import { artifacts } from "./parts.mjs";

if (!process.argv[2]) {
  console.error("usage: node tools/try-ios.mjs <app bundle>");
  process.exit(1);
}
const app = path.resolve(process.argv[2]);
// The app's own ID, the game's. `-o -`: plutil prints it, and leaves the file as it is.
const plist = path.join(app, "Info.plist");
const id = execFileSync("plutil", ["-extract", "CFBundleIdentifier", "raw", "-o", "-", plist], { encoding: "utf8" }).trim();
const program = path.basename(app, ".app");
const pictures = path.join(artifacts, "pictures");
const stdout = path.join(pictures, "ios-stdout.log"), stderr = path.join(pictures, "ios-stderr.log");
mkdirSync(pictures, { recursive: true });
const started = Date.now();
/** The simulator of this run, once there is one, and the app's process in it. */
let device, pid, display;

/** `xcrun simctl`, given up after `seconds`: a simulator can hang. */
const simctl = (seconds, args, env) => execFileSync("xcrun", ["simctl", ...args], {
  encoding: "utf8", maxBuffer: 64 * 1024 * 1024, timeout: seconds * 1000, killSignal: "SIGKILL",
  env: { ...process.env, ...env },
});

/** A new simulator, booted: an iPhone of the newest iOS runtime that is there. */
function boot() {
  const runtimes = JSON.parse(simctl(180, ["list", "runtimes", "--json"])).runtimes
    .filter((runtime) => runtime.isAvailable && runtime.identifier.includes("SimRuntime.iOS-"))
    .sort((a, b) => a.version.localeCompare(b.version, "en", { numeric: true }));
  const runtime = runtimes.at(-1);
  if (!runtime) throw new Error("there is no iOS simulator runtime");
  const types = runtime.supportedDeviceTypes?.length ? runtime.supportedDeviceTypes
    : JSON.parse(simctl(180, ["list", "devicetypes", "--json"])).devicetypes;
  // The list can end with iPhone Duo. Its two displays make simctl screenshot ambiguous.
  const type = types.find((t) => t.name === "iPhone 18 Pro")
    ?? types.filter((t) => /^iPhone [0-9]/.test(t.name)).at(-1)
    ?? types.filter((t) => t.name.startsWith("iPhone")).at(-1);
  if (!type) throw new Error(`${runtime.name} has no iPhone`);
  console.log(`a new simulator: ${type.name}, ${runtime.name}`);
  display = type.name === "iPhone Duo" ? ["--display=1"] : [];
  device = simctl(180, ["create", "space3d-gemhunt", type.identifier, runtime.identifier]).trim();
  simctl(180, ["boot", device]);
  simctl(480, ["bootstatus", device, "-b"]);
}

/** The app, installed and started. */
function start() {
  simctl(300, ["install", device, app]);
  rmSync(stdout, { force: true });
  rmSync(stderr, { force: true });
  // .NET's Console goes to NSLog, which writes to stderr too when that is a file; CFLOG_FORCE_STDERR says so again.
  // The simulator opens both files itself and has a /tmp and a /var/folders of its own: the repository must be elsewhere.
  // With SPACE3D_TICKS the app says about once a second that it ticks, and not only once (tools/bundle/Program.cs).
  const said = simctl(180, ["launch", `--stdout=${stdout}`, `--stderr=${stderr}`, device, id],
    { SIMCTL_CHILD_CFLOG_FORCE_STDERR: "1", SIMCTL_CHILD_SPACE3D_TICKS: "1" });
  pid = Number(/:\s*(\d+)/.exec(said)?.[1]);
  if (!pid) throw new Error(`no process: ${said}`);
}

function discard() {
  if (!device) return;
  for (const args of [["shutdown", device], ["delete", device]]) {
    try {
      simctl(120, args);
    } catch (failed) {
      console.error(`${args.join(" ")}: ${failed.message}`);
    }
  }
  device = undefined;
}

/**
 * Away with the simulator. A runner gets a new CoreSimulator too: when it hangs, shutdown and delete hang with it.
 * Elsewhere it is left alone, for other simulators may be running.
 */
function reset() {
  if (process.env.CI) {
    try {
      execFileSync("killall", ["-9", "com.apple.CoreSimulator.CoreSimulatorService"], { timeout: 60_000 });
    } catch (failed) {
      console.error(`killall: ${failed.message}`);
    }
  }
  discard();
}

const read = (file) => (existsSync(file) ? readFileSync(file, "utf8") : "");
const output = () => read(stdout) + read(stderr);
/** The last tick that C# said, 0 before the first one. */
const ticks = () => Number([...output().matchAll(/C# tick (\d+)/g)].at(-1)?.[1] ?? 0);
/** A simulator's app is a process of the Mac, so this Mac says whether it is there. */
function alive() {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

/** What the system logged of the app, and a crash report if it left one. */
function keep() {
  try {
    writeFileSync(path.join(pictures, "ios-system.log"),
      simctl(180, ["spawn", device, "log", "show", "--style", "compact", "--last", "15m", "--predicate", `process == "${program}"`]));
  } catch (failed) {
    console.error(`no system log: ${failed.message}`);
  }
  const reports = path.join(os.homedir(), "Library/Logs/DiagnosticReports");
  for (const file of existsSync(reports) ? readdirSync(reports) : []) {
    if (file.startsWith(program) && statSync(path.join(reports, file)).mtimeMs >= started) {
      copyFileSync(path.join(reports, file), path.join(pictures, file));
    }
  }
}

function fail(why) {
  console.error(`${why}\n--- the app's output ---\n${output().slice(-30_000)}`);
  // macOS writes a crash report a little after the crash.
  if (pid && !alive()) Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 15_000);
  if (device) keep();
  discard();
  process.exit(1);
}

async function until(what, seconds, check) {
  for (const end = Date.now() + seconds * 1000; ; await sleep(2000)) {
    if (check()) return;
    if (Date.now() > end) fail(`no ${what} after ${seconds} s`);
  }
}

/** The pixels of simctl's PNG: RGB or RGBA, 8 or 16 bits a channel, not interlaced. */
function pixels(png) {
  const width = png.readUInt32BE(16), height = png.readUInt32BE(20), depth = png[24], type = png[25];
  if ((depth !== 8 && depth !== 16) || (type !== 2 && type !== 6) || png[28] !== 0) fail("another kind of PNG");
  const step = depth / 8, size = (type === 6 ? 4 : 3) * step;
  const parts = [];
  for (let at = 8; at < png.length; at += 12 + png.readUInt32BE(at)) {
    if (png.toString("latin1", at + 4, at + 8) === "IDAT") parts.push(png.subarray(at + 8, at + 8 + png.readUInt32BE(at)));
  }
  const data = inflateSync(Buffer.concat(parts));
  const row = width * size, out = Buffer.alloc(row * height);
  for (let y = 0; y < height; y++) {
    const filter = data[y * (row + 1)];
    for (let x = 0; x < row; x++) {
      const at = y * row + x;
      const a = x >= size ? out[at - size] : 0, b = y > 0 ? out[at - row] : 0, c = x >= size && y > 0 ? out[at - row - size] : 0;
      const p = a + b - c, pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c);
      const add = [0, a, b, (a + b) >> 1, pa <= pb && pa <= pc ? a : pb <= pc ? b : c][filter];
      out[at] = (data[y * (row + 1) + 1 + x] + add) & 255;
    }
  }
  return { width, height, step, size, data: out };
}

/** The share of the pixels that are of a colour. Of 16 bits a channel, the first byte counts. */
function share({ width, height, step, size, data }, colour) {
  let count = 0;
  for (let at = 0; at < width * height * size; at += size) if (colour(data[at], data[at + step], data[at + 2 * step])) count++;
  return count / (width * height);
}

// Wider than the colours of try-android.mjs, for a simulator's picture may be in Display P3. So the crates count with
// the ball, which alone would fill little more than the share that is asked for.
const orange = (r, g, b) => r > 200 && g > 80 && g < 210 && b < 135 && r - b > 100;
const gate = (r, g, b) => r > 80 && g < r * 0.4 && b < r * 0.55;

/** How many screenshots in a row simctl did not finish. */
let hangs = 0;

/** A picture of the screen, kept as ios.png, and whether the game is on it. */
function picture() {
  const file = path.join(pictures, "ios.png");
  try {
    simctl(60, ["io", device, "screenshot", "--type=png", ...display, file]);
  } catch (failed) {
    // A screenshot of the simulator hangs now and then: ask again, and give the simulator up when it hangs twice.
    if (failed.code !== "ETIMEDOUT" || ++hangs === 2) throw failed;
    console.error(`no screenshot: ${failed.message}`);
    return false;
  }
  hangs = 0;
  const shot = pixels(readFileSync(file));
  const [oranges, gates] = [share(shot, orange), share(shot, gate)];
  const percent = (part) => `${(part * 100).toFixed(2)} %`;
  console.log(`ios.png: ${shot.width}x${shot.height}, ball and crates ${percent(oranges)}, gate ${percent(gates)}`);
  return oranges > 0.001 && gates > 0.001;
}

/** Waits until C# ticks, ticks again, and the game is on the screen. */
async function play() {
  await until("tick of C# in the log", 300, () => {
    if (!alive()) fail("the app ended");
    return ticks() > 0;
  });
  const first = ticks();
  await until("further tick of C# in the log", 180, () => {
    if (!alive()) fail("the app ended");
    return ticks() > first;
  });
  // The first ticks come before the first frames are on the screen.
  await until("picture of the game", 180, () => {
    if (!alive()) fail("the app ended");
    return picture();
  });
  console.log(`C# ticks in the log: ${first}, and then up to ${ticks()}`);
}

for (let attempt = 1; ; attempt++) {
  let launched = false;
  hangs = 0;
  try {
    boot();
    start();
    launched = true;
    await play();
    break;
  } catch (failed) {
    console.error(`attempt ${attempt}: ${failed.message}`);
    // Once the app runs, only a hang of simctl is the simulator's doing: another error ends the run.
    if (launched && failed.code !== "ETIMEDOUT") fail(failed.stack);
    if (attempt === 2) fail(launched ? "the simulator hung" : "the simulator did not start the app");
    reset();
  }
}
if (/space3d: (the game stopped|.*Exception)/.test(output())) fail("the game did not play on");
keep();
console.log(output().split("\n").filter((line) => line.includes("space3d:")).join("\n"));
discard();
