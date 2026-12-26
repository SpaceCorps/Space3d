// node tools/serve.mjs samples/roll-and-collect [port]
// Plays a game at http://localhost:<port>/ (4780, or 0 for any free one) and builds it again at each change of its files.
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { existsSync, mkdirSync, readFileSync, watch } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { about, artifacts, compiler, filesIn, linesOf, site } from "./parts.mjs";

const TYPES = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".wasm": "application/wasm", ".json": "application/json", ".wav": "audio/wav" };

export async function serve(game, port = 0) {
  game = path.resolve(game);
  const out = path.join(artifacts, "games", path.basename(game));
  mkdirSync(out, { recursive: true });
  const dll = path.join(out, "game.dll");
  let roslyn = compiler();
  const pages = new Set();
  const first = await roslyn.compile(game, dll);
  if (!first.ok) console.error(first.messages.join("\n"));

  const files = { "game.dll": dll, "game.lines.json": linesOf(dll) };
  const server = createServer((request, response) => {
    const { pathname } = new URL(request.url, "http://localhost");
    const name = decodeURIComponent(pathname.slice(1)) || "index.html";
    // With these two headers the page gets a clock that is exact to 5 microseconds.
    const headers = { "cross-origin-opener-policy": "same-origin", "cross-origin-embedder-policy": "require-corp", "cache-control": "no-cache" };
    if (name === "changes") {
      response.writeHead(200, { ...headers, "content-type": "text/event-stream" });
      response.write(":\n\n");
      pages.add(response);
      request.on("close", () => pages.delete(response));
      return;
    }
    if (name === "game/game.json") {
      response.writeHead(200, { ...headers, "content-type": "application/json" });
      response.end(JSON.stringify(about(game, dll, roslyn.bundle)));
      return;
    }
    const inGame = name.startsWith("game/") ? name.slice(5) : null;
    const base = inGame ? game : site;
    const file = files[inGame] ?? path.resolve(base, inGame ?? name);
    if ((!files[inGame] && !file.startsWith(base + path.sep)) || !existsSync(file)) {
      response.writeHead(404, headers);
      response.end();
      return;
    }
    let body = readFileSync(file);
    headers["content-type"] = TYPES[path.extname(file)] ?? "application/octet-stream";
    if (/\bbr\b/.test(request.headers["accept-encoding"] ?? "") && existsSync(`${file}.br`)) {
      body = readFileSync(`${file}.br`);
      headers["content-encoding"] = "br";
    }
    headers["content-length"] = body.length;
    response.writeHead(200, headers);
    response.end(body);
  });
  await new Promise((ready, failed) => server.once("error", failed).listen(port, "127.0.0.1", ready));

  /** What the game is made of. One save can be several events, and only the first of them builds. */
  const content = () => filesIn(game).map((file) => `${file} ${createHash("sha256").update(readFileSync(path.join(game, file))).digest("hex")}`).join("\n");
  let built = content();
  /** Build, and tell every open page. */
  const build = async () => {
    const result = await roslyn.compile(game, dll);
    for (const page of pages) page.write(`data: ${JSON.stringify(result)}\n\n`);
    return result;
  };
  let soon;
  const watcher = watch(game, { recursive: true }, () => {
    clearTimeout(soon);
    // Editors write a file in several steps.
    soon = setTimeout(async () => {
      const now = content();
      if (now === built) return;
      built = now;
      const { ok, ms, messages } = await build();
      console.log(ok ? `built in ${ms} ms` : messages.join("\n"));
    }, 30);
  });
  return {
    url: `http://localhost:${server.address().port}/`, first, build,
    /** For measuring: the next change meets a compiler that was only now started. */
    cold: () => { roslyn.stop(); roslyn = compiler(); },
    close: () => { watcher.close(); roslyn.stop(); server.closeAllConnections(); server.close(); },
  };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { url, first } = await serve(process.argv[2] ?? "samples/roll-and-collect", Number(process.argv[3] ?? 4780));
  console.log(`first build ${first.ms} ms; play at ${url}?live`);
}
