#!/usr/bin/env bash
# What a phone and Google Play ask of a game's APK, and what the bundle puts in it: signed; aligned for 16 KB pages,
# the APK (zipalign) and every library in it, .NET's too; every library made for the processor of its folder; the
# engine for each processor that it claims; the game's files; an icon. Prints the sizes. Needs ANDROID_HOME (build-tools 35 or
# newer) and a JDK.
#   bash tools/check-apk.sh <apk> [abi...]     arm64-v8a and x86_64 when none are named
set -euo pipefail
apk="$1"
shift
if [ $# -eq 0 ]; then set -- arm64-v8a x86_64; fi
sdk="${ANDROID_HOME:?ANDROID_HOME must name the Android SDK}"
tools="$(ls -d "$sdk"/build-tools/* | sort -V | tail -1)"
apksigner="$tools/apksigner"
if [ -f "$apksigner.bat" ]; then apksigner="$apksigner.bat"; fi
# Any readelf reads the headers of any processor's library; the NDK has one where the system has none.
readelf="$(command -v readelf || command -v llvm-readelf || ls "$sdk"/ndk/*/toolchains/llvm/prebuilt/*/bin/llvm-readelf* | tail -1)"

echo "== $(basename "$apk"): $(wc -c < "$apk") bytes"
"$tools/zipalign" -c -P 16 -v 4 "$apk"
"$apksigner" verify --print-certs "$apk"

entries="$(unzip -Z1 "$apk")"
claimed="$(sed -n 's|^lib/\([^/]*\)/.*|\1|p' <<< "$entries" | sort -u | paste -sd' ' -)"
wanted="$(printf '%s\n' "$@" | sort -u | paste -sd' ' -)"
[ "$claimed" = "$wanted" ] || { echo "the APK has libraries for: $claimed, and not: $wanted" >&2; exit 1; }
for abi in "$@"; do
  grep -qx "lib/$abi/libspace3d_dotnet_native.so" <<< "$entries" || { echo "no engine for $abi" >&2; exit 1; }
done
grep -qx assets/space3d-game.zip <<< "$entries" || { echo "the game's files are not in it" >&2; exit 1; }
badging="$("$tools/aapt2" dump badging "$apk")"
grep -q "^application: .* icon='res/" <<< "$badging" || { echo "the app has no icon" >&2; exit 1; }

# A library of another processor than its folder's ends the app on the device. And every part of a library that is
# loaded into memory is aligned to 16384 bytes or more.
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
libraries=0
while read -r entry; do
  unzip -p "$apk" "$entry" > "$work/library"
  case "$entry" in
    lib/arm64-v8a/*) processor=AArch64 ;;
    lib/x86_64/*) processor='Advanced Micro Devices X86-64' ;;
    *) echo "$entry: the engine is for no such processor" >&2; exit 1 ;;
  esac
  machine="$("$readelf" -h "$work/library" | sed -n 's/^ *Machine: *//p')"
  [ "$machine" = "$processor" ] || { echo "$entry is a library for $machine, and not for $processor" >&2; exit 1; }
  aligns="$("$readelf" -lW "$work/library" | awk '$1 == "LOAD" { print $NF }')"
  [ -n "$aligns" ] || { echo "$entry is not a library" >&2; exit 1; }
  for align in $aligns; do
    (( align >= 16384 )) || { echo "$entry: a LOAD segment is aligned to $align, less than 16 KB" >&2; exit 1; }
  done
  libraries=$((libraries + 1))
done < <(grep '^lib/.*\.so$' <<< "$entries")
echo "16 KB pages: the APK and its $libraries libraries, each for the processor of its folder"

echo "== sizes, unpacked and in the APK"
unzip -v "$apk"
