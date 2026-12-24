#!/usr/bin/env bash
# The files that others take instead of building Rust, in artifacts/bundle:
#   space3d-dotnet-web.tar.zst     the page's parts, what games are compiled against, the template
#   space3d-dotnet-<system>.zip    the native library of this system, and what tests need
#   space3d-dotnet-SHA256SUMS
# With `web` or `native` only that one.
set -euo pipefail
cd "$(dirname "$0")/.."
what="${1:-all}"
case "$what" in all | web | native) ;; *) echo "usage: $0 [web|native]" >&2; exit 1 ;; esac
if [ "$what" != native ]; then
  wasm-opt --version # not left out here, as build-engine.sh does
  bash tools/build-engine.sh web
  bash tools/build-dotnet.sh
  node tools/pack.mjs web
fi
if [ "$what" != web ]; then
  bash tools/build-engine.sh native
  "${SPACE3D_DOTNET:-dotnet}" build src/Space3d.Testing -c Release --nologo
  node tools/pack.mjs native
fi
node tools/pack.mjs sums
