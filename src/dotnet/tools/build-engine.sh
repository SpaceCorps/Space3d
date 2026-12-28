#!/usr/bin/env bash
# The prebuilt engine: `web` (artifacts/engine) or `native` (artifacts/native), once for all C# games; `server`
# (artifacts/server) for multiplayer ones; `android` (artifacts/android/<abi>) for their Android apps; `ios`
# (artifacts/ios), on a Mac, for their iOS apps.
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
  wanted="$(tr -d '\r' < ../Cargo.lock | sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"/\1/p}')"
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
android)
  # For phones (arm64-v8a) and for emulators on a PC (x86_64), or only those that are named. Built with the clang of
  # API 28 (Android 9, the oldest the engine's apps run on) from an NDK r28 or newer, which aligns for 16 KB pages by
  # itself, as Google Play asks. --no-undefined: a function that Android 9 lacks stops the build here. Without it the
  # library links, and then does not load on such a phone.
  ndk="${ANDROID_NDK_LATEST_HOME:-${ANDROID_NDK_HOME:-}}"
  cmd=
  # On Windows the NDK's compiler of one API level is a .cmd file.
  if command -v cygpath > /dev/null; then ndk="$(cygpath -m "$ndk")" cmd=.cmd; fi
  if [ ! -d "$ndk/toolchains/llvm/prebuilt" ]; then
    echo "ANDROID_NDK_HOME must name an Android NDK, r28 or newer" >&2
    exit 1
  fi
  bin="$(echo "$ndk"/toolchains/llvm/prebuilt/*/bin)"
  export ANDROID_NDK_HOME="$ndk" ANDROID_NDK_ROOT="$ndk"
  # What a game's app and Google Play ask of the library. Here, so that no build of it, a release's too, goes without.
  check_library() { # <library> <target>
    local dynamic needed functions exports aligns name align missing=0
    # It may need only libraries of Android 9 itself: the app brings no other with it. A C++ dependency would ask for
    # libc++_shared.so, which links here and is missing on the phone.
    dynamic="$("$bin/llvm-readelf" -dW "$1")"
    needed="$(sed -n 's/.*(NEEDED).*\[\(.*\)\].*/\1/p' <<< "$dynamic")"
    [ -n "$needed" ] || { echo "$1: what it needs cannot be read" >&2; return 1; }
    for name in $needed; do
      [ -f "$bin/../sysroot/usr/lib/$2/28/$name" ] || { echo "$1 needs $name, not of Android 9" >&2; return 1; }
    done
    # Android expects a library to say its own name (the crate's build.rs does).
    grep -qF 'soname: [libspace3d_dotnet_native.so]' <<< "$dynamic" || { echo "$1 has no SONAME" >&2; return 1; }
    # NativeActivity looks for ANativeActivity_onCreate, C# for the s3d_ functions: all that the source has.
    functions="$(grep -rhoE 'extern "C" fn s3d_[a-z0-9_]+' crates/space3d-dotnet-native/src | awk '{print $NF}')"
    grep -qx s3d_android_open <<< "$functions" || { echo "the source was not searched rightly" >&2; return 1; }
    exports="$("$bin/llvm-nm" --dynamic --defined-only --format=just-symbols "$1")"
    for name in ANativeActivity_onCreate $functions; do
      grep -qx "$name" <<< "$exports" || { echo "$1 does not export $name" >&2; missing=1; }
    done
    [ "$missing" = 0 ] || return 1
    # 16 KB pages: every part that is loaded into memory is aligned to 16384 bytes or more.
    aligns="$("$bin/llvm-readelf" -lW "$1" | awk '$1 == "LOAD" { print $NF }')"
    [ -n "$aligns" ] || { echo "$1: its parts cannot be read" >&2; return 1; }
    for align in $aligns; do
      (( align >= 16384 )) || { echo "$1: a part is aligned to $align, less than 16 KB" >&2; return 1; }
    done
    echo "checked: needs ${needed//$'\n'/ }; exports ANativeActivity_onCreate and $(wc -w <<< "$functions") s3d_ functions; 16 KB pages"
  }
  shift
  if [ $# -eq 0 ]; then set -- arm64-v8a x86_64; fi
  for abi in "$@"; do
    case "$abi" in
    arm64-v8a) target=aarch64-linux-android ;;
    x86_64) target=x86_64-linux-android ;;
    *)
      echo "no Android ABI $abi: arm64-v8a or x86_64" >&2
      exit 1
      ;;
    esac
    clang="$bin/${target}28-clang$cmd"
    name="${target//-/_}"
    env "CC_$name=$clang" "AR_$name=$bin/llvm-ar" "CARGO_TARGET_$(echo "$name" | tr a-z A-Z)_LINKER=$clang" \
      cargo rustc --locked --release -p space3d-dotnet-native --target "$target" \
      --config 'profile.release.strip=true' -- -C link-arg=-Wl,--no-undefined
    rm -rf "$out/android/$abi"
    mkdir -p "$out/android/$abi"
    cp "$CARGO_TARGET_DIR/$target/release/libspace3d_dotnet_native.so" "$out/android/$abi/"
    ls -l "$out/android/$abi"
    check_library "$out/android/$abi/libspace3d_dotnet_native.so" "$target"
  done
  ;;
