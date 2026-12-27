// node tools/try-android.mjs <apk>
// The template game (Gem Hunt) as an Android app, built from the bundle's Android part, on the emulator that adb sees
// (ANDROID_SERIAL picks one): installed and started, until C# says in the log that it ticks; a picture; a finger
// dragging to the right; a second picture, in which the ball must have rolled towards the right, and the game's text
// must be clear of the camera's cutout; and the finger must have been the game's mouse too. A tap on the button at the
// top right must pause the game and another one resume it, without moving the mouse. Then the app must live through
// being left and started again, after which the game must be paused, bold text switched on, the screen off and on and
// the phone turned round, when the button must be clear of the cutout at that side; and a second activity must bring
// the game up again, in a new process. Pictures and the log go to artifacts/pictures. It changes settings of the device,
// so it takes no phone. Start the emulator with `-gpu lavapipe`: with SwiftShader (emulator 37.2) only one of the first
// frames reaches the screen.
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
// .NET names the APK after the app's id.
const app = path.basename(apk).replace(/(-Signed)?\.apk$/, "");
const activity = `${app}/org.spacecorps.space3d.MainActivity`;
const sdk = process.env.ANDROID_HOME ?? process.env.ANDROID_SDK_ROOT;
const adb = sdk ? path.join(sdk, "platform-tools", "adb") : "adb";
const pictures = path.join(artifacts, "pictures");
mkdirSync(pictures, { recursive: true });

