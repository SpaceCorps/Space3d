// node tools/try-android.mjs <apk>
// Gem Hunt's Android app (src/Space3d.Android) on the emulator that adb sees (ANDROID_SERIAL picks one): installed
// and started, until C# says in the log that it ticks; a picture; a finger dragging to the right; a second picture,
// in which the ball must have rolled towards the right. Pictures and the log go to artifacts/pictures. It changes
// settings of the device, so it takes no phone. Start the emulator with `-gpu lavapipe`: with SwiftShader (emulator
// 37.2) only one of the first frames reaches the screen.
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { inflateSync } from "node:zlib";
import { artifacts } from "./parts.mjs";

const apk = process.argv[2];
if (!apk) {
  console.error("usage: node tools/try-android.mjs <apk>");
  process.exit(1);
}
const app = "org.spacecorps.space3d.gemhunt";
const sdk = process.env.ANDROID_HOME ?? process.env.ANDROID_SDK_ROOT;
const adb = sdk ? path.join(sdk, "platform-tools", "adb") : "adb";
const pictures = path.join(artifacts, "pictures");
mkdirSync(pictures, { recursive: true });

const options = { maxBuffer: 64 * 1024 * 1024, windowsHide: true, timeout: 180_000 };
const run = (...args) => execFileSync(adb, args, { ...options, encoding: "utf8" });
const shell = (...args) => run("shell", ...args);
/** What the app's own tag said, and what ended it, if something did. */
const log = () => run("logcat", "-d", "-v", "brief", "-s", "space3d:V", "AndroidRuntime:E", "DEBUG:F", "DOTNET:V");
const alive = () => spawnSync(adb, ["shell", "pidof", app], options).status === 0;

function fail(why) {
  console.error(`${why}\n--- the log ---\n${log()}`);
  writeFileSync(path.join(pictures, "android.log"), run("logcat", "-d"));
  process.exit(1);
}

async function until(what, seconds, check) {
  for (const end = Date.now() + seconds * 1000; ; await sleep(1000)) {
    if (check()) return;
    if (Date.now() > end) fail(`no ${what} after ${seconds} s`);
  }
}

/** A picture of the screen, kept as `name`, and where the ball and the gate are in it. */
function picture(name) {
  const png = execFileSync(adb, ["exec-out", "screencap", "-p"], options);
  writeFileSync(path.join(pictures, `${name}.png`), png);
  const shot = pixels(png);
  const found = { width: shot.width, height: shot.height, ball: find(shot, ball), gate: find(shot, gate) };
  const at = (what) => `${what.x.toFixed(0)},${what.y.toFixed(0)} (${what.count} pixels)`;
  console.log(`${name}: ${shot.width}x${shot.height}, ball at ${at(found.ball)}, gate at ${at(found.gate)}`);
  return found;
}

const shows = ({ ball, gate }) => ball.part > 0.001 && gate.part > 0.001;
/** A dialog that is already up, such as one that a slow start of the emulator left. */
const closeDialogs = () => shell("am", "broadcast", "-a", "android.intent.action.CLOSE_SYSTEM_DIALOGS");

/** The pixels of a picture of screencap: 8 bits a channel, not interlaced. */
function pixels(png) {
  const width = png.readUInt32BE(16), height = png.readUInt32BE(20), size = png[25] === 6 ? 4 : 3;
  if (png[24] !== 8 || (png[25] !== 6 && png[25] !== 2) || png[28] !== 0) fail("screencap gave another kind of PNG");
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
  return { width, height, size, data: out };
}

/** How many pixels are of a colour, and where their middle is. */
function find({ width, height, size, data }, colour) {
  let count = 0, across = 0, down = 0;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const at = (y * width + x) * size;
      if (colour(data[at], data[at + 1], data[at + 2])) (count++, (across += x), (down += y));
    }
  }
  return { count, x: across / count, y: down / count, part: count / (width * height) };
}

/** The ball, which the camera follows (its lit side is brighter than the crates), and the gate, which stands still. */
const ball = (r, g, b) => r > 228 && g > 90 && g < 205 && b < 115;
const gate = (r, g, b) => r > 90 && g < r * 0.35 && b < r * 0.5;

run("wait-for-device");
await until("end of the start of the device", 300, () => shell("getprop", "sys.boot_completed").trim() === "1");
if (shell("getprop", "ro.boot.qemu").trim() !== "1") fail("this is not an emulator");
// Nothing of the system over the game: neither its note about leaving the first full screen, nor its word that
// something else, still busy with the start of a slow emulator, does not respond.
shell("settings", "put", "secure", "immersive_mode_confirmations", "confirmed");
shell("settings", "put", "global", "hide_error_dialogs", "1");
shell("input", "keyevent", "KEYCODE_WAKEUP");
shell("wm", "dismiss-keyguard");
// The graphics card is in software, so fewer pixels mean more frames.
shell("wm", "size", "540x1200");
shell("wm", "density", "210");
closeDialogs();
run("install", "-r", apk);
run("logcat", "-c");
shell("am", "start", "-W", "-n", `${app}/org.spacecorps.space3d.MainActivity`);
await until("tick of C# in the log", 180, () => {
  if (!alive()) fail("the app ended");
  return /C# tick \d+/.test(log());
});
let before;
// The first ticks come before the first frames are on the screen.
await until("picture of the game", 120, () => {
  before = picture("android-before");
  if (!shows(before)) closeDialogs();
  return shows(before);
});

const { width, height } = before;
/** How far the ball has gone to the right. The camera goes with it, so it is the ball against the gate that tells. */
const rolled = (shot) => shot.ball.x - shot.gate.x - (before.ball.x - before.gate.x);
const rolledEnough = (shot) => shows(shot) && rolled(shot) > width * 0.05;
// A finger that comes down and drags to the right. The game's stick is at its end after 0.12 of the screen's height;
// a quarter of that rolls the ball slowly. It stays down until the ball has rolled, however long a frame takes here:
// a finger left too long would push the ball over the wall.
const from = Math.round(width * 0.25), to = from + Math.round(height * 0.03);
const finger = (what, x) => shell("input", "motionevent", what, `${x}`, `${Math.round(height * 0.75)}`);
finger("DOWN", from);
finger("MOVE", to);
await until("roll of the ball under the finger", 90, () => rolledEnough(picture("android-rolling")));
finger("UP", to);
// The ball rolls to a stop, and the camera follows it.
await sleep(5000);
const after = picture("android-after");
const said = log();
writeFileSync(path.join(pictures, "android.log"), said);
if (!alive()) fail("the app ended");
if (/the game stopped|Exception/.test(said)) fail("the game did not play on");
console.log(said.trim());
if (!rolledEnough(after)) fail("the second picture does not show the ball rolled to the right of the gate");
console.log(`the drag rolled the ball ${rolled(after).toFixed(0)} pixels to the right of the gate`);
shell("wm", "size", "reset");
shell("wm", "density", "reset");
run("uninstall", app);
