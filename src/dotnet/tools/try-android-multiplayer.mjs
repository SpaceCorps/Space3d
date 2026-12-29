// node tools/try-android-multiplayer.mjs <apk> [--player-there]
// The arena sample as an Android app plays with a desktop player of this computer, on a Space3d.Server that runs here,
// on the emulator that adb sees (ANDROID_SERIAL picks one). The app reaches the server through `adb reverse`, as a
// developer's phone does, and makes a guest account there. Each has to see the other come and walk (the phone under a
// finger that drags), the desktop player has to get the greeting of a tap on Hi, and the server has to hear from an
// Android. Then the app is left with Home and frozen, as Android does to apps that stay in the background, until the
// server has removed its player; brought back, it has to be in the game again. Then taps on "Delete account" and "Delete" have to delete the account: the desktop player sees the player
// leave, and the next start of the app makes a new account. It needs what try-multiplayer.mjs needs (the server
// library, or SPACE3D_SERVER_NATIVE; the engine library; tools/build-dotnet.sh; a release build of Space3d.Server),
// and the APK of the arena, made with the template's android folder (dotnet-android.yml). Logs go to
// artifacts/multiplayer-android, pictures to artifacts/pictures.
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { artifacts, dotnet, freePort, root } from "./parts.mjs";
import { built, desktop, player, SYSTEMS } from "./player.mjs";
import { pixels, white } from "./screen.mjs";

const apk = process.argv[2];
if (!apk) {
  console.error("usage: node tools/try-android-multiplayer.mjs <apk> [--player-there]");
  process.exit(1);
}
// .NET names the APK after the app's id.
const app = path.basename(apk).replace(/(-Signed)?\.apk$/, "");
const activity = `${app}/org.spacecorps.space3d.MainActivity`;
const sdk = process.env.ANDROID_HOME ?? process.env.ANDROID_SDK_ROOT;
const adb = sdk ? path.join(sdk, "platform-tools", "adb") : "adb";
const system = { "win32-x64": "win-x64", "linux-x64": "linux-x64", "darwin-arm64": "osx-arm64" }[`${process.platform}-${process.arch}`];
const out = path.join(artifacts, "multiplayer-android"), pictures = path.join(artifacts, "pictures");
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
mkdirSync(pictures, { recursive: true });

const options = { maxBuffer: 64 * 1024 * 1024, windowsHide: true, timeout: 180_000 };
const run = (...args) => execFileSync(adb, args, { ...options, encoding: "utf8" });
const shell = (...args) => run("shell", ...args);
/** What the app said: the game's lines, the engine's warnings, and what ended it, if something did; with `more`, such
 * as only one process. */
const phone = (...more) => run("logcat", "-d", "-v", "brief", ...more, "-s", "space3d:V", "RustStdoutStderr:V", "AndroidRuntime:E", "DEBUG:F", "DOTNET:V");
/** Whether a log reports a crash of this app, in Java or native. The system reports those of every app of the emulator
 * under the same tags, and another's crash is none of the game. */
const crashed = (said) => said.includes(`Process: ${app},`) || said.includes(`>>> ${app} <<<`);
const pid = () => spawnSync(adb, ["shell", "pidof", app], { ...options, encoding: "utf8" }).stdout.trim();
const count = (text, part) => text.split(part).length - 1;

/** The programs that this test started and that still run. */
const running = new Set();

