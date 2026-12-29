// node tools/player.mjs <system> [game folder]
// The desktop player for <system>, self-contained, in artifacts/player/<system>.
// With a game folder also the game as a program of its own, in artifacts/desktop/<name>-<system>: a built game
// (game.json in it, or in its bin/page/game), or one of sources (src and assets, as in samples/).
//
// The engine library comes from artifacts/native (`tools/build-engine.sh native`, on that system) or from
// SPACE3D_NATIVE; the bundle it is for from SPACE3D_BUNDLE_ID, or from artifacts/references (build-dotnet.sh).
import { execFileSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { about, artifacts, bundleId, compiler, dotnet, filesIn, root } from "./parts.mjs";

/** What each system calls the engine libraries of the player and of the server, and the programs. */
const platforms = {
  win: { node: "win32", library: "space3d.dll", server: "space3d_dotnet_server.dll", exe: ".exe" },
  linux: { node: "linux", library: "libspace3d.so", server: "libspace3d_dotnet_server.so", exe: "" },
  osx: { node: "darwin", library: "libspace3d.dylib", server: "libspace3d_dotnet_server.dylib", exe: "" },
};
export const SYSTEMS = Object.fromEntries(Object.entries(platforms).flatMap(([os, info]) =>
  ["x64", "arm64"].map((arch) => [`${os}-${arch}`, { ...info, arch }])));

export function hostSystem(platform = process.platform, arch = process.arch) {
  return Object.keys(SYSTEMS).find((rid) => SYSTEMS[rid].node === platform && SYSTEMS[rid].arch === arch);
}

/**
 * src/<project> for <system>, self-contained, in artifacts/<folder>/<system>, with its engine library and the
 * bundle it is for. The library comes from artifacts/<from> (`tools/build-engine.sh <from>`, on that system), or
 * from the environment variable named `variable`.
 */
export function program(project, system, { folder, library, from, variable }) {
  const { exe } = SYSTEMS[system] ?? fail(`no such system: ${system} (${Object.keys(SYSTEMS).join(", ")})`);
  const name = SYSTEMS[system][library];
  const runtime = library === "library";
  const engine = process.env[variable] ?? path.join(artifacts, from, runtime ? "runtime" : "", name);
  if (!process.env[variable] && (system !== hostSystem() || !existsSync(engine)))
    fail(`the engine library for ${system} is not there: build it on that system (tools/build-engine.sh ${from}), or name it in ${variable}`);
  const bundle = process.env.SPACE3D_BUNDLE_ID ?? (existsSync(path.join(artifacts, "references")) ? bundleId() : undefined);
  if (!bundle) fail("which bundle the program is for: set SPACE3D_BUNDLE_ID, or run tools/build-dotnet.sh first");
  const out = path.join(artifacts, folder, system);
  rmSync(out, { recursive: true, force: true });
  execFileSync(dotnet, ["publish", path.join(root, "src", project), "-c", "Release", "-r", system, "--self-contained",
    "-p:PublishSingleFile=true", "-p:PublishReadyToRun=true", "-p:DebugType=none", "-o", out, "--nologo"],
    { cwd: root, stdio: "inherit", windowsHide: true });
  if (runtime) {
    // Prebuilt desktop runtimes may dynamically link the matching Rust standard library.
    const dest = path.join(out, "runtime");
    mkdirSync(dest);
    cpSync(engine, path.join(dest, name));
    const directory = path.dirname(engine);
    const licenses = path.join(directory, "rust-licenses");
    if (existsSync(licenses)) cpSync(licenses, path.join(dest, "rust-licenses"), { recursive: true });
    for (const file of readdirSync(directory)) {
      if (/^(std-[a-f0-9]+\.dll|libstd-[a-f0-9]+\.(so|dylib))$/.test(file))
        cpSync(path.join(directory, file), path.join(dest, file));
    }
  } else cpSync(engine, path.join(out, name));
  writeFileSync(path.join(out, "bundle.json"), `${JSON.stringify({ id: bundle })}\n`);
  if (exe === "") chmodSync(path.join(out, project), 0o755);
  return out;
}

/** artifacts/player/<system>: the desktop player. */
export const player = (system) =>
  program("Space3d.Player", system, { folder: "player", library: "library", from: "native", variable: "SPACE3D_NATIVE" });

/** A folder with game.json of the game in `game`: as it is, as `dotnet build` left it, or compiled now. */
export async function built(game) {
  for (const folder of [game, path.join(game, "bin/page/game")]) if (existsSync(path.join(folder, "game.json"))) return folder;
  if (!existsSync(path.join(game, "src"))) fail(`${game} holds no game.json and no src`);
  const out = path.join(artifacts, "games", path.basename(game), "desktop");
  rmSync(out, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  const dll = path.join(out, "game.dll");
  const roslyn = compiler();
  const result = await roslyn.compile(game, dll);
  roslyn.stop();
  if (!result.ok) fail(result.messages.join("\n"));
  cpSync(path.join(game, "assets"), path.join(out, "assets"), { recursive: true });
  writeFileSync(path.join(out, "game.json"), JSON.stringify(about(game, dll, roslyn.bundle)));
  return out;
}

/** artifacts/desktop/<name>-<system>: the player renamed after the game, and the game's files beside it. */
export async function desktop(game, system) {
  const from = await built(path.resolve(game));
  const manifest = JSON.parse(readFileSync(path.join(from, "game.json"), "utf8"));
  const name = (manifest.title ?? path.basename(game)).replace(/[<>:"/\\|?*\x00-\x1f]/g, "");
  const out = path.join(artifacts, "desktop", `${name}-${system}`);
  const made = path.join(artifacts, "player", system);
  rmSync(out, { recursive: true, force: true });
  cpSync(made, out, { recursive: true });
  const { exe } = SYSTEMS[system];
  renameSync(path.join(out, `Space3d.Player${exe}`), path.join(out, `${name}${exe}`));
  // The lines of the dll are for a page; on the desktop .NET reads them from the dll itself.
  if (manifest.lines) delete manifest.files[manifest.lines];
  delete manifest.lines;
  mkdirSync(path.join(out, "game"), { recursive: true });
  for (const file of Object.keys(manifest.files)) cpSync(path.join(from, file), path.join(out, "game", file));
  writeFileSync(path.join(out, "game", "game.json"), JSON.stringify(manifest));
  return { folder: out, program: path.join(out, `${name}${exe}`) };
}

function fail(why) {
  throw new Error(why);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [system, game] = process.argv.slice(2);
  if (!system) fail("usage: node tools/player.mjs <system> [game folder]");
  const out = player(system);
  console.log(`the player: ${out} (${filesIn(out).length} files)`);
  if (game) console.log(`the game: ${(await desktop(game, system)).program}`);
}
