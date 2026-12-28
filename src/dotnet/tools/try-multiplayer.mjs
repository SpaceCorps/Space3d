// node tools/try-multiplayer.mjs [--player-there] [--web] [--image <tag>] [--accounts]
// A multiplayer game from both ends, without a window: Space3d.Server runs samples/arena on 127.0.0.1, and two
// players walk and greet by scripted keys. Both are the desktop player, or with --web alice plays the page in a
// headless Chrome, so that the two kinds meet in one game. Each has to see the other come and walk, get both
// greetings, and see them counted by the server. The connection of alice is cut once on the way: she has to come
// back to the same thing, and both have to get new greetings. What is waited for is what the players say, not a
// time: they need not start together, and a busy computer only makes it longer.
// They give only a name and join at ws://. With --accounts they sign in with guest accounts at http:// and join by
// quick play; a ticket sends them through the proxy, so the cut takes both, and both have to come back. Then both
// play once more, and each, and the room, have to load what was saved the first time, and each has to read from the
// leaderboard the score that the room submitted then. Desktop players then both press M, and have to be matched into a
// duel, one on each team. Then alice makes a lobby with H, bob types its code, both say ready, and the two of them have
// to get a room of their own, which the server knows for a lobby's. With --web and --accounts the server serves the
// page too, and carol opens it at the server's own address: she has to sign in there, told no address and with no CORS
// for that one. With --web the page is also asked for a game of another origin, which it has to refuse.
// It needs the server library (`tools/build-engine.sh server`, or SPACE3D_SERVER_NATIVE), the engine library (as
// try-player.mjs) and tools/build-dotnet.sh; --web also tools/build-site.mjs. With --image the server is the Docker
// image of tools/try-image.mjs, on the network of this computer (Linux); with --accounts as it is set for production.
// The logs go to artifacts/multiplayer (-web, -image, -accounts), the pictures to artifacts/pictures.
import { spawn, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import net from "node:net";
import path from "node:path";
import { open, sleep } from "./chrome.mjs";
import { artifacts, dotnet, root, site } from "./parts.mjs";
import { desktop, player, SYSTEMS } from "./player.mjs";
import { serve } from "./serve.mjs";

const system = { "win32-x64": "win-x64", "linux-x64": "linux-x64", "darwin-arm64": "osx-arm64" }[`${process.platform}-${process.arch}`];
if (!system) throw new Error(`there is no desktop player for ${process.platform} ${process.arch}`);
const web = process.argv.includes("--web");
const image = process.argv.includes("--image") ? process.argv[process.argv.indexOf("--image") + 1] : undefined;
const accounts = process.argv.includes("--accounts");
const kind = `multiplayer${web ? "-web" : ""}${image ? "-image" : ""}${accounts ? "-accounts" : ""}`;
const out = path.join(artifacts, kind), pictures = path.join(artifacts, "pictures");
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
mkdirSync(pictures, { recursive: true });

const library = process.env.SPACE3D_SERVER_NATIVE ?? path.join(artifacts, "server", SYSTEMS[system].server);
if (!image && !existsSync(library)) throw new Error(`the server library is not there: ${library} (tools/build-engine.sh server)`);
if (web && !existsSync(path.join(site, "engine_bg.wasm"))) throw new Error("the page is not there: node tools/build-site.mjs");

// Keys at ticks of each desktop player's own game (60 a second), for as long as it runs: it walks to and fro, and
// greets every two and a half seconds.
function keys(there, back, offset) {
  const steps = [];
  for (let at = 60 + offset; at < 7200; at += 120) steps.push([at, there, "down"], [at + 40, there, "up"], [at + 60, back, "down"], [at + 100, back, "up"]);
  for (let at = 90 + offset; at < 7200; at += 150) steps.push([at, "Space", "down"], [at + 2, "Space", "up"]);
  return steps.map((step) => `${step.join(" ")}\n`).join("");
}
const KEYS = { alice: keys("ArrowRight", "ArrowLeft", 0), bob: keys("ArrowUp", "ArrowDown", 30) };
const names = Object.keys(KEYS);

/** Keys pressed one after another, the first at tick `at`; a number among them waits that many ticks. */
function presses(at, ...pressed) {
  let steps = "";
  for (const key of pressed) {
    if (typeof key === "number") at += key;
    else {
      steps += `${at} ${key} down\n${at + 2} ${key} up\n`;
      at += 4;
    }
  }
  return steps;
}

/** What types a lobby's code in the arena: up and down choose each letter, right goes on to the next one. */
function spell(code) {
  const letters = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
  return [...code].flatMap((letter, place) => {
    const at = letters.indexOf(letter);
    const turns = Array(Math.min(at, letters.length - at)).fill(at <= letters.length / 2 ? "ArrowUp" : "ArrowDown");
    return place ? ["ArrowRight", ...turns] : turns;
  });
}

/** The same for alice on the page, until told to stop. */
function playOn(chrome) {
  let stopped = false;
  const codes = { ArrowRight: 39, ArrowLeft: 37 };
  const done = (async () => {
    for (let turn = 0; !stopped; turn++) {
      const way = turn % 2 ? "ArrowLeft" : "ArrowRight";
      await chrome.down(way, way, codes[way]);
      await sleep(700);
      await chrome.up(way, way, codes[way]);
      await chrome.key("Space", " ", 32, 0, 150);
      await sleep(1000);
    }
  })();
  return () => { stopped = true; return done; };
}

/** A port of this computer that nobody listens on. */
const freePort = () => new Promise((done, failed) => {
  const server = net.createServer().on("error", failed);
  server.listen(0, "127.0.0.1", () => {
    const { port } = server.address();
    server.close(() => done(port));
  });
});

/** Passes connections of a free port on to `port`, and can cut all of them, as a network does. */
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
  await new Promise((ready, failed) => server.once("error", failed).listen(0, "127.0.0.1", ready));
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
  return { name, ended, said: () => said, over: () => !running.has(child), stop: () => child.kill() };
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

/**
 * The page is asked for a game of another origin, which lets any page read it: it has to take nothing from there, as a
 * game's dll runs with all that the page's origin keeps, such as a player's account.
 */
async function refusesAnotherOrigin(page, needed) {
  let asked = 0;
  const elsewhere = createServer((_, response) => {
    asked++;
    response.writeHead(200, { "access-control-allow-origin": "*" }).end("{}");
  });
  await new Promise((ready, failed) => elsewhere.once("error", failed).listen(0, "127.0.0.1", ready));
  const game = `http://127.0.0.1:${elsewhere.address().port}/`;
  const browser = await open(`${page}?game=${encodeURIComponent(game)}`, path.join(out, "elsewhere"), { width: 640, height: 360 });
  try {
    await until("the page refused the game", () => browser.lines.some((line) => line.includes("is of another origin")), 180, needed);
    if (asked) throw new Error(`the page asked another origin for its game, ${asked} times`);
    console.log("the page takes no game from another origin");
  } finally {
    await browser.close();
    elsewhere.closeAllConnections();
    elsewhere.close();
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
if (!image) {
  const built = spawnSync(dotnet, ["build", "src/Space3d.Server", "-c", "Release", "--nologo", "-v", "q"], { cwd: root, stdio: "inherit", windowsHide: true });
  if (built.status !== 0) throw new Error("Space3d.Server was not built");
}

const [port, admin] = [await freePort(), await freePort()];
const between = await proxy(port);
/** The address a player is given: of the server, or of the proxy before it. */
const address = (at) => accounts ? `http://127.0.0.1:${at}` : `ws://127.0.0.1:${at}/play`;
const adminToken = image && accounts ? randomBytes(32).toString("hex") : undefined;
const started = [];
let pages, chrome, stopPlaying;
/** The addresses of the server's own page that carol was given. */
const homes = [];
// What the server serves with --web --accounts: the page with the game in game/, as `dotnet build` of a game makes it.
const webDir = path.join(out, "page");
const container = `space3d-arena-${port}`;
try {
  // The page is served first: the player service has to know its origin.
  if (web) {
    pages = await serve(path.join(root, "samples/arena"));
    if (!pages.first.ok) throw new Error(pages.first.messages.join("\n"));
  }
  // The image has a page of its own (try-image.mjs).
  if (web && accounts && !image) {
    cpSync(site, webDir, { recursive: true });
    cpSync(path.join(folder, "game"), path.join(webDir, "game"), { recursive: true });
  }
  const settings = {
    SPACE3D__GAME__BIND: `127.0.0.1:${port}`,
    // A ticket says where its room is: with accounts behind the proxy too, so that the cut takes both players.
    SPACE3D__GAME__PUBLIC_URL: `ws://127.0.0.1:${accounts ? between.port : port}/play`,
    SPACE3D__PLAYER_SERVICE__BIND: `127.0.0.1:${port}`,
    SPACE3D__ADMIN__BIND: `127.0.0.1:${admin}`,
    ...(accounts && web ? { SPACE3D__PLAYER_SERVICE__CORS_ORIGINS: JSON.stringify([new URL(pages.url).origin]) } : {}),
    ...(accounts && web && !image ? { SPACE3D__GAME__WEB_DIR: webDir } : {}),
  };
  // The image is set for production: players with accounts take it as it is, with secrets of its own; for players who
  // only give a name it is set for development. Either way it shares the network of this computer.
  const inImage = accounts
    ? { ...settings, SPACE3D_KEYS: `k1:${randomBytes(32).toString("base64")}`, SPACE3D_ADMIN_TOKENS: adminToken }
    : { ...settings, SPACE3D__ENV: "dev", SPACE3D__GAME__ALLOW_DEV_AUTH: "true" };
  const server = image
    ? start("server", "docker", ["run", "--rm", "--name", container, "--network", "host",
      ...Object.entries(inImage).flatMap(([name, value]) => ["-e", `${name}=${value}`]),
      image], {})
    : start("server", dotnet, [path.join(artifacts, "dotnet/bin/Space3d.Server/release/Space3d.Server.dll"), path.join(folder, "game")],
      { SPACE3D_SERVER_NATIVE: library, ...settings });
  started.push(server);
  await until("the server was ready", async () => {
    try {
      return (await fetch(`http://127.0.0.1:${admin}/readyz`, { signal: AbortSignal.timeout(2000) })).ok;
    } catch {
      return false;
    }
  }, 60, [server]);
  if (web) await refusesAnotherOrigin(pages.url, [server]);

  // alice is told the address, through the proxy; bob reads it from his game.json.
  const bobs = path.join(out, "bob");
  cpSync(path.join(folder, "game"), bobs, { recursive: true });
  const about = JSON.parse(readFileSync(path.join(bobs, "game.json"), "utf8"));
  writeFileSync(path.join(bobs, "game.json"), JSON.stringify({ ...about, server: address(port) }));
  const where = { alice: ["--server", address(between.port)], bob: [bobs] };

  const players = [];
  if (web) {
    const page = `${pages.url}?server=${encodeURIComponent(address(between.port))}&name=alice`;
    chrome = await open(page, path.join(out, "web"), { width: 640, height: 360 });
    // The console has the lines of the game, as the desktop player writes them.
    const alice = { name: "alice", said: () => chrome.lines.join("\n"), over: () => false, picture: path.join(pictures, `${kind}-alice.png`) };
    players.push(alice);
    rmSync(alice.picture, { force: true });
    // The page takes a while to load; bob's run is timed in frames, so it starts once she is in.
    await until("alice joined", () => alice.said().includes("arena: alice is here, that is me"), 180, [server]);
    stopPlaying = playOn(chrome);
  }
  for (const name of web ? ["bob"] : names) {
    const file = path.join(out, `${name}-keys.txt`);
    writeFileSync(file, KEYS[name]);
    const picture = path.join(pictures, `${kind}-${name}.png`);
    rmSync(picture, { force: true });
    const one = start(name, program, [...where[name], "--name", name, "--keys", file], {
      SPACE3D_HEADLESS: "640x360", SPACE3D_AUDIO: "mock", SPACE3D_DATA_DIR: path.join(out, "data"),
      // The picture ends the player: after about forty seconds, much more than what follows needs.
      SPACE3D_SCREENSHOT: picture, SPACE3D_SCREENSHOT_AT_FRAME: "2400", SPACE3D_EXIT_AFTER_FRAMES: "3600",
    });
    started.push(one);
    players.push({ ...one, picture });
  }
  const alice = players.find((one) => one.name === "alice"), bob = players.find((one) => one.name === "bob");

  await until("each saw both walk, got both greetings and saw them counted", () => players.every((one) => names.every((name) =>
    one.said().includes(`arena: ${name} walks`) && greetings(one.said(), name).got > 0 && greetings(one.said(), name).counted > 0)), 90, [server, ...players]);
  // Without accounts only alice goes through the proxy.
  const cut = accounts ? players : [alice];
  const marks = cut.map((one) => one.said().length);
  if (between.cut() === 0) throw new Error("there was no connection to cut");
  console.log(accounts ? "the connections of both are cut" : "alice's connection is cut");
  await until(accounts ? "both came back" : "alice came back", () => cut.every((one, at) => {
    const since = one.said().slice(marks[at]);
    const lost = since.indexOf("arena: Reconnecting");
    return lost >= 0 && since.indexOf("arena: Online", lost) >= 0;
  }), 60, [server, ...players]);
  const before = players.map((one) => names.map((name) => greetings(one.said(), name)));
  await until("both got new greetings", () => players.every((one, at) => names.every((name, n) => {
    const now = greetings(one.said(), name);
    return now.got > before[at][n].got && now.counted > before[at][n].counted;
  })), 60, [server, ...players]);
  for (const one of players) {
    // Those whose connections were cut kept their things. (Looked at now: at the end, one ends before the other.)
    for (const name of names) expect(one, `arena: ${name} left`, 0);
  }
  if (!accounts) expect(bob, "arena: Reconnecting", 0);
  if (chrome) {
    await chrome.shot(alice.picture);
    await stopPlaying();
    const shown = await chrome.evaluate(`document.getElementById("error").textContent`);
    if (shown) throw new Error(`the page says: ${shown}`);
    console.log("alice: the page in Chrome");
  }

  // Where pictures are drawn without a graphics card, the frames up to the picture take minutes.
  const desktops = players.filter((one) => one.ended);
  const codes = await Promise.race([Promise.all(desktops.map((one) => one.ended)), new Promise((_, failed) => setTimeout(() => failed(new Error("the players did not end")), 300_000).unref())]);
  for (const [at, one] of desktops.entries()) {
    const summary = one.said().split("\n").find((line) => /^space3d player: \d+ ticks/.test(line));
    if (codes[at] !== 0 || !summary || /stopped/.test(summary)) throw new Error(`${one.name} ended with ${codes[at]}`);
    console.log(`${one.name}: ${summary.trim()}`);
  }
  for (const one of players) {
    expect(one, "arena: Online");
    expect(one, `arena: ${one.name} is here, that is me`);
    for (const name of names) expect(one, `arena: ${name} is here`);
    if (!existsSync(one.picture)) throw new Error(`${one.name} drew no picture`);
  }
  // What a run saved, the next one loads: each player their count of visits, and the room its count of their joins.
  if (accounts) {
    for (const one of players) expect(one, "arena: saved visit 1");
    // A player who is gone keeps their place for a while, and would come back to it without joining.
    if (chrome) await chrome.send("Page.navigate", { url: "about:blank" }, chrome.page);
    await until("the room saw both leave", () => names.every((name) =>
      count(server.said(), `arena: ${name} has left`) >= count(server.said(), `arena: ${name} has joined`)), 60, [server]);
    const joins = (name) => Math.max(0, ...[...server.said().matchAll(new RegExp(`arena: ${name} has joined (\\d+) times`, "g"))].map((found) => Number(found[1])));
    const counted = names.map(joins);
    if (counted.includes(0)) throw new Error("the room counted no joins");
    // The room's scores go to the player service after its tick, and the next run reads the board once, at its start:
    // wait until both are on it.
    await until("each player's score was on the leaderboard", async () => {
      try {
        const top = await fetch(`http://127.0.0.1:${port}/v1/leaderboards/arena.greetings`, { signal: AbortSignal.timeout(2000) });
        const rows = top.ok ? await top.json() : [];
        return names.every((name) => rows.some((row) => row.display_name === name));
      } catch {
        return false;
      }
    }, 60, [server]);
    const again = [];
    if (chrome) {
      const mark = chrome.lines.length;
      await chrome.send("Page.navigate", { url: `${pages.url}?server=${encodeURIComponent(address(between.port))}&name=alice` }, chrome.page);
      again.push({ name: "alice", said: () => chrome.lines.slice(mark).join("\n"), over: () => false });
    }
    for (const name of web ? ["bob"] : names) {
      const one = start(`${name}-again`, program, [...where[name], "--name", name], {
        SPACE3D_HEADLESS: "640x360", SPACE3D_AUDIO: "mock", SPACE3D_DATA_DIR: path.join(out, "data"), SPACE3D_EXIT_AFTER_FRAMES: "10800",
      });
      started.push(one);
      again.push(one);
    }
    await until("each loaded what the first run saved, and read the leaderboard", () =>
      again.every((one) => one.said().includes("arena: saved visit 2") && one.said().includes("arena: most greetings: ")) &&
      names.every((name, at) => joins(name) > counted[at]), 180, [server, ...again]);
    // The room put each player's greetings of the first run on the board: at least as many as any player saw.
    for (const one of again) {
      const name = one.name.replace("-again", "");
      const seen = Math.max(...players.map((player) => greetings(player.said(), name).counted));
      const mine = Number(one.said().match(/arena: my best visit: (\d+) greetings/)?.[1]);
      const board = one.said().split("\n").find((line) => line.includes("arena: most greetings: ")) ?? "";
      if (!(mine >= seen) || !board.includes(`${name} ${mine}`) || names.some((other) => !board.includes(`${other} `)))
        throw new Error(`${one.name} should read at least ${seen} greetings of its own on the board, and read ${mine}: ${board}`);
    }
    for (const one of again) one.stop?.();
    await Promise.all(again.map((one) => one.ended));
    console.log("each player, and the room for them, loaded in a second run what was saved in the first");
    console.log("each player read from the leaderboard the score that the room submitted");
    if (!web) {
      const duellists = names.map((name) => {
        const file = path.join(out, `${name}-duel-keys.txt`);
        writeFileSync(file, "180 KeyM down\n182 KeyM up\n");
        const one = start(`${name}-duel`, program, [...where[name], "--name", name, "--keys", file], {
          SPACE3D_HEADLESS: "640x360", SPACE3D_AUDIO: "mock", SPACE3D_DATA_DIR: path.join(out, "data"), SPACE3D_EXIT_AFTER_FRAMES: "10800",
        });
        started.push(one);
        return one;
      });
      await until("both were matched into a duel, one on each team", () =>
        [0, 1].every((team) => new RegExp(`arena: \\w+ is on team ${team} of a duel`).test(server.said())), 180, [server, ...duellists]);
      for (const one of duellists) one.stop();
      await Promise.all(duellists.map((one) => one.ended));
      console.log("both looked for a duel, and were matched into one, on a team each");

      const gathering = (name, keys) => {
        const file = path.join(out, `${name}-lobby-keys.txt`);
        writeFileSync(file, keys);
        const one = start(`${name}-lobby`, program, [...where[name], "--name", name, "--keys", file], {
          SPACE3D_HEADLESS: "640x360", SPACE3D_AUDIO: "mock", SPACE3D_DATA_DIR: path.join(out, "data"), SPACE3D_EXIT_AFTER_FRAMES: "10800",
        });
        started.push(one);
        return one;
      };
      const host = gathering("alice", presses(180, "KeyH", "Enter"));
      const code = () => host.said().match(/arena: lobby ([A-Z0-9]{6}): /)?.[1];
      await until("alice had a lobby", () => code() !== undefined, 180, [server, host]);
      // bob says ready before he is in it, which counts once he is.
      const guest = gathering("bob", presses(180, "KeyJ", ...spell(code()), "Enter", 30, "Enter"));
      // Both are online after their lobby, and see each other there: the one room of the two of them.
      const together = (one, other) => {
        const lobby = one.said().lastIndexOf(`arena: lobby ${code()}: `);
        const since = one.said().slice(lobby);
        return lobby >= 0 && since.includes("arena: Online") && since.includes(`arena: ${other} is here`);
      };
      const byLobby = () => ["alice", "bob"].every((name) => server.said().includes(`arena: ${name} came by a lobby`));
      await until("both gathered, and got one room", () => together(host, "bob") && together(guest, "alice") && byLobby(), 180, [server, host, guest]);
      for (const one of [host, guest]) one.stop();
      await Promise.all([host.ended, guest.ended]);
      console.log("alice made a lobby, bob typed its code, and both got one room");
    }

    if (web) {
      // The server serves the page of the game, and the player service is on the same address: nothing to list for CORS
      // (the server lists only the other page's address).
      const front = await fetch(`http://127.0.0.1:${port}/`);
      if (!front.ok || !(await front.text()).includes('src="./main.js"')) throw new Error(`/ did not give the page: ${front.status}`);
      // The page is told no address. It is not on port 7777, and its name is not that of the default, 127.0.0.1: it
      // takes its own for the server's because the server marks its page.
      homes.push(`http://localhost:${port}`);
      const mark = chrome.lines.length;
      await chrome.send("Page.navigate", { url: `${homes[0]}/?name=carol` }, chrome.page);
      await until("carol joined from the server's own page", () =>
        chrome.lines.slice(mark).some((line) => line.includes("arena: carol is here, that is me")), 180, [server]);
      console.log(`carol: the server's own page at ${homes[0]}, told no address, signed in without CORS`);
    }
  }

  // Cutting the connection is no fault of the page; anything else that it logs as an error is, but for one line for each
  // address: on its first visit the page asks for "settings" before anything is saved there, the server says so with a
  // 404, and Chrome logs every 404 by itself.
  const wrong = chrome?.lines.filter((line) => /^(error|EXCEPTION)|%cERROR|panicked/.test(line) && !/favicon|WebSocket/.test(line)) ?? [];
  for (const at of [address(between.port), ...homes]) {
    const unsaved = wrong.findIndex((line) => /^error: Failed to load resource: .* 404 /.test(line) && line.endsWith(` ${at}/v1/me/data/settings`));
    if (unsaved >= 0) wrong.splice(unsaved, 1);
  }
  if (wrong.length) throw new Error(`the page logged errors:\n${wrong.join("\n")}`);

  // Signed in players are in a room of quick play, with an account kept in their folder; the developer's room is of
  // the mode "play" too.
  if (!/mode(=|":")play\b/.test(server.said())) throw new Error("the server opened no room of the mode play");
  if (accounts && !existsSync(path.join(out, "data", "online.db"))) throw new Error("no account was kept in SPACE3D_DATA_DIR");

  // The server ends when it is drained, and it saw nothing go wrong.
  const drained = await fetch(`http://127.0.0.1:${admin}/admin/v1/drain`, {
    method: "POST", headers: adminToken ? { authorization: `Bearer ${adminToken}` } : {},
  });
  if (!drained.ok) throw new Error(`the drain was answered with ${drained.status}`);
  const code = await Promise.race([server.ended, new Promise((done) => setTimeout(() => done("still running"), 30_000).unref())]);
  if (code !== 0) throw new Error(`the server ended with ${code}`);
  if (/\bERROR\b|panicked/.test(server.said())) throw new Error("the server logged an error");
  console.log(`each player saw the other walk, got both greetings and saw them counted; ${accounts ? "both" : "alice"} came back after the cut, and both got new ones`);
} catch (error) {
  for (const one of started) console.error(`----- ${one.name} -----\n${one.said().slice(-6000)}`);
  if (chrome) console.error(`----- alice (page) -----\n${chrome.lines.join("\n").slice(-6000)}`);
  throw error;
} finally {
  await stopPlaying?.().catch(() => {});
  await chrome?.close();
  pages?.close();
  for (const child of running) child.kill();
  if (image) spawnSync("docker", ["rm", "-f", container], { stdio: "ignore", windowsHide: true });
  between.close();
  // Their logs are written as they end.
  await Promise.all(started.map((one) => one.ended));
}