const options = { maxBuffer: 64 * 1024 * 1024, windowsHide: true, timeout: 180_000 };
const run = (...args) => execFileSync(adb, args, { ...options, encoding: "utf8" });
const shell = (...args) => run("shell", ...args);
/** What the app's own tag said, and what ended it, if something did; with `more`, such as only one process. */
const log = (...more) => run("logcat", "-d", "-v", "brief", ...more, "-s", "space3d:V", "AndroidRuntime:E", "DEBUG:F", "DOTNET:V");
/** The app's process, or "" when it has none. */
const pid = () => spawnSync(adb, ["shell", "pidof", app], { ...options, encoding: "utf8" }).stdout.trim();
/** The last tick that C# said, 0 before the first one. */
const ticks = (...more) => Number([...log(...more).matchAll(/C# tick (\d+)/g)].at(-1)?.[1] ?? 0);
/** Where C# had the mouse when it last said its tick. */
const mouse = () => [...log().matchAll(/C# tick \d+, mouse (-?\d+) (-?\d+)/g)].at(-1)?.slice(1).map(Number) ?? [0, 0];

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
  const found = { width: shot.width, height: shot.height, ball: find(shot, ball), gate: find(shot, gate),
    white: (...part) => white(shot, ...part) };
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

/** The white pixels, as the game's texts and labels are, in a part of the picture given as shares of it. */
function white({ width, height, size, data }, left, top, right, bottom) {
  let count = 0, across = 0, down = 0, first = width;
  for (let y = Math.round(height * top); y < height * bottom; y++) {
    for (let x = Math.round(width * left); x < width * right; x++) {
      const at = (y * width + x) * size;
      if (data[at] > 230 && data[at + 1] > 230 && data[at + 2] > 230) {
        (count++, (across += x), (down += y), (first = Math.min(first, x)));
      }
    }
  }
  return { count, x: across / count, y: down / count, first };
}

/** How far the camera's cutout reaches in from the left and from the right of the screen, in pixels, as Android says. */
function cutout() {
  const said = shell("dumpsys", "window", "displays") + shell("dumpsys", "display");
  const insets = [...said.matchAll(/DisplayCutout\{insets=Rect\((\d+), (\d+) - (\d+), \d+\)/g)]
    .filter(([, , top]) => top === "0");
  const most = (side) => Math.max(0, ...insets.map((found) => Number(found[side])));
  return { left: most(1), right: most(3) };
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
// Landscape with the top of the phone at the left, and a camera cutout there: the notch that Android emulates for tests.
shell("settings", "put", "system", "accelerometer_rotation", "0");
shell("settings", "put", "system", "user_rotation", "1");
shell("cmd", "overlay", "enable-exclusive", "--category", "com.android.internal.display.cutout.emulation.tall");
await sleep(5000);
closeDialogs();
run("install", "-r", apk);
// C# then says its tick about once a second, not only the first one.
shell("setprop", "log.tag.space3d", "VERBOSE");
run("logcat", "-c");
shell("am", "start", "-W", "-n", activity);
await until("tick of C# in the log", 180, () => {
  if (!pid()) fail("the app ended");
  return ticks() > 0;
});
const first = pid();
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
const drag = () => (finger("DOWN", from), finger("MOVE", to));
drag();
let since = Date.now();
await until("roll of the ball under the finger", 120, () => {
  if (rolledEnough(picture("android-rolling"))) return true;
  // The finger is lost when a system that is still busy with its own start drops an event, or takes the window's
  // focus for a while: then it comes down again.
  if (Date.now() - since > 30_000) (finger("UP", to), closeDialogs(), drag(), (since = Date.now()));
  return false;
});
finger("UP", to);
// The ball rolls to a stop, and the camera follows it.
await sleep(5000);
const after = picture("android-after");
if (!rolledEnough(after)) fail("the second picture does not show the ball rolled to the right of the gate");
console.log(`the drag rolled the ball ${rolled(after).toFixed(0)} pixels to the right of the gate`);

/** A finger is the mouse too, but not one on a button: after `what`, C# still has the mouse where the drag ended. */
async function mouseStayed(what) {
  const from = ticks();
  await until(`word from C# after ${what}`, 120, () => ticks() > from);
  const [x, y] = mouse();
  console.log(`after ${what}, the game has the mouse at ${x},${y}`);
  if (Math.abs(x - to) > width * 0.1 || Math.abs(y - height * 0.75) > height * 0.1) {
    fail(`the game's mouse is not where the drag ended, ${to},${height * 0.75}`);
  }
}
await mouseStayed("the drag");

// The count of gems, at the top left, begins to the right of the cutout.
const notch = cutout().left;
if (!notch) fail("Android reports no cutout at the left, so the picture would say nothing about one");
const text = after.white(0, 0, 0.3, 0.2);
console.log(`the cutout takes ${notch} pixels at the left, and the game's text begins at ${text.first}`);
if (text.count < 50) fail("there is no text at the top left");
if (text.first < notch) fail("the text at the top left is under the cutout");

/** The white pixels in the middle of the screen, where Gem Hunt says that it is paused. */
const middle = (shot) => shot.white(0.35, 0.38, 0.65, 0.62).count;
const isPaused = (shot) => middle(shot) > middle(after) + 500;
// The pause button, at the top right: its label is all that is white there.
const button = after.white(0.75, 0, 1, 0.25);
if (button.count < 10) fail("there is no button at the top right");
const tap = () => shell("input", "tap", `${Math.round(button.x)}`, `${Math.round(button.y)}`);
/** Tap the button until the game is paused, or goes on; a system busy with its own start can drop a tap. */
async function press(paused, what) {
  tap();
  let since = Date.now();
  await until(what, 120, () => {
    if (isPaused(picture(paused ? "android-paused" : "android-resumed")) === paused) return true;
    if (Date.now() - since > 30_000) (closeDialogs(), tap(), (since = Date.now()));
    return false;
  });
}
await press(true, "word that the game is paused after a tap on its button");
await press(false, "game going on after another tap");
console.log(`taps on the button at ${button.x.toFixed(0)},${button.y.toFixed(0)} paused the game and resumed it`);
await mouseStayed("the taps on the button");

/** The same process as before goes on with the game. */
async function livesThrough(what) {
  await sleep(3000);
  const from = ticks();
  await until(`tick of C# after ${what}`, 120, () => {
    if (pid() !== first) fail(`the app did not live through ${what}`);
    return ticks() > from + 60;
  });
  console.log(`the game went on after ${what}`);
}
// Left, and started again as from its icon: with another intent than the first start, which would make a second
// activity if the manifest let it, and that one's thread ends the process.
shell("input", "keyevent", "KEYCODE_HOME");
await sleep(3000);
shell("am", "start", "-W", "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER", "-n", activity);
await livesThrough("Home and a start from the launcher");
// C# was told that the app left the screen, and Gem Hunt then waits for its player.
await until("picture of the paused game after the return", 60, () => {
  const back = picture("android-back");
  return shows(back) && isPaused(back);
});
console.log("leaving the app paused the game");
// A change of the device's settings that the manifest does not name makes a new activity, which ends the process.
shell("settings", "put", "secure", "font_weight_adjustment", "300");
await livesThrough("bold text");
shell("settings", "delete", "secure", "font_weight_adjustment");
shell("input", "keyevent", "KEYCODE_SLEEP");
await sleep(3000);
shell("input", "keyevent", "KEYCODE_WAKEUP");
shell("wm", "dismiss-keyguard");
await livesThrough("the screen off and on");
// Turned to the other landscape: still the right way up, with the ball nearer than the gate.
shell("settings", "put", "system", "accelerometer_rotation", "0");
shell("settings", "put", "system", "user_rotation", "3");
await until("turn of the screen", 60, () => /mCurrentRotation=ROTATION_270/.test(shell("dumpsys", "window", "displays")));
await livesThrough("the phone turned round");
await until("picture of the game the right way up", 60, () => {
  const shot = picture("android-turned");
  return shows(shot) && shot.ball.y > shot.gate.y;
});
// The cutout is now at the right. The button has moved away from it, and stands as far from it as it did from the edge.
const edge = cutout().right;
if (!edge) fail("Android reports no cutout at the right after the turn");
let label;
await until("move of the button away from the cutout at the right", 60, () => {
  label = picture("android-turned").white(0.75, (button.y - 15) / height, 1, (button.y + 15) / height);
  return label.count >= 10 && Math.abs(width - edge - label.x - (width - button.x)) < width * 0.02;
});
console.log(`the cutout takes ${edge} pixels at the right, and the button stands at ${label.x.toFixed(0)}`);
shell("settings", "delete", "system", "user_rotation");
shell("settings", "delete", "system", "accelerometer_rotation");

// A start that clears the task makes a second activity while the first is still there, as does Back with the icon
// tapped at once: a process can run one game, so it ends, and Android starts the new activity in a new process.
shell("am", "start", "-W", "-f", "0x10008000", "-n", activity);
let second;
await until("tick of C# in a new process", 180, () => {
  second = pid();
  return second !== "" && second !== first && ticks(`--pid=${second}`) > 0;
});
console.log("a second activity started the game again, in a new process");

writeFileSync(path.join(pictures, "android.log"), log());
const said = log(`--pid=${first}`) + log(`--pid=${second}`);
if (/the game stopped|Exception/.test(said)) fail("the game did not play on");
console.log(said.trim());
shell("wm", "size", "reset");
shell("wm", "density", "reset");
shell("cmd", "overlay", "disable", "com.android.internal.display.cutout.emulation.tall");
shell("setprop log.tag.space3d ''");
run("uninstall", app);
