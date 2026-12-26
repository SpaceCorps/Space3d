// node tools/try-player.mjs [--window] [--player-there]
// The desktop player of this system, made new (or taken from artifacts/player with --player-there), plays
// samples/roll-and-collect and templates/basic without a window: once with keys and once without, and the two
// pictures have to differ. With --window it plays one more time in a window (on Linux under xvfb-run), so give
// it only where a window may come up.
// The pictures go to artifacts/pictures. It needs the engine library and tools/build-dotnet.sh.
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { artifacts, root } from "./parts.mjs";
import { desktop, player } from "./player.mjs";

const system = { "win32-x64": "win-x64", "linux-x64": "linux-x64", "darwin-arm64": "osx-arm64" }[`${process.platform}-${process.arch}`];
if (!system) throw new Error(`there is no desktop player for ${process.platform} ${process.arch}`);
const pictures = path.join(artifacts, "pictures");
mkdirSync(pictures, { recursive: true });

const games = {
  "samples/roll-and-collect": readFileSync(path.join(root, "samples/roll-and-collect/play.txt"), "utf8"),
  "templates/basic": "10 ArrowUp down\n70 ArrowUp up\n70 ArrowLeft down\n150 ArrowLeft up\n",
};

/** Run the program and give what it said. It has to end well, without a stopped game. */
function play(program, args, env, shown = false) {
  // Windows hides the first window of a program that is started hidden, and a hidden window gets no frames to draw.
  const run = spawnSync(program, args, { encoding: "utf8", env: { ...process.env, ...env }, timeout: 600_000, windowsHide: !shown });
  const said = `${run.stdout ?? ""}${run.stderr ?? ""}`;
  const summary = said.split("\n").find((line) => /^space3d player: \d+ ticks/.test(line));
  if (run.status !== 0 || !summary || /stopped/.test(summary)) throw new Error(`${program} ${args.join(" ")}: ${run.status ?? run.error}\n${said}`);
  return { said, summary: summary.trim() };
}

/** A run without a window that draws the picture of one frame. The same keys draw the same picture. */
function shoot(program, keys, picture) {
  rmSync(picture, { force: true });
  const env = {
    SPACE3D_HEADLESS: "640x360", SPACE3D_HEADLESS_UNPACED: "1", SPACE3D_AUDIO: "mock",
    SPACE3D_SCREENSHOT: picture, SPACE3D_SCREENSHOT_AT_FRAME: "300", SPACE3D_EXIT_AFTER_FRAMES: "1200",
  };
  const { summary } = play(program, keys ? ["--keys", keys] : [], env);
  console.log(`${path.basename(picture)}: ${summary}`);
  return readFileSync(picture);
}

if (!process.argv.includes("--player-there")) player(system);
for (const [game, steps] of Object.entries(games)) {
  const name = path.basename(game);
  const { program } = await desktop(path.join(root, game), system);
  const keys = path.join(artifacts, "games", name, "player-keys.txt");
  mkdirSync(path.dirname(keys), { recursive: true });
  writeFileSync(keys, steps);
  const moved = shoot(program, keys, path.join(pictures, `player-${name}-keys.png`));
  const still = shoot(program, null, path.join(pictures, `player-${name}-still.png`));
  if (moved.equals(still)) throw new Error(`${game}: the keys changed nothing on the screen`);
  if (process.argv.includes("--window")) {
    const picture = path.join(pictures, `player-${name}-window.png`);
    rmSync(picture, { force: true });
    const env = { SPACE3D_AUDIO: "mock", SPACE3D_SCREENSHOT: picture, SPACE3D_SCREENSHOT_AT_FRAME: "60", SPACE3D_EXIT_AFTER_FRAMES: "1200" };
    console.log(`${path.basename(picture)}: ${play(program, ["--keys", keys], env, true).summary}`);
    readFileSync(picture);
  }
}
