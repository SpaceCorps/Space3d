// node tools/try-multiplayer.mjs [--player-there]
// A multiplayer game from both ends, without a window: Space3d.Server runs samples/arena on 127.0.0.1, and two
// desktop players walk and greet by scripted keys. Each has to see the other come and walk, get both greetings, and
// see them counted by the server. The connection of one is cut once on the way: it has to come back to the same
// thing, and greet again.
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

// Keys at ticks (60 a second): each walks and greets, and greets again after the cut.
const players = {
  alice: "300 ArrowRight down\n360 ArrowRight up\n480 Space down\n482 Space up\n1320 Space down\n1322 Space up\n",
  bob: "330 ArrowUp down\n390 ArrowUp up\n540 Space down\n542 Space up\n1380 Space down\n1382 Space up\n",
};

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
      SPACE3D_SCREENSHOT: picture, SPACE3D_SCREENSHOT_AT_FRAME: "1680", SPACE3D_EXIT_AFTER_FRAMES: "3600",
    });
    started.push(one);
    return { ...one, picture };
  });
  const [alice, bob] = both;

  await until("both got both greetings", () => both.every((one) =>
    one.said().includes('alice says "hello from alice"') && one.said().includes('bob says "hello from bob"')), 90, [server, ...both]);
  if (between.cut() === 0) throw new Error("there was no connection of alice to cut");
  console.log("alice's connection is cut");

  const codes = await Promise.race([Promise.all(both.map((one) => one.ended)), new Promise((_, failed) => setTimeout(() => failed(new Error("the players did not end")), 120_000).unref())]);
  for (const [at, one] of both.entries()) {
    const summary = one.said().split("\n").find((line) => /^space3d player: \d+ ticks/.test(line));
    if (codes[at] !== 0 || !summary || /stopped/.test(summary)) throw new Error(`${one.name} ended with ${codes[at]}`);
    console.log(`${one.name}: ${summary.trim()}`);
    expect(one, "arena: Online");
    expect(one, `arena: ${one.name} is here, that is me`);
    for (const other of both) {
      expect(one, `arena: ${other.name} is here`);
      expect(one, `arena: ${other.name} walks`);
      expect(one, `arena: ${other.name} says "hello from ${other.name}"`, 2);
      expect(one, `arena: ${other.name} greeted 2 times`);
      // The one whose connection was cut kept its thing.
      expect(one, `arena: ${other.name} left`, 0);
    }
    if (!existsSync(one.picture)) throw new Error(`${one.name} drew no picture`);
  }
  expect(alice, "arena: Reconnecting");
  if (!alice.said().slice(alice.said().indexOf("arena: Reconnecting")).includes("arena: Online"))
    throw new Error("alice did not come back");
  expect(bob, "arena: Reconnecting", 0);

  // The server ends when it is drained, and it saw nothing go wrong.
  const drained = await fetch(`http://127.0.0.1:${admin}/admin/v1/drain`, { method: "POST" });
  if (!drained.ok) throw new Error(`the drain was answered with ${drained.status}`);
  const code = await Promise.race([server.ended, new Promise((done) => setTimeout(() => done("still running"), 30_000).unref())]);
  if (code !== 0) throw new Error(`the server ended with ${code}`);
  if (/\bERROR\b|panicked/.test(server.said())) throw new Error("the server logged an error");
  console.log("each player saw the other walk, got both greetings and saw them counted; alice came back after the cut");
} catch (error) {
  for (const one of started) console.error(`----- ${one.name} -----\n${one.said().slice(-6000)}`);
  throw error;
} finally {
  for (const child of running) child.kill();
  between.close();
  // Their logs are written as they end.
  await Promise.all(started.map((one) => one.ended));
}
