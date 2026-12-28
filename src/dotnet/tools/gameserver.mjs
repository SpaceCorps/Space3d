// node tools/gameserver.mjs <system>
// The server of a multiplayer game for <system> (win-x64, linux-x64, osx-arm64), self-contained, in
// artifacts/gameserver/<system>: Space3d.Server, the engine library of the server and the bundle they are for.
// It plays the game of a folder (bin/page/game of `dotnet build`), or of `page/game` or `game` beside it.
//
// The engine library comes from artifacts/server (`tools/build-engine.sh server`, on that system) or from
// SPACE3D_SERVER_NATIVE; the bundle from SPACE3D_BUNDLE_ID, or from artifacts/references (build-dotnet.sh).
import { pathToFileURL } from "node:url";
import { program } from "./player.mjs";
import { filesIn } from "./parts.mjs";

export const gameServer = (system) =>
  program("Space3d.Server", system, { folder: "gameserver", library: "server", from: "server", variable: "SPACE3D_SERVER_NATIVE" });

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [system] = process.argv.slice(2);
  if (!system) throw new Error("usage: node tools/gameserver.mjs <system>");
  const out = gameServer(system);
  console.log(`the server: ${out} (${filesIn(out).length} files)`);
}
