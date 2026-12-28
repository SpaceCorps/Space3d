#!/usr/bin/env bash
# The files that others take instead of building Rust, in artifacts/bundle:
#   space3d-dotnet-web.tar.zst     the page's parts, what games are compiled against, the template
#   space3d-runtime-<system>.zip   Rust SDK with the very same desktop runtime
#   space3d-dotnet-<system>.zip    the native library of this system, and what tests need
#   space3d-dotnet-player-<system>.zip  the desktop player of this system, for `dotnet build` of a game
#   space3d-dotnet-server-<system>.zip  the server of a multiplayer game on this system (Linux: with a Dockerfile)
#   space3d-dotnet-android.zip     what an Android app of a game is built from: the engine's libraries, the dlls,
#                                  android.props, and the template
#   space3d-dotnet-ios.zip         what an iOS app of a game is built from: the engine's XCFramework, the dlls,
#                                  ios.props, and the template
#   space3d-dotnet-SHA256SUMS
# With `web`, `native`, `player`, `server`, `android` or `ios` only that one. `player` needs the engine library of
# `native`, and `server` the references of `web`. The last two are not part of all: `android` needs an Android NDK r28
# or newer (ANDROID_NDK_HOME), and with ABIs named (`android x86_64`) makes only those, for a try; `ios` needs a Mac
# with Xcode, the .NET workload `ios` and Rust's two targets for iOS.
set -euo pipefail
cd "$(dirname "$0")/.."
what="${1:-all}"
case "$what" in all | web | native | player | server | android | ios) ;; *) echo "usage: $0 [web|native|player|server|android|ios]" >&2; exit 1 ;; esac
if [ "$what" = all ] || [ "$what" = web ]; then
  wasm-opt --version # not left out here, as build-engine.sh does
  bash tools/build-engine.sh web
  bash tools/build-dotnet.sh
  node tools/pack.mjs web
fi
if [ "$what" = all ] || [ "$what" = native ]; then
  bash tools/build-engine.sh native --archive
  "${SPACE3D_DOTNET:-dotnet}" build src/Space3d.Testing -c Release --nologo
  node tools/pack.mjs native
fi
if [ "$what" = android ]; then
  shift
  bash tools/build-engine.sh android "$@"
  "${SPACE3D_DOTNET:-dotnet}" build src/Space3d.Hosting -c Release --nologo
  node tools/pack.mjs android "$@"
fi
if [ "$what" = ios ]; then
  bash tools/build-engine.sh ios
  "${SPACE3D_DOTNET:-dotnet}" build src/Space3d.Hosting.iOS -c Release --nologo
  node tools/pack.mjs ios
fi
if [ "$what" = all ] || [ "$what" = player ] || [ "$what" = server ]; then
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) system=linux-x64 ;;
    Darwin-arm64) system=osx-arm64 ;;
    MINGW*-x86_64 | MSYS*-x86_64) system=win-x64 ;;
    *) echo "there is no desktop player or server for $(uname -s) $(uname -m)" >&2; system= ;;
  esac
  if [ -z "$system" ] && [ "$what" != all ]; then exit 1; fi
  if [ -n "$system" ] && [ "$what" != server ]; then
    node tools/player.mjs "$system"
    node tools/pack.mjs player "$system"
  fi
  if [ -n "$system" ] && [ "$what" != player ]; then
    bash tools/build-engine.sh server
    node tools/gameserver.mjs "$system"
    node tools/pack.mjs server "$system"
  fi
fi
node tools/pack.mjs sums
