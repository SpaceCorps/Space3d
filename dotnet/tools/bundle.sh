#!/usr/bin/env bash
# The files that others take instead of building Rust, in artifacts/bundle:
#   space3d-dotnet-web.tar.zst     the page's parts, what games are compiled against, the template
#   space3d-dotnet-<system>.zip    the native library of this system, and what tests need
#   space3d-dotnet-player-<system>.zip  the desktop player of this system, for `dotnet build` of a game
#   space3d-dotnet-SHA256SUMS
# With `web`, `native` or `player` only that one. `player` needs the engine library of `native`.
set -euo pipefail
cd "$(dirname "$0")/.."
what="${1:-all}"
case "$what" in all | web | native | player) ;; *) echo "usage: $0 [web|native|player]" >&2; exit 1 ;; esac
if [ "$what" = all ] || [ "$what" = web ]; then
  wasm-opt --version # not left out here, as build-engine.sh does
  bash tools/build-engine.sh web
  bash tools/build-dotnet.sh
  node tools/pack.mjs web
fi
if [ "$what" = all ] || [ "$what" = native ]; then
  bash tools/build-engine.sh native
  "${SPACE3D_DOTNET:-dotnet}" build src/Space3d.Testing -c Release --nologo
  node tools/pack.mjs native
fi
if [ "$what" = all ] || [ "$what" = player ]; then
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) system=linux-x64 ;;
    Darwin-arm64) system=osx-arm64 ;;
    MINGW*-x86_64 | MSYS*-x86_64) system=win-x64 ;;
    *) echo "there is no desktop player for $(uname -s) $(uname -m)" >&2; system= ;;
  esac
  if [ -n "$system" ]; then
    node tools/player.mjs "$system"
    node tools/pack.mjs player "$system"
  elif [ "$what" = player ]; then exit 1; fi
fi
node tools/pack.mjs sums