/** A program of the test: what it has said so far. Its lines also go to artifacts/multiplayer-android. */
function start(name, program, args, env) {
  const child = spawn(program, args, { cwd: out, env: { ...process.env, NO_COLOR: "1", ...env }, stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
  let said = "";
  for (const stream of [child.stdout, child.stderr]) stream.setEncoding("utf8").on("data", (part) => { said += part; });
  running.add(child);
  child.on("error", (error) => { said += `${error.message}\n`; });
  child.on("close", () => { running.delete(child); writeFileSync(path.join(out, `${name}.log`), said); });
  return { name, said: () => said, over: () => !running.has(child) };
}

function stop() {
  for (const child of running) child.kill();
  for (const port of reversed) spawnSync(adb, ["reverse", "--remove", `tcp:${port}`], options);
}

const programs = [];
const reversed = [];
function fail(why) {
  console.error(`${why}\n--- the phone ---\n${phone().slice(-6000)}`);
  for (const one of programs) console.error(`--- ${one.name} ---\n${one.said().slice(-3000)}`);
  writeFileSync(path.join(pictures, "multiplayer-android.log"), run("logcat", "-d"));
  for (const one of programs) writeFileSync(path.join(out, `${one.name}.log`), one.said());
  stop();
  process.exit(1);
}

async function until(what, seconds, check) {
  for (const end = Date.now() + seconds * 1000; ; await sleep(1000)) {
    if (check()) return;
    const gone = programs.find((program) => program.over());
    if (gone) fail(`${gone.name} ended before ${what}`);
    if (Date.now() > end) fail(`no ${what} after ${seconds} s`);
  }
}

/** A picture of the screen, kept as `name`. */
function picture(name) {
  const png = execFileSync(adb, ["exec-out", "screencap", "-p"], options);
  writeFileSync(path.join(pictures, `${name}.png`), png);
  return pixels(png);
}

/** Where the white label of a button is in a part of the screen, given as shares of it, once a picture shows it. */
async function label(name, what, left, top, right, bottom) {
  let found;
  // One picture can miss it, with a dialog of a busy system over the game or a frame not drawn: another is taken.
  await until(what, 60, () => {
    found = white(picture(name), left, top, right, bottom);
    if (found.count < 10) shell("am", "broadcast", "-a", "android.intent.action.CLOSE_SYSTEM_DIALOGS");
    return found.count >= 10;
  });
  return [Math.round(found.x), Math.round(found.y)];
}

/** Tap where `button` says, until `done`: a system still busy with its start can drop a tap. */
async function press(what, button, done) {
  let [x, y] = await button();
  shell("input", "tap", `${x}`, `${y}`);
  let since = Date.now();
  await until(what, 90, () => {
    if (done()) return true;
    if (Date.now() - since > 20_000) {
      shell("am", "broadcast", "-a", "android.intent.action.CLOSE_SYSTEM_DIALOGS");
      shell("input", "tap", `${x}`, `${y}`);
      since = Date.now();
    }
    return false;
  });
}

// The server and the desktop player, as try-multiplayer.mjs builds them.
const library = process.env.SPACE3D_SERVER_NATIVE ?? path.join(artifacts, "server", SYSTEMS[system].server);
if (!existsSync(library)) fail(`the server library is not there: ${library} (tools/build-engine.sh server)`);
if (!process.argv.includes("--player-there")) player(system);
const arena = path.join(root, "samples/arena");
const game = await built(arena);
const { program } = await desktop(arena, system);
const serverBuild = spawnSync(dotnet, ["build", "src/Space3d.Server", "-c", "Release", "--nologo", "-v", "q"], { cwd: root, stdio: "inherit", windowsHide: true });
if (serverBuild.status !== 0) fail("Space3d.Server was not built");

run("wait-for-device");
await until("end of the start of the device", 300, () => shell("getprop", "sys.boot_completed").trim() === "1");
if (shell("getprop", "ro.boot.qemu").trim() !== "1") fail("this is not an emulator");
shell("settings", "put", "secure", "immersive_mode_confirmations", "confirmed");
shell("settings", "put", "global", "hide_error_dialogs", "1");
shell("input", "keyevent", "KEYCODE_WAKEUP");
shell("wm", "dismiss-keyguard");
// The graphics card is in software, so fewer pixels mean more frames.
shell("wm", "size", "540x1200");
shell("wm", "density", "210");
shell("settings", "put", "system", "accelerometer_rotation", "0");
shell("settings", "put", "system", "user_rotation", "1");
await sleep(5000);
shell("am", "broadcast", "-a", "android.intent.action.CLOSE_SYSTEM_DIALOGS");

const port = await freePort(), admin = await freePort();
const server = start("server", dotnet, [path.join(artifacts, "dotnet/bin/Space3d.Server/release/Space3d.Server.dll"), game], {
  SPACE3D_SERVER_NATIVE: library,
  SPACE3D__GAME__BIND: `127.0.0.1:${port}`,
  SPACE3D__GAME__PUBLIC_URL: `ws://127.0.0.1:${port}/play`,
  SPACE3D__PLAYER_SERVICE__BIND: `127.0.0.1:${port}`,
  SPACE3D__ADMIN__BIND: `127.0.0.1:${admin}`,
  // Which platform each player says it is.
  RUST_LOG: "info,space3d_replication::server=debug",
  SPACE3D__LOG__FORMAT: "json",
});
programs.push(server);
let ready = false;
await until("ready server", 120, () => {
  fetch(`http://127.0.0.1:${admin}/readyz`, { signal: AbortSignal.timeout(2000) }).then((response) => (ready ||= response.ok), () => {});
  return ready;
});
// The app asks for a server at its default address; the ticket to a room names the server's own port.
for (const [from, to] of [[7777, port], [port, port]]) {
  run("reverse", `tcp:${from}`, `tcp:${to}`);
  reversed.push(from);
}

run("install", "-r", apk);
shell("pm", "clear", app); // no account of an earlier run
// Large enough that the game's lines are still there at the end.
run("logcat", "-G", "16M");
run("logcat", "-c");
shell("am", "start", "-W", "-n", activity);
let me = "";
await until("player of the phone in the game", 240, () => {
  if (!pid()) fail("the app ended");
  me = /arena: (Guest-\w+) is here, that is me/.exec(phone())?.[1] ?? "";
  return me !== "";
});
console.log(`the phone plays as ${me}`);

// bob walks to and fro and greets for as long as this test runs.
const steps = [];
for (let at = 60; at < 60 * 900; at += 120) steps.push([at, "ArrowRight", "down"], [at + 40, "ArrowRight", "up"], [at + 60, "ArrowLeft", "down"], [at + 100, "ArrowLeft", "up"]);
for (let at = 90; at < 60 * 900; at += 150) steps.push([at, "Space", "down"], [at + 2, "Space", "up"]);
const keys = path.join(out, "bob-keys.txt");
writeFileSync(keys, steps.map((step) => `${step.join(" ")}\n`).join(""));
const bob = start("bob", program, ["--server", `http://127.0.0.1:${port}`, "--name", "bob", "--keys", keys], {
  SPACE3D_HEADLESS: "640x360", SPACE3D_AUDIO: "mock", SPACE3D_DATA_DIR: path.join(out, "data"),
});
programs.push(bob);

await until("each of them seeing the other", 120, () => bob.said().includes(`arena: ${me} is here`) && phone().includes("arena: bob is here"));
await until("bob's walk on the phone", 60, () => phone().includes("arena: bob walks"));
for (const platform of ["Android", "Desktop"]) {
  if (!server.said().includes(`"platform":"${platform}"`)) fail(`the server did not hear from a player on ${platform}`);
}
console.log("the phone and bob see each other, and bob walks on the phone");

// A finger drags to the right until bob sees the phone's player walk.
const screen = picture("multiplayer-android");
const x = Math.round(screen.width * 0.25), y = Math.round(screen.height * 0.6);
const finger = (what, at) => shell("input", "motionevent", what, `${at}`, `${y}`);
finger("DOWN", x);
finger("MOVE", x + Math.round(screen.height * 0.12));
await until(`walk of ${me} as bob sees it`, 90, () => bob.said().includes(`arena: ${me} walks`));
finger("UP", x + Math.round(screen.height * 0.12));
console.log("a finger walks the phone's player, and bob sees it");

const hi = () => label("multiplayer-android-hi", "Hi button at the bottom right", 0.86, 0.75, 1, 1);
await press("greeting of the phone at bob", hi, () => bob.said().includes(`arena: ${me} says "hello from ${me}"`));
console.log("a tap on Hi greets, and bob gets it");

// Left, and frozen as Android freezes apps that stay in the background: the server stops hearing from the player,
// and removes it (after 10 s without a word and 20 s more for it to come back).
const gone = count(bob.said(), `arena: ${me} left`), came = count(bob.said(), `arena: ${me} is here`);
shell("input", "keyevent", "KEYCODE_HOME");
await sleep(2000);
shell("am", "freeze", "--sticky", app);
await until(`word to bob that ${me} left`, 90, () => count(bob.said(), `arena: ${me} left`) > gone);
// Android may end a frozen app of its own accord (for memory, or for a call made into it meanwhile). There is nothing to
// thaw then, and bringing the app back starts it anew, as on a phone. An app that crashed is another matter.
try {
  shell("am", "unfreeze", "--sticky", app);
} catch (error) {
  if (pid()) throw error;
  const said = phone();
  if (crashed(said) || said.includes("the game stopped")) fail("the app crashed while it was away");
  console.log(`Android ended the frozen app:\n${shell("dumpsys", "activity", "exit-info", app)}`);
}
const mark = phone().length;
shell("am", "start", "-W", "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER", "-n", activity);
await until(`${me} back in the game`, 120, () => {
  if (!pid()) fail("the app ended");
  const since = phone().slice(mark);
  return count(bob.said(), `arena: ${me} is here`) > came && since.includes("arena: bob says");
});
console.log("left, frozen and removed by the server, the phone is back in the game once it is brought back");

const account = () => label("multiplayer-android-account", "Delete account button at the top right", 0.6, 0, 1, 0.2);
// (The parts looked in leave out the arena, whose light posts are as white as a label.)
// The question and its two buttons stand in the middle.
let question;
await press("question whether to delete", account, () => white((question = picture("multiplayer-android-question")), 0.25, 0.35, 0.75, 0.75).count > 300);
const yes = () => label("multiplayer-android-question", "Delete button", 0.25, 0.55, 0.5, 0.75);
const left = count(bob.said(), `arena: ${me} left`);
await press("word that the account is deleted", yes, () => phone().includes("arena: your account is deleted"));
await until(`word to bob that ${me} left`, 60, () => count(bob.said(), `arena: ${me} left`) > left);
picture("multiplayer-android-deleted");
console.log("Delete account and Delete deleted the account, and the player left the game");

// The secret of the account is gone from the phone: the next start makes a new one.
shell("am", "force-stop", app);
run("logcat", "-c");
shell("am", "start", "-W", "-n", activity);
let next = "";
await until("player of the phone in the game again", 240, () => {
  next = /arena: (Guest-\w+) is here, that is me/.exec(phone())?.[1] ?? "";
  return next !== "";
});
if (next === me) fail(`the app still plays as ${me}, whose account was deleted`);
console.log(`the next start makes a new account: ${next}`);

const last = pid();
if (!last) fail("the app ended");
// Its own lines, for the word of an exception, and the reports of a crash of it.
if (/the game stopped|Exception/.test(phone(`--pid=${last}`)) || crashed(phone())) fail("the game did not play on");
writeFileSync(path.join(pictures, "multiplayer-android.log"), phone());
shell("am", "force-stop", app);
run("uninstall", app);
shell("wm", "size", "reset");
shell("wm", "density", "reset");
shell("settings", "delete", "system", "user_rotation");
shell("settings", "delete", "system", "accelerometer_rotation");
stop();
console.log("multiplayer on Android: ok");
