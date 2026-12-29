// node tools/try-image.mjs [tag]
// The server's Docker image, as the developer of a game makes one: the server of the bundle
// (artifacts/bundle/space3d-dotnet-server-linux-x64.zip) with the web page of samples/arena. Builds it, starts it as
// in production until Docker says that it is healthy, has a guest sign in to it, asks it for the page, and stops it
// with SIGTERM, which it has to answer with 0. Linux with Docker (CI). `try-multiplayer.mjs --image <tag>` then plays
// on it. The build context is artifacts/image.
import { spawnSync } from "node:child_process";
import { randomBytes, randomUUID } from "node:crypto";
import { cpSync, existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { artifacts, root } from "./parts.mjs";
import { built, hostSystem } from "./player.mjs";
import { sleep } from "./chrome.mjs";

const tag = process.argv[2] ?? "space3d-arena-server";
const system = hostSystem();
const zip = path.join(artifacts, "bundle", `space3d-dotnet-server-${system}.zip`);
if (!existsSync(zip)) throw new Error(`${zip} is not there: tools/bundle.sh server`);
const web = path.join(artifacts, "bundle", "space3d-dotnet-web.tar.zst");
if (!existsSync(web)) throw new Error(`${web} is not there: tools/bundle.sh web`);
const context = path.join(artifacts, "image");

/** Run a program; its output, trimmed. A failure is an error with what it said. */
function run(program, args, options = {}) {
  const done = spawnSync(program, args, { cwd: context, encoding: "utf8", windowsHide: true, ...options });
  if (done.status !== 0) throw new Error(`${program} ${args.join(" ")}: ${done.error?.message ?? done.stderr ?? done.status}`);
  return done.stdout?.trim() ?? "";
}
const docker = (...args) => run("docker", args);

rmSync(context, { recursive: true, force: true });
mkdirSync(path.join(context, "space3d"), { recursive: true });
run("unzip", ["-q", zip, "-d", path.join(context, "space3d")]);
run("tar", ["-xf", web, "-C", path.join(context, "space3d")]);
// What `dotnet build` of the game makes (game.props): the page's parts, with the game in game/.
cpSync(path.join(context, "space3d/page"), path.join(context, "bin/page"), { recursive: true });
cpSync(await built(path.join(root, "samples/arena")), path.join(context, "bin/page/game"), { recursive: true });
// A game/ left in the server's folder, as an earlier run there leaves one. The image plays the game of the page: it
// would not start with this one.
mkdirSync(path.join(context, "space3d/server", system, "game"), { recursive: true });
writeFileSync(path.join(context, "space3d/server", system, "game/game.json"), "{}");
run("docker", ["build", "-f", "space3d/server/Dockerfile", "-t", tag, "."], { stdio: "inherit" });
console.log(`image: ${docker("image", "inspect", "-f", "{{.Size}}", tag)} bytes`);

const name = `${tag}-check`.replace(/[^a-zA-Z0-9_.-]/g, "-");
spawnSync("docker", ["rm", "-f", name], { stdio: "ignore" });
try {
  // As in production, with secrets of its own, reached through a port of this computer.
  docker("run", "-d", "--name", name, "-p", "127.0.0.1::7777",
    "-e", `SPACE3D_KEYS=k1:${randomBytes(32).toString("base64")}`,
    "-e", `SPACE3D_ADMIN_TOKENS=${randomBytes(32).toString("hex")}`, tag);
  const health = () => docker("inspect", "-f", "{{.State.Status}} {{.State.Health.Status}}", name);
  const start = Date.now();
  while (!health().endsWith(" healthy")) {
    if (Date.now() - start > 120_000 || !health().startsWith("running")) throw new Error(`not healthy: ${health()}`);
    await sleep(500);
  }
  console.log(`healthy after ${((Date.now() - start) / 1000).toFixed(1)} s`);
  const port = docker("port", name, "7777/tcp").split("\n")[0];
  const ready = await fetch(`http://${port}/readyz`);
  if (!ready.ok) throw new Error(`/readyz answered ${ready.status}`);
  // The player service is on the same port: a guest signs in through it.
  const guest = await fetch(`http://${port}/v1/auth/guest`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ device_id: randomUUID(), device_secret: randomBytes(32).toString("hex") }),
  });
  if (!guest.ok || !(await guest.json()).access_token) throw new Error(`a guest could not sign in: ${guest.status}`);
  // The web page of the game is there too, with the game, and a browser asks each time whether its copy is current.
  const page = await fetch(`http://${port}/`);
  if (!page.ok || !(await page.text()).includes('src="./main.js"')) throw new Error(`/ did not give the page: ${page.status}`);
  const dll = await fetch(`http://${port}/game/game.dll`);
  await dll.arrayBuffer();
  const [type, cache, etag] = ["content-type", "cache-control", "etag"].map((name) => dll.headers.get(name));
  if (!dll.ok || type !== "application/octet-stream" || cache !== "no-cache" || !etag)
    throw new Error(`/game/game.dll answered ${dll.status}, ${type}, ${cache}, ETag ${etag}`);
  const unchanged = await fetch(`http://${port}/game/game.dll`, { headers: { "if-none-match": etag } });
  if (unchanged.status !== 304) throw new Error(`/game/game.dll asked again with its ETag: ${unchanged.status}`);
  // What game servers ask of it there takes the server's own random token, not the one of development.
  const fleet = await fetch(`http://${port}/internal/v1/checkpoints`, { headers: { authorization: "Bearer space3d-dev-fleet-token" } });
  if (fleet.status !== 401) throw new Error(`the fleet API answered the development token with ${fleet.status}`);
  const stopping = Date.now();
  docker("stop", "-t", "30", name); // SIGTERM, and SIGKILL only after 30 s
  const code = docker("inspect", "-f", "{{.State.ExitCode}}", name);
  console.log(`stopped with ${code} after ${((Date.now() - stopping) / 1000).toFixed(1)} s`);
  if (code !== "0") throw new Error(`the server ended with ${code} on SIGTERM`);
} finally {
  const logs = spawnSync("docker", ["logs", name], { encoding: "utf8" });
  console.log(`----- ${name} -----\n${`${logs.stdout ?? ""}${logs.stderr ?? ""}`.slice(-6000)}`);
  spawnSync("docker", ["rm", "-f", name], { stdio: "ignore" });
}
