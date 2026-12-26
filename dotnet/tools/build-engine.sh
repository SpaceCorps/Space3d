#!/usr/bin/env bash
# The prebuilt engine: `web` (artifacts/engine) or `native` (artifacts/native), once for all C# games; `server`
# (artifacts/server) for multiplayer ones.
# In release mode and in a cargo folder of its own (artifacts/cargo). The settings for the browser are
# those of the engine's `space3d build --target web --release`; they stand here and not in a new
# profile, which would cost everybody who builds the workspace gigabytes.
set -euo pipefail
cd "$(dirname "$0")/../.."
here="$(pwd -W 2>/dev/null || pwd)"
out=dotnet/artifacts
home="${CARGO_HOME:-$HOME/.cargo}"
if command -v cygpath > /dev/null; then home="$(cygpath -w "$home")"; fi
export CARGO_TARGET_DIR="$here/$out/cargo"
# No path of this computer in the result, so the same sources give the same bytes elsewhere.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$home/registry/src="$'\x1f'"--remap-path-prefix=$here=space3d"
case "${1:-}" in
web)
  wanted="$(tr -d '\r' < Cargo.lock | sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"/\1/p}')"
  has="$(wasm-bindgen --version || true)"
  if [ "$has" != "wasm-bindgen $wanted" ]; then
    echo "wasm-bindgen $wanted is needed: cargo install wasm-bindgen-cli --locked --version $wanted" >&2
    exit 1
  fi
  # sccache cannot pass web-sys' long feature list on Windows.
  RUSTC_WRAPPER='' cargo build --locked --release -p space3d-dotnet-web --target wasm32-unknown-unknown \
    --config 'profile.release.opt-level="s"' --config 'profile.release.lto="fat"' --config 'profile.release.strip=true'
  rm -rf "$out/engine"
  wasm-bindgen --target web --no-typescript --out-name engine --out-dir "$out/engine" \
    "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/space3d_dotnet_web.wasm"
  if ! command -v wasm-opt > /dev/null; then
    echo "note: wasm-opt (binaryen) is not there, so the engine stays about 6 % larger" >&2
    exit 0
  fi
  wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals \
    --enable-reference-types --enable-multivalue --strip-debug --strip-producers \
    "$out/engine/engine_bg.wasm" -o "$out/engine/engine_bg.wasm"
  ls -l "$out/engine"
  ;;
native)
  # On Windows the C runtime is part of the library. Otherwise a game's program only starts on a PC that has the
  # Visual C++ Redistributable, which not every PC has.
  case "$(rustc -vV)" in
  *-pc-windows-msvc*) export CARGO_ENCODED_RUSTFLAGS="$CARGO_ENCODED_RUSTFLAGS"$'\x1f'"-Ctarget-feature=+crt-static" ;;
  esac
  cargo build --locked --release -p space3d-dotnet-native --config 'profile.release.strip=true'
  rm -rf "$out/native"
  mkdir -p "$out/native"
  for file in space3d_dotnet_native.dll libspace3d_dotnet_native.so libspace3d_dotnet_native.dylib; do
    if [ -f "$CARGO_TARGET_DIR/release/$file" ]; then cp "$CARGO_TARGET_DIR/release/$file" "$out/native/"; fi
  done
  ls -l "$out/native"
  ;;
server)
  # What dotnet/src/Space3d.Server loads. `--profile server` unwinds: a room that fails is rebuilt and the others
  # go on. And, for the C# tests (artifacts/server-test), the same server in memory with virtual clients.
  case "$(rustc -vV)" in
  *-pc-windows-msvc*) export CARGO_ENCODED_RUSTFLAGS="$CARGO_ENCODED_RUSTFLAGS"$'\x1f'"-Ctarget-feature=+crt-static" ;;
  esac
  rm -rf "$out/server" "$out/server-test"
  mkdir -p "$out/server" "$out/server-test"
  cargo build --locked --profile server -p space3d-dotnet-server --config 'profile.server.strip=true'
  for file in space3d_dotnet_server.dll libspace3d_dotnet_server.so libspace3d_dotnet_server.dylib; do
    if [ -f "$CARGO_TARGET_DIR/server/$file" ]; then cp "$CARGO_TARGET_DIR/server/$file" "$out/server/"; fi
  done
  cargo build --locked --profile server -p space3d-dotnet-server-tests --example space3d_dotnet_server_driver \
    --config 'profile.server.strip=true'
  for file in space3d_dotnet_server_driver.dll libspace3d_dotnet_server_driver.so libspace3d_dotnet_server_driver.dylib; do
    if [ -f "$CARGO_TARGET_DIR/server/examples/$file" ]; then cp "$CARGO_TARGET_DIR/server/examples/$file" "$out/server-test/"; fi
  done
  ls -l "$out/server" "$out/server-test"
  ;;
*)
  echo "usage: $0 web|native|server" >&2
  exit 1
  ;;
esac
