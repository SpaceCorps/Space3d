#!/usr/bin/env bash
# Does what a person does who has the bundle (artifacts/bundle) and the .NET SDK, and nothing else: a new
# game from the template, its build, its tests, and its desktop program if the bundle has a player for this
# system. Then headless Chrome plays the page, and the game is built once more over it. In artifacts/try.
set -euo pipefail
cd "$(dirname "$0")/.."
dotnet="${SPACE3D_DOTNET:-dotnet}"
# Git for Windows has a tar without zstd; the one of Windows reads .zst and .zip. The Android part brings the template
# again, so unzip may not ask before it writes over it.
unpack() { if [ -x /c/Windows/System32/tar.exe ]; then /c/Windows/System32/tar.exe -xf "$1" -C "$2"; elif [[ "$1" == *.zip ]]; then unzip -qo "$1" -d "$2"; else tar -xf "$1" -C "$2"; fi; }
(cd artifacts/bundle && sha256sum -c space3d-dotnet-SHA256SUMS)
rm -rf artifacts/try
mkdir -p artifacts/try/space3d
unpack artifacts/bundle/space3d-dotnet-web.tar.zst artifacts/try/space3d
for zip in artifacts/bundle/space3d-dotnet-*.zip; do unpack "$zip" artifacts/try/space3d; done
cp -r artifacts/try/space3d/template/. artifacts/try/
cd artifacts/try
"$dotnet" build
"$dotnet" run --project tests
for program in bin/desktop/*/"Gem Hunt.exe" bin/desktop/*/"Gem Hunt"; do
  [ -f "$program" ] || continue
  SPACE3D_HEADLESS=1 SPACE3D_HEADLESS_UNPACED=1 SPACE3D_AUDIO=mock SPACE3D_EXIT_AFTER_FRAMES=300 "./$program"
  break # one program; Git Bash would find the .exe under both names
done
"$dotnet" build serve.cs
# The server of multiplayer games, if the bundle has one for this system: it starts and knows its settings.
for server in space3d/server/*/Space3d.Server space3d/server/*/Space3d.Server.exe; do
  [ -f "$server" ] || continue
  "./$server" --print-default-config > /dev/null
  break
done
cd ../..
if [ "${1:-}" != no-page ]; then node tools/play-template.mjs artifacts/try; fi
# Built again over a page that only looks like the bundle's: a part of the same size and date, as one of an older
# bundle can be, with a compressed copy made by hand. The part is copied anew, the copy goes, and game.json names the
# server of Space3dServer.
cd artifacts/try
tr a-z A-Z < space3d/page/bundle.json > bin/page/bundle.json
touch -r space3d/page/bundle.json bin/page/bundle.json
echo old > bin/page/bundle.json.br
"$dotnet" build -p:Space3dServer=https://game.example.com
cmp space3d/page/bundle.json bin/page/bundle.json
[ ! -e bin/page/bundle.json.br ] || { echo "bin/page/bundle.json.br is still there" >&2; exit 1; }
node -e 'const { server } = JSON.parse(require("node:fs").readFileSync("bin/page/game/game.json", "utf8"));
  if (server !== "https://game.example.com") throw new Error(`game.json names the server ${server}`)'
