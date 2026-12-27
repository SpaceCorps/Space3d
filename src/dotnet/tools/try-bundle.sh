#!/usr/bin/env bash
# Does what a person does who has the bundle (artifacts/bundle) and the .NET SDK, and nothing else: a new
# game from the template, its build, its tests, and its desktop program if the bundle has a player for this
# system. Then headless Chrome plays the page. In artifacts/try.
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
