// node tools/measure/break.mjs: what the page does when something goes wrong (artifacts/measured/break.txt).
// A step fails when it does not say what it should. With a word behind it only the steps with that word in their name.
import { cpSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import path from "node:path";
import { artifacts } from "../parts.mjs";
import { open, sleep } from "../chrome.mjs";
import { serve } from "../serve.mjs";
import { ready, say } from "./common.mjs";

const log = (line) => say("break.txt", line);
const game = path.join(artifacts, "broken/roll-and-collect");
rmSync(game, { recursive: true, force: true });
cpSync("samples/roll-and-collect", game, { recursive: true });
const source = path.join(game, "src/Game.cs");
const original = readFileSync(source, "utf8").replaceAll("\r\n", "\n");
const ODD = "\npublic sealed class Odd : Exception { public override string Message => throw new Exception(); }\n";
const server = await serve(game);
const out = path.join(artifacts, "chrome-break");
let chrome = await open(`${server.url}?live`, out);
const error = () => chrome.evaluate(`document.getElementById("error").textContent`);
const ticks = () => chrome.evaluate("halves.numbers().ticks");
const change = async (from, to, wait = 4000) => { if (!original.includes(from)) throw new Error(from); writeFileSync(source, original.replace(from, () => to) + ODD); await sleep(wait); };
const step = async (name, expected, what) => {
  if (process.argv[2] && !name.includes(process.argv[2])) return;
  try {
    const said = await what(), good = expected.test(said);
    log(`${name}: ${good ? "" : "NOT AS EXPECTED: "}${said}`);
    if (!good) process.exitCode = 1;
  } catch (err) { log(`${name}: FAILED ${err}`); process.exitCode = 1; }
};
const until = async (is, ms = 60000) => { for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) { const it = await is(); if (it) return it; } return null; };
/** The error panel, as soon as something is in it. */
const complaint = async (ms) => (await until(error, ms)) ?? "";
/** Put this into Ball.Tick and see what the page says; then a good build has to play again. */
const inTick = async (code) => {
  await change("var stick = Input.Stick(\"move\");", `${code}\n        var stick = Input.Stick("move");`, 0);
  const said = (await complaint()).split("\n").slice(0, 2).join(" ");
  const from = await ticks();
  await change("Jump = 5.5f", `Jump = 5.${Date.now()}f`, 0);
  const plays = await until(async () => !(await error()) && await chrome.evaluate("window.halves?.numbers().ticks").catch(() => 0) !== from);
  return `${said} | then a good build: ${plays ? "plays" : `does not play, "${await error()}"`}`;
};
log(`\n${new Date().toISOString()}`);
await ready(chrome);