ios)
  # For iPhones and for the simulator on Apple silicon, as static libraries in one XCFramework, which the iOS apps of
  # games link into their programs (tools/bundle/ios.props). `--print native-static-libs` leaves what each needs from the
  # app in its log beside it. The deployment target is the app's minimum: it also holds for the C and assembly in the
  # library.
  export IPHONEOS_DEPLOYMENT_TARGET=15.0
  rm -rf "$out/ios"
  mkdir -p "$out/ios"
  libraries=()
  for target in aarch64-apple-ios aarch64-apple-ios-sim; do
    cargo rustc --locked --release --color never -p space3d-dotnet-native --target "$target" --crate-type staticlib \
      -- --print native-static-libs 2>&1 | tee "$out/ios/$target.log"
    libraries+=(-library "$CARGO_TARGET_DIR/$target/release/libspace3d_dotnet_native.a")
  done
  xcodebuild -create-xcframework "${libraries[@]}" -output "$out/ios/space3d_dotnet_native.xcframework"
  # What compiled it, for bundle.json: packing needs no Rust then (tools/pack.mjs).
  rustc --version > "$out/ios/rustc.txt"
  # What a game's app asks of the libraries, and they of ios.props. Here, so that no build of them, a release's too,
  # goes without.
  check_libraries() {
    local library defined functions name target needs word framework frameworks flags count=0 missing=0
    # Every function of the source but Android's: C# finds them by name.
    functions="$(grep -rhoE --exclude=android.rs 'extern "C" fn s3d_[a-z0-9_]+' crates/space3d-dotnet-native/src | awk '{print $NF}')"
    grep -qx s3d_window <<< "$functions" || { echo "the source was not searched rightly" >&2; return 1; }
    for library in "$out"/ios/space3d_dotnet_native.xcframework/*/libspace3d_dotnet_native.a; do
      defined="$(xcrun nm -gjU "$library" 2>/dev/null || true)"
      for name in $functions; do
        grep -qx "_$name" <<< "$defined" || { echo "$library lacks $name" >&2; missing=1; }
      done
      ls -l "$library"
      count=$((count + 1))
    done
    [ "$count" = 2 ] || { echo "the XCFramework has $count libraries, not one for iPhones and one for the simulator" >&2; return 1; }
    # What rustc says each library needs from iOS, the app must link: a missing framework of Objective-C classes would
    # be missed by the linker, and end the app where it looks for a class.
    frameworks=" $(sed -n 's|.*<Frameworks>\(.*\)</Frameworks>.*|\1|p' dotnet/tools/bundle/ios.props) "
    flags=" $(sed -n 's|.*<LinkerFlags>\(.*\)</LinkerFlags>.*|\1|p' dotnet/tools/bundle/ios.props) "
    for target in aarch64-apple-ios aarch64-apple-ios-sim; do
      needs="$(sed -n 's/.*native-static-libs: //p' "$out/ios/$target.log" | tail -n 1)"
      [ -n "$needs" ] || { echo "no native-static-libs for $target" >&2; return 1; }
      echo "$target needs: $needs"
      framework=
      for word in $needs; do
        if [ -n "$framework" ]; then
          [[ "$frameworks" == *" $word "* ]] || { echo "ios.props does not link $word.framework" >&2; missing=1; }
          framework=
          continue
        fi
        case "$word" in
        -framework) framework=1 ;;
        -lSystem | -lc | -lm | -lc++ | -lobjc) ;; # clang++, which links the app, or .NET brings these.
        *) [[ "$flags" == *" $word "* ]] || { echo "ios.props does not link $word" >&2; missing=1; } ;;
        esac
      done
    done
    [ "$missing" = 0 ] || return 1
    echo "checked: $(wc -w <<< "$functions" | tr -d ' ') s3d_ functions in both libraries, and ios.props links what they need"
  }
  check_libraries
  ;;
*)
  echo "usage: $0 web|native|server|ios|android [arm64-v8a|x86_64]" >&2
  exit 1
  ;;
esac
