// node tools/try-multiplayer.mjs [--player-there]
// A multiplayer game from both ends, without a window: Space3d.Server runs samples/arena on 127.0.0.1, and two
// desktop players walk and greet by scripted keys. Each has to see the other come and walk, get both greetings, and
// see them counted by the server. The connection of one is cut once on the way: it has to come back to the same
// thing, and both have to get new greetings. What is waited for is what the players say, not a time: they need not
// start together, and a busy computer only makes it longer.
// It needs the server library (`tools/build-engine.sh server`, or SPACE3D_SERVER_NATIVE), the engine library (as
// try-player.mjs) and tools/build-dotnet.sh. The logs go to artifacts/multiplayer, the pictures to artifacts/pictures.
import { spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import net from "node:net";
import path from "node:path";
import { artifacts, dotnet, root } from "./parts.mjs";
import { desktop, player, SYSTEMS } from "./player.mjs";

const system = { "win32-x64": "win-x64", "linux-x64": "linux-x64", "darwin-arm64": "osx-arm64" }[`${process.platform}-${process.arch}`];
if (!system) throw new Error(`there is no desktop player for ${process.platform} ${process.arch}`);
const out = path.join(artifacts, "multiplayer"), pictures = path.join(artifacts, "pictures");
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
mkdirSync(pictures, { recursive: true });

const library = process.env.SPACE3D_SERVER_NATIVE
  ?? path.join(artifacts, "server", SYSTEMS[system].library.replace("native", "server"));
if (!existsSync(library)) throw new Error(`the server library is not there: ${library} (tools/build-engine.sh server)`);

// Keys at ticks of each player's own game (60 a second), for as long as it runs: it walks to and fro, and greets
// every two and a half seconds.
function keys(there, back, offset) {
  const steps = [];
  for (let at = 60 + offset; at < 7200; at += 120) steps.push([at, there, "down"], [at + 40, there, "up"], [at + 60, back, "down"], [at + 100, back, "up"]);
  for (let at = 90 + offset; at < 7200; at += 150) steps.push([at, "Space", "down"], [at + 2, "Space", "up"]);
  return steps.map((step) => `${step.join(" ")}\n`).join("");
}
const players = { alice: keys("ArrowRight", "ArrowLeft", 0), bob: keys("ArrowUp", "ArrowDown", 30) };
const names = Object.keys(players);

/** A port of this computer that nobody listens on. */
const freePort = () => new Promise((done, failed) => {
  const server = net.createServer().on("error", failed);
  server.listen(0, "127.0.0.1", () => {
    const { port } = server.address();
    server.close(() => done(port));
  });
});

/** Passes connections on to `port`, and can cut all of them, as a network does. */
async function proxy(port) {
  const open = new Set();
  const server = net.createServer((from) => {
    const to = net.connect(port, "127.0.0.1");
    const cut = () => { from.destroy(); to.destroy(); open.delete(cut); };
    open.add(cut);
    from.on("error", cut).on("close", cut);
    to.on("error", cut).on("close", cut);
    from.pipe(to);
    to.pipe(from);
  });
  await new Promise((ready) => server.listen(0, "127.0.0.1", ready));
  return {
    port: server.address().port,
    cut: () => { const count = open.size; for (const one of [...open]) one(); return count; },
    close: () => { for (const one of [...open]) one(); server.close(); },
  };
}

/** The programs that this test started and that still run. */
const running = new Set();

/** A program of the test: what it has said so far, and how it ended. Its lines also go to artifacts/multiplayer. */
function start(name, program, args, env) {
  const child = spawn(program, args, { cwd: out, env: { ...process.env, NO_COLOR: "1", ...env }, stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
  let said = "";
  for (const stream of [child.stdout, child.stderr]) stream.setEncoding("utf8").on("data", (part) => { said += part; });
  running.add(child);
  const ended = new Promise((done) => {
    child.on("error", (error) => { said += `${error.message}\n`; });
    child.on("close", (code, signal) => {
      running.delete(child);
      writeFileSync(path.join(out, `${name}.log`), said);
      done(code ?? signal);
    });
  });
  return { name, ended, said: () => said, over: () => !running.has(child) };
}

/** Wait until `done`, while everything that has to run still does. */
async function until(what, done, seconds, needed) {
  const end = Date.now() + seconds * 1000;
  while (!(await done())) {
    const gone = needed.find((program) => program.over());
    if (gone || Date.now() > end) throw new Error(`${gone ? `${gone.name} ended` : `${seconds} seconds passed`} before ${what}`);
    await new Promise((next) => setTimeout(next, 100));
  }
}

const count = (text, part) => text.split(part).length - 1;

/** How often a player was greeted by `name`, and the most that the server has counted for it. */
const greetings = (text, name) => ({
  got: count(text, `arena: ${name} says "hello from ${name}"`),
  counted: Math.max(0, ...[...text.matchAll(new RegExp(`arena: ${name} greeted (\\d+) times`, "g"))].map((found) => Number(found[1]))),
});

function expect(program, part, times) {
  const found = count(program.said(), part);
  if (times === undefined ? found === 0 : found !== times)
    throw new Error(`${program.name} should say ${JSON.stringify(part)}${times === undefined ? "" : ` ${times} times`}, and says it ${found} times`);
}

if (!process.argv.includes("--player-there")) player(system);
const { folder, program } = await desktop(path.join(root, "samples/arena"), system);
const built = spawnSync(dotnet, ["build", "src/Space3d.Server", "-c", "Release", "--nologo", "-v", "q"], { cwd: root, stdio: "inherit", windowsHide: true });
if (built.status !== 0) throw new Error("Space3d.Server was not built");

const [port, admin] = [await freePort(), await freePort()];
const between = await proxy(port);
const started = [];
try {
  const server = start("server", dotnet, [path.join(artifacts, "dotnet/bin/Space3d.Server/release/Space3d.Server.dll"), path.join(folder, "game")], {
    SPACE3D_SERVER_NATIVE: library,
    SPACE3D__GAME__BIND: `127.0.0.1:${port}`,
    SPACE3D__GAME__PUBLIC_URL: `ws://127.0.0.1:${port}/play`,
    SPACE3D__PLAYER_SERVICE__BIND: `127.0.0.1:${port}`,
    SPACE3D__ADMIN__BIND: `127.0.0.1:${admin}`,
  });
  started.push(server);
  await until("the server was ready", async () => {
    try {
      return (await fetch(`http://127.0.0.1:${admin}/readyz`, { signal: AbortSignal.timeout(2000) })).ok;
    } catch {
      return false;
    }
  }, 60, [server]);

  // alice is told the address, through the proxy; bob reads it from his game.json.
  const bobs = path.join(out, "bob");
  cpSync(path.join(folder, "game"), bobs, { recursive: true });
  const about = JSON.parse(readFileSync(path.join(bobs, "game.json"), "utf8"));
  writeFileSync(path.join(bobs, "game.json"), JSON.stringify({ ...about, server: `ws://127.0.0.1:${port}/play` }));
  const where = { alice: ["--server", `ws://127.0.0.1:${between.port}/play`], bob: [bobs] };

  const both = Object.entries(players).map(([name, keys]) => {
    const file = path.join(out, `${name}-keys.txt`);
    writeFileSync(file, keys);
    const picture = path.join(pictures, `multiplayer-${name}.png`);
    rmSync(picture, { force: true });
    const one = start(name, program, [...where[name], "--name", name, "--keys", file], {
      SPACE3D_HEADLESS: "640x360", SPACE3D_AUDIO: "mock",
      // The picture ends the player: after about forty seconds, much more than what follows needs.
      SPACE3D_SCREENSHOT: picture, SPACE3D_SCREENSHOT_AT_FRAME: "2400", SPACE3D_EXIT_AFTER_FRAMES: "3600",
    });
    started.push(one);
    return { ...one, picture };
  });
  const [alice, bob] = both;

  await until("each saw both walk, got both greetings and saw them counted", () => both.every((one) => names.every((name) =>
    one.said().includes(`arena: ${name} walks`) && greetings(one.said(), name).got > 0 && greetings(one.said(), name).counted > 0)), 90, [server, ...both]);
  const mark = alice.said().length;
  if (between.cut() === 0) throw new Error("there was no connection of alice to cut");
  console.log("alice's connection is cut");
  await until("alice came back", () => {
    const since = alice.said().slice(mark);
    const lost = since.indexOf("arena: Reconnecting");
    return lost >= 0 && since.indexOf("arena: Online", lost) >= 0;
  }, 60, [server, ...both]);
  const before = both.map((one) => names.map((name) => greetings(one.said(), name)));
  await until("both got new greetings", () => both.every((one, at) => names.every((name, n) => {
    const now = greetings(one.said(), name);
    return now.got > before[at][n].got && now.counted > before[at][n].counted;
  })), 60, [server, ...both]);
  for (const one of both) {
    // The one whose connection was cut kept its thing. (Looked at now: at the end, one ends before the other.)
    for (const name of names) expect(one, `arena: ${name} left`, 0);
  }
  expect(bob, "arena: Reconnecting", 0);

  // Where pictures are drawn without a graphics card, the frames up to the picture take minutes.
  const codes = await Promise.race([Promise.all(both.map((one) => one.ended)), new Promise((_, failed) => setTimeout(() => failed(new Error("the players did not end")), 300_000).unref())]);
  for (const [at, one] of both.entries()) {
    const summary = one.said().split("\n").find((line) => /^space3d player: \d+ ticks/.test(line));
    if (codes[at] !== 0 || !summary || /stopped/.test(summary)) throw new Error(`${one.name} ended with ${codes[at]}`);
    console.log(`${one.name}: ${summary.trim()}`);
    expect(one, "arena: Online");
    expect(one, `arena: ${one.name} is here, that is me`);
    for (const name of names) expect(one, `arena: ${name} is here`);
    if (!existsSync(one.picture)) throw new Error(`${one.name} drew no picture`);
  }

  // The server ends when it is drained, and it saw nothing go wrong.
  const drained = await fetch(`http://127.0.0.1:${admin}/admin/v1/drain`, { method: "POST" });
  if (!drained.ok) throw new Error(`the drain was answered with ${drained.status}`);
  const code = await Promise.race([server.ended, new Promise((done) => setTimeout(() => done("still running"), 30_000).unref())]);
  if (code !== 0) throw new Error(`the server ended with ${code}`);
  if (/\bERROR\b|panicked/.test(server.said())) throw new Error("the server logged an error");
  console.log("each player saw the other walk, got both greetings and saw them counted; alice came back after the cut, and both got new ones");
} catch (error) {
  for (const one of started) console.error(`----- ${one.name} -----\n${one.said().slice(-6000)}`);
  throw error;
} finally {
  for (const child of running) child.kill();
  between.close();
  // Their logs are written as they end.
  await Promise.all(started.map((one) => one.ended));
}
