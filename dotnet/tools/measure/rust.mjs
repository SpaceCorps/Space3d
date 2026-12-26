// node tools/measure/rust.mjs <space3d CLI> <project made from the 3d template>: the same change in the Rust
// template (artifacts/measured/rust.txt).
import { spawn } from "node:child_process";
import { existsSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import path from "node:path";
import { artifacts } from "../parts.mjs";
import { open, sleep } from "../chrome.mjs";
import { FIRST_FRAME, busy, load, say, spread } from "./common.mjs";

const [cli, project] = process.argv.slice(2).map((given) => path.resolve(given));
const log = (line) => say("rust.txt", line);
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".json": "application/json" };

const server = createServer((request, response) => {
  const file = path.join(project, "dist", decodeURIComponent(new URL(request.url, "http://localhost").pathname).replace(/\/$/, "/index.html"));
  const there = existsSync(file) && statSync(file).isFile();
  response.writeHead(there ? 200 : 404, { "content-type": TYPES[path.extname(file)] ?? "application/octet-stream", "cache-control": "no-store",
    "cross-origin-opener-policy": "same-origin", "cross-origin-embedder-policy": "require-corp" });
  response.end(there ? readFileSync(file) : "");
}).listen(24791, "127.0.0.1");

/** Milliseconds of cargo's work on the game crate, and of everything after it. Waiting for other builds is not counted. */
const build = (out, more = []) => new Promise((done, fail) => {
  let text = "", compiling, finished;
  const env = { ...process.env, RUSTC_WRAPPER: "", CARGO_PROFILE_DEV_DEBUG: "0", CARGO_PROFILE_DEV_STRIP: "true", CARGO_INCREMENTAL: "0", CARGO_TERM_COLOR: "never" };
  const program = spawn(cli, ["-C", project, "build", "--target", "web", "--out", path.join(project, "dist", out), ...more], { env, windowsHide: true });
  const read = (data) => {
    text += data;
    if (!compiling && text.includes("Compiling rust_ball")) compiling = performance.now();
    if (!finished && text.includes("Finished")) finished = performance.now();
  };
  program.stdout.on("data", read);
  program.stderr.on("data", read);
  program.on("close", (code) => code ? fail(new Error(text.slice(-2000))) : done({ cargo: finished - compiling, rest: performance.now() - finished }));
});

/** From navigation to the first picture on the canvas, with an empty profile (see also start.mjs). */
const start = async (which) => {
  const chrome = await open("about:blank", path.join(artifacts, "chrome-rust"));
  await chrome.send("Page.addScriptToEvaluateOnNewDocument", { source: FIRST_FRAME }, chrome.page);
  await chrome.send("Page.navigate", { url: `http://localhost:24791/${which}/` }, chrome.page);
  for (const end = Date.now() + 120000; ;) {
    const shown = await chrome.evaluate("window.shown").catch(() => null);
    if (shown) {
      await sleep(500);
      await chrome.close();
      return shown;
    }
    if (Date.now() > end) throw new Error(`no picture: ${chrome.lines.join("\n")}`);
    await sleep(50);
  }
};

log(`\n${new Date().toISOString()} ${await busy()}`);
const source = path.join(project, "src/lib.rs"), original = readFileSync(source, "utf8");
if (!original.includes("MAX_SPEED: f32 = 6.0")) throw new Error("src/lib.rs is not as the template makes it");
try {
  const all = [];
  for (let i = 1; i <= 5; i++) {
    load();
    writeFileSync(source, original.replace("MAX_SPEED: f32 = 6.0", `MAX_SPEED: f32 = 6.${i}`));
    const { cargo, rest } = await build("dev");
    const shown = await start("dev");
    all.push(cargo + rest + shown);
    log(`change ${i}: cargo ${Math.round(cargo)} ms, wasm-bindgen and copying ${Math.round(rest)} ms, page to first picture ${Math.round(shown)} ms, together ${Math.round(cargo + rest + shown)} ms; CPU ${load()} % busy`);
  }
  log(`median ${spread(all, 0)[0]} ms`);
} finally {
  writeFileSync(source, original);
}
log(`after: ${await busy()}`);
server.closeAllConnections();
server.close();
