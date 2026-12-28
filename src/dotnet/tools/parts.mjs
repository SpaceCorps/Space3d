// Shared by the tools: where things are, the compile service, and the files of one game.
import { spawn } from "node:child_process";
import { createHash, randomInt } from "node:crypto";
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { createServer } from "node:http";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { brotliCompressSync, constants } from "node:zlib";

export const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
export const artifacts = path.join(root, "artifacts");
export const site = path.join(artifacts, "site");
export const dotnet = process.env.SPACE3D_DOTNET ?? "dotnet";
/** What games are compiled against, see build-dotnet.sh. */
export const references = path.join(artifacts, "references");

export const brotli = (bytes) =>
  brotliCompressSync(bytes, { params: { [constants.BROTLI_PARAM_QUALITY]: 11, [constants.BROTLI_PARAM_SIZE_HINT]: bytes.length } });

export const filesIn = (folder) => !existsSync(folder) ? [] : readdirSync(folder, { recursive: true, withFileTypes: true })
  .filter((file) => file.isFile())
  .map((file) => path.relative(folder, path.join(file.parentPath, file.name)).replaceAll("\\", "/"))
  .sort();

/** Serve a finished page, as any web server does. */
export async function serveFolder(folder, port) {
  const types = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".wasm": "application/wasm", ".json": "application/json" };
  const server = createServer((request, response) => {
    const file = path.join(folder, decodeURIComponent(new URL(request.url, "http://localhost").pathname).replace(/\/$/, "/index.html"));
    const there = filesIn(folder).includes(path.relative(folder, file).replaceAll("\\", "/"));
    response.writeHead(there ? 200 : 404, { "content-type": types[path.extname(file)] ?? "application/octet-stream" });
    response.end(there ? readFileSync(file) : "");
  });
  await new Promise((ready) => server.listen(port, "127.0.0.1", ready));
  return { url: `http://localhost:${port}/`, close: () => { server.closeAllConnections(); server.close(); } };
}

const picked = new Set();
/**
 * A port of this computer that nobody listens on, for a program that is yet to start: below the ports that systems give
 * to connections (from 32768 up on Linux, 49152 on macOS and Windows), so that no connection takes it before the program
 * listens, which a .NET server does only once it has loaded.
 */
export async function freePort() {
  for (let tries = 0; tries < 100; tries++) {
    const port = randomInt(20_000, 32_000);
    if (picked.has(port)) continue;
    const server = createServer();
    const free = await new Promise((done) => server.once("error", () => done(false)).listen(port, "127.0.0.1", () => done(true)));
    if (!free) continue;
    await new Promise((done) => server.close(done));
    picked.add(port);
    return port;
  }
  throw new Error("no free port between 20000 and 32000");
}

/** Which .NET library a game is compiled against: a game only plays where the same one is. */
export function bundleId() {
  const all = createHash("sha256");
  for (const file of filesIn(references)) all.update(file).update(readFileSync(path.join(references, file)));
  return all.digest("hex").slice(0, 16);
}

/** The site without a game: the engine, .NET and the loader, each with a compressed copy. */
export function makeSite() {
  rmSync(site, { recursive: true, force: true });
  mkdirSync(site, { recursive: true });
  for (const name of ["index.html", "main.js", "loader.js", "watch.js", "wire.g.js"]) cpSync(path.join(root, "web", name), path.join(site, name));
  cpSync(path.join(artifacts, "engine"), site, { recursive: true });
  cpSync(path.join(artifacts, "dotnet/publish/Space3d.Browser/release/wwwroot/_framework"), path.join(site, "_framework"), { recursive: true });
  writeFileSync(path.join(site, "bundle.json"), `${JSON.stringify({ id: bundleId() })}\n`);
  for (const file of filesIn(site)) {
    const bytes = readFileSync(path.join(site, file));
    writeFileSync(path.join(site, `${file}.br`), brotli(bytes));
  }
}

/** The warm compiler: one process that stays. `compile(game folder, dll)` gives {ok, ms, messages}. */
export function compiler() {
  const program = spawn(dotnet, ["exec", path.join(artifacts, "dotnet/bin/Space3d.Compile/release/Space3d.Compile.dll"), references],
    { stdio: ["pipe", "pipe", "inherit"], windowsHide: true, env: { ...process.env, DOTNET_gcServer: "0" } });
  const waiting = [], bundle = bundleId();
  createInterface({ input: program.stdout }).on("line", (line) => waiting.shift()(JSON.parse(line)));
  return {
    /** What the games it makes are for: goes into `game.json`. */
    bundle,
    compile: (game, out) => new Promise((done) => {
      waiting.push(done);
      program.stdin.write(`${JSON.stringify({ game, out })}\n`);
    }),
    stop: () => program.stdin.end(),
  };
}

/** Where the compile service writes which line each part of a dll comes from. */
export const linesOf = (dll) => dll.replace(/\.dll$/, ".lines.json");

/** `game.json`: the files of a game with a version each, and the bundle it was compiled for. */
export function about(game, dll, bundle) {
  const version = (file) => createHash("sha256").update(readFileSync(file)).digest("hex").slice(0, 12);
  const files = { "game.dll": version(dll), "game.lines.json": version(linesOf(dll)) };
  for (const file of filesIn(path.join(game, "assets"))) files[`assets/${file}`] = version(path.join(game, "assets", file));
  return { title: path.basename(game), dll: "game.dll", lines: "game.lines.json", bundle, files };
}
