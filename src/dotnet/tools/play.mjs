// node tools/play.mjs: plays the sample game by key presses in a headless Chrome, with pictures of it,
// and says for each thing a player expects whether it happened. The pictures go to artifacts/pictures.
import { mkdirSync } from "node:fs";
import path from "node:path";
import { artifacts, root } from "./parts.mjs";
import { open, sleep } from "./chrome.mjs";
import { serve } from "./serve.mjs";

const pictures = path.join(artifacts, "pictures");
mkdirSync(pictures, { recursive: true });
const server = await serve(path.join(root, "samples/roll-and-collect"));
const chrome = await open("about:blank", path.join(artifacts, "chrome-play"));
// Listen in: what is given to the loudspeaker, before Chrome mutes it.
await chrome.send("Page.addScriptToEvaluateOnNewDocument", { source: `
  window.loudest = 0;
  for (const name of ["copyToChannel", "getChannelData"]) {
    const was = AudioBuffer.prototype[name];
    AudioBuffer.prototype[name] = function (...given) {
      const data = was.apply(this, given);
      for (const value of given[0]?.length ? given[0] : []) if (Math.abs(value) > window.loudest) window.loudest = Math.abs(value);
      return data;
    };
  }` }, chrome.page);
await chrome.send("Page.navigate", { url: server.url }, chrome.page);

const BALL = 1, FIRST_CUBE = 4; // slots: the scene has four things
const look = async () => {
  // The first looks can come before the page is there: then there is no #error to read yet.
  const now = await chrome.evaluate(`(() => { const s = window.halves; const error = document.getElementById("error")?.textContent;
    return s ? { ...s.numbers(), all: s.things(), loudest: window.loudest, error } : { error, all: {} }; })()`);
  if (now.error) throw new Error(now.error);
  now.ball = now.all[BALL];
  now.cubes = Object.entries(now.all).filter(([slot]) => slot >= FIRST_CUBE).map(([, cube]) => cube);
  return now;
};
const until = async (what, is, ms = 60000) => {
  const end = Date.now() + ms;
  for (;;) {
    const now = await look();
    if (now.ticks && is(now)) return now;
    if (Date.now() > end) throw new Error(`no ${what}: ${JSON.stringify(now)}`);
    await sleep(8);
  }
};
const KEYS = { ArrowLeft: ["ArrowLeft", 37], ArrowUp: ["ArrowUp", 38], ArrowRight: ["ArrowRight", 39], ArrowDown: ["ArrowDown", 40], Space: [" ", 32] };
const held = new Set();
const press = async (wanted) => {
  for (const code of held) if (!wanted.includes(code)) { held.delete(code); await chrome.up(code, ...KEYS[code]); }
  for (const code of wanted) if (!held.has(code)) { held.add(code); await chrome.down(code, ...KEYS[code]); }
};
/** Roll towards a place, as a player with arrow keys does. */
const steer = (ball, [x, , z]) => {
  // Look ahead: the ball rolls on for a moment.
  const [dx, dz] = [x - ball.at[0] - ball.speed[0] * 0.15, z - ball.at[2] - ball.speed[2] * 0.15];
  return press([...(dx > 0.25 ? ["ArrowRight"] : dx < -0.25 ? ["ArrowLeft"] : []), ...(dz > 0.25 ? ["ArrowDown"] : dz < -0.25 ? ["ArrowUp"] : [])]);
};
const collect = async (score) => {
  const end = Date.now() + 90000;
  for (;;) {
    const now = await look();
    if (now.sounds >= score) { await press([]); return now; }
    if (Date.now() > end) throw new Error(`no score of ${score}: ${JSON.stringify(now)}`);
    const near = now.cubes.filter((cube) => cube.at[1] < 1.5 && Math.abs(cube.at[0]) < 7 && Math.abs(cube.at[2]) < 7)
      .sort((a, b) => Math.hypot(a.at[0] - now.ball.at[0], a.at[2] - now.ball.at[2]) - Math.hypot(b.at[0] - now.ball.at[0], b.at[2] - now.ball.at[2]))[0];
    await steer(now.ball, near?.at ?? [0, 0, 0]);
    await sleep(16);
  }
};

try {
  const start = await until("first ticks", (now) => now.ticks > 30);
  console.log(`starts: ball rests at height ${start.ball.at[1].toFixed(3)}`);
  await chrome.shot(path.join(pictures, "1-start.png"));

  const falling = await until("falling cube", (now) => now.cubes.some((cube) => cube.at[1] > 2 && cube.at[1] < 4));
  console.log(`cubes fall: speed ${falling.cubes.at(-1).speed[1].toFixed(1)} m/s at height ${falling.cubes.at(-1).at[1].toFixed(1)}`);
  await chrome.shot(path.join(pictures, "2-cube-falls.png"));
  await until("cube on the floor", (now) => now.cubes.some((cube) => cube.at[1] < 0.6 && Math.abs(cube.speed[1]) < 0.2));

  const before = await look();
  await press(["ArrowRight"]);
  const rolled = await until("rolling", (now) => now.ball.at[0] - before.ball.at[0] > 1.5);
  console.log(`rolls: x from ${before.ball.at[0].toFixed(2)} to ${rolled.ball.at[0].toFixed(2)} with ArrowRight down`);
  await press([]);

  const one = await collect(1);
  console.log(`collects: ${one.sounds} sound(s) asked for, ${one.cubes.length} cubes left`);
  await chrome.shot(path.join(pictures, "3-first-cube.png"));
  const loud = await until("sound", (now) => now.loudest > 0.01, 5000).catch(() => look());
  console.log(`sound: loudest sample given to the browser ${loud.loudest.toFixed(3)}`);

  await sleep(500);
  await press(["Space"]);
  let jumps = 0, high = 0, up = false;
  for (const end = Date.now() + 2500; Date.now() < end;) {
    const now = await look();
    high = Math.max(high, now.ball.at[1]);
    if (now.ball.speed[1] > 3 && !up) { jumps++; await sleep(250); await chrome.shot(path.join(pictures, "4-jump.png")); }
    up = now.ball.speed[1] > 0.5;
    await sleep(8);
  }
  await press([]);
  console.log(`jumps: ${jumps} time(s) with Space held for 2.5 s, up to ${high.toFixed(2)} m`);

  const five = await collect(5);
  console.log(`collects more: ${five.sounds} sounds, ${five.entities} entities, ${five.bodies} bodies, ${five.meshes} meshes`);
  await chrome.shot(path.join(pictures, "5-score.png"));

  await press(["ArrowRight"]);
  await until("falling", (now) => now.ball.at[1] < -0.5);
  // The key goes up before the picture, which takes its time: the game puts a fallen ball back at the start, and a
  // key that is still down would roll it away again.
  await press([]);
  await chrome.shot(path.join(pictures, "6-falls.png"));
  const back = await until("back", (now) => now.ball.at[1] > 0.4 && Math.abs(now.ball.at[0]) < 1);
  console.log(`falls off and is back at ${back.ball.at.map((v) => v.toFixed(2))}`);
} catch (error) {
  console.log(String(error), chrome.lines.slice(-20).join("\n"));
  await chrome.shot("failed.png");
  process.exitCode = 1;
}
const bad = chrome.lines.filter((line) => /^(error|EXCEPTION)/.test(line) && !line.includes("favicon"));
console.log(`errors in the console: ${bad.length}`, bad.join("\n"));
await chrome.close();
server.close();