await step("an exception in Ball.Tick", /IndexOutOfRangeException.*\n.*in Ball\.Tick on "ball"\n.*at Ball\.Tick in src\/Game\.cs:line (\d+)\n.*that is line \1$/s, async () => {
  await change("if (Position.Y < -10f)\n        {\n            Position = start;", "if (Time.Tick > 60)\n        {\n            int[] none = []; none[7] = 1;\n            Position = start;", 8000);
  const shown = await error();
  await chrome.shot("exception.png");
  return `${shown}that is line ${readFileSync(source, "utf8").split("\n").findIndex((line) => line.includes("none[7]")) + 1}`;
});
await step("the next good build after it", /panel "", [1-9]/, async () => {
  await change("Jump = 5.5f", "Jump = 5.6f");
  const from = await ticks();
  await sleep(1500);
  return `error panel "${await error()}", ${await ticks() - from} ticks in 1.5 s`;
});
await step("a wrong field in the scene file", /Ball\.Speed of "ball" is not a Single.*mended: ""/, async () => {
  const scene = path.join(game, "assets/scene.ron"), was = readFileSync(scene, "utf8");
  writeFileSync(scene, was.replace('"Speed": 6.0', '"Speed": "fast"'));
  await sleep(4000);
  const shown = (await error()).split("\n")[0];
  writeFileSync(scene, was);
  await sleep(4000);
  return `${shown} | and mended: "${await error()}"`;
});
await step("window resized to 500 x 900", /500 x 900, error ""/, async () => {
  await chrome.size(500, 900);
  await sleep(1500);
  await chrome.shot("resized.png");
  const size = await chrome.evaluate(`[space3d.width, space3d.height]`);
  await chrome.size(1280, 800);
  return `canvas ${size.join(" x ")}, error "${await error()}"`;
});
await step("tab hidden for 5 s", /hidden.*error ""/, async () => {
  const from = await ticks();
  const { targetId } = await chrome.send("Target.createTarget", { url: "about:blank" });
  await chrome.send("Target.activateTarget", { targetId });
  await sleep(5000);
  const hidden = await chrome.evaluate("document.visibilityState"), during = await ticks() - from;
  await chrome.send("Target.closeTarget", { targetId });
  await chrome.send("Page.bringToFront", {}, chrome.page);
  await sleep(1500);
  return `the page was ${hidden}, ${during} ticks meanwhile, ${await ticks() - from - during} in the 1.5 s after, error "${await error()}"`;
});
await step("the page loaded ten times", /, more at the end than before: no$/, async () => {
  const sizes = [];
  for (let i = 0; i < 10; i++) {
    await chrome.send("Page.navigate", { url: `${server.url}?live&n=${i}` }, chrome.page);
    await sleep(500);
    await ready(chrome);
    sizes.push(await chrome.evaluate("Object.values(halves.memory()).map((b) => Math.round(b / 1048576))"));
  }
  return `memory of the two modules in MB each time: ${sizes.map((one) => one.join("+")).join(", ")}, more at the end than before: ${[0, 1].some((i) => Math.max(...sizes.slice(5).map((one) => one[i])) > Math.max(...sizes.slice(0, 5).map((one) => one[i]))) ? "yes" : "no"}`;
});
await step("a method that calls itself", /calls go too deep.*in Ball\.Tick.*good build: plays/, () => inTick("Deep(1); int Deep(int i) => Deep(i + 1) + 1;"));
await step("an exception whose text throws", /Odd: \(its text cannot be shown.*in Ball\.Tick.*good build: plays/, () => inTick("throw new Odd();"));
await step("a loop that never ends", /This loop does not end: src\/Game\.cs:\d+ .*in Ball\.Tick on "ball".*good build: plays/, () => inTick("while (Speed > 0) { }"));
await step("a sound that is not there", /assets\/no\.wav cannot be played: there is no file.*good build: plays/, () => inTick('Sound.Play("assets/no.wav");'));
await step("a model that is damaged", /assets\/broken\.glb cannot be shown: .*, [1-9]\d* ticks/, async () => {
  writeFileSync(path.join(game, "assets/broken.glb"), "no model");
  const cube = path.join(game, "assets/cube.ron"), was = readFileSync(cube, "utf8");
  writeFileSync(cube, was.replace('"Body": {"kind": "dynamic"},', "").replace('{"Cube": {"size": 0.7}}', '{"File": {"path": "assets/broken.glb"}}'));
  const shown = await complaint(), from = await ticks();
  await sleep(1000);
  const more = await ticks() - from;
  writeFileSync(cube, was);
  rmSync(path.join(game, "assets/broken.glb"));
  await sleep(3000);
  return `${shown}, ${more} ticks in the second after`;
});
await step("a game for another bundle", /compiled for another bundle of the engine \(old\)/, async () => {
  await chrome.send("Fetch.enable", { patterns: [{ urlPattern: "*game.json*" }] }, chrome.page);
  chrome.on("Fetch.requestPaused", ({ requestId }) => chrome.send("Fetch.fulfillRequest", { requestId, responseCode: 200, body: Buffer.from('{"dll":"game.dll","bundle":"old","files":{}}').toString("base64") }, chrome.page));
  await chrome.send("Page.navigate", { url: `${server.url}?bundle` }, chrome.page);
  const shown = await until(() => error().catch(() => ""));
  await chrome.send("Fetch.disable", {}, chrome.page);
  return shown;
});
await step("halves from different builds", /not from the same build, so it does not start .*game started: false/, async () => {
  // The page gets a loader with another layout hash, as an old file in a cache would be.
  await chrome.send("Fetch.enable", { patterns: [{ urlPattern: "*wire.g.js*" }] }, chrome.page);
  chrome.on("Fetch.requestPaused", ({ requestId }) => {
    const old = readFileSync("web/wire.g.js", "utf8").replace(/HASH = "[0-9a-f]+"/, 'HASH = "0123456789abcdef"');
    chrome.send("Fetch.fulfillRequest", { requestId, responseCode: 200, responseHeaders: [{ name: "content-type", value: "text/javascript" }, { name: "cross-origin-embedder-policy", value: "require-corp" }], body: Buffer.from(old).toString("base64") }, chrome.page);
  });
  await chrome.send("Page.navigate", { url: `${server.url}?old` }, chrome.page);
  const shown = await until(() => error().catch(() => ""));
  await chrome.shot("different.png");
  return `${shown} (game started: ${await chrome.evaluate("!!window.halves")})`;
});
await chrome.close();
await step("a loop that the guard does not see, in a closed frame", /^the page around it said "The game does not answer.*Most likely a loop in it never ends\."; after restart the game plays/, async () => {
  // A closed frame: the same server, `sandbox` without `allow-same-origin`.
  const proxy = createServer(async (request, response) => {
    if (request.url === "/around") {
      response.writeHead(200, { "content-type": "text/html" });
      return response.end(`<!doctype html><iframe src="/index.html" sandbox="allow-scripts allow-pointer-lock" width="900" height="600"></iframe>
        <script type="module">import { watch } from "./watch.js"; window.said = "";
        window.game = watch(document.querySelector("iframe"), { silent: 6000, onHung: (text) => { window.said = text; } });
        addEventListener("message", ({ data }) => { if (data.space3d === "alive") window.alive = performance.now(); });</script>`);
    }
    const answer = await fetch(new URL(request.url, server.url));
    response.writeHead(answer.status, { "content-type": answer.headers.get("content-type") ?? "", "access-control-allow-origin": "*" });
    response.end(Buffer.from(await answer.arrayBuffer()));
  });
  await new Promise((done) => proxy.listen(0, "127.0.0.1", done));
  try {
    chrome = await open(`http://localhost:${proxy.address().port}/around`, out);
    // The page around has to answer all the time; on a full computer that can take a while.
    let slowest = 0;
    const around = async (what) => {
      const from = Date.now();
      const said = await Promise.race([chrome.evaluate(what), sleep(30000).then(() => { throw new Error("the page around the game hangs as well"); })]);
      slowest = Math.max(slowest, Date.now() - from);
      return said;
    };
    const answers = () => around("performance.now() - window.alive < 2000");
    if (!await until(answers)) return "the game did not start";
    await sleep(8000);
    const calm = await chrome.evaluate("window.said");
    if (calm) return `a game that plays was stopped: ${calm}`;
    const built = async () => (await (await fetch(new URL("game/game.json", server.url))).json()).files["game.dll"];
    const good = await built();
    // No `while`, `do` or `for`: only the frame can help.
    writeFileSync(source, original.replace("var stick = Input.Stick(\"move\");", "again: if (Speed > 0) goto again;\n        var stick = Input.Stick(\"move\");"));
    await until(async () => await built() !== good);
    await chrome.evaluate("window.game.restart(); 1");
    const said = await until(() => around("window.said"), 90000);
    const bad = await built();
    writeFileSync(source, original);
    await until(async () => await built() !== bad);
    await chrome.evaluate("window.said = ''; window.alive = -9999; window.game.restart(); 1");
    const plays = await until(answers);
    await sleep(8000);
    return `the page around it said "${said}"; after restart the game ${plays && await answers() && !await chrome.evaluate("window.said") ? "plays" : "does not play"} (the page around answered within ${slowest} ms)`;
  } finally { proxy.closeAllConnections(); proxy.close(); }
});
await chrome.close();
server.close();
rmSync(path.join(artifacts, "broken"), { recursive: true, force: true });
