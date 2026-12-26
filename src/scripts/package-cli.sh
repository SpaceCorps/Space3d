#!/usr/bin/env bash
# Package a built `space3d` CLI for a GitHub Release: the same script runs in
# .github/workflows/release.yml and locally (Windows Git Bash, macOS, Linux).
#   usage: src/scripts/package-cli.sh <target triple> <version> [binary] [out dir]
#     binary   default: ${CARGO_TARGET_DIR:-target}/<target>/release/space3d[.exe]
#     out dir  default: dist
# Writes <out>/space3d-<version>-<target>.zip (Windows) or .tar.gz (others), holding a folder of
# the same name with the binary, LICENSE, NOTICE and README.md, and next to it
# <archive>.sha256 ("<hash>  <archive>", the format `sha256sum -c` reads). Prints the archive
# path. The release job joins all .sha256 files into SHA256SUMS (read by install.sh/install.ps1).
set -euo pipefail
usage="usage: package-cli.sh <target triple> <version> [binary] [out dir]"
target=${1:?$usage}
version=${2:?$usage}
case "$target" in
  *windows*) exe=space3d.exe ext=zip ;;
  *) exe=space3d ext=tar.gz ;;
esac
bin=${3:-${CARGO_TARGET_DIR:-target}/$target/release/$exe}
out=${4:-dist}
root=$(cd "$(dirname "$0")/../.." && pwd)
[ -f "$bin" ] || { echo "error: no binary at $bin (cargo build --release -p space3d-cli --target $target)" >&2; exit 1; }

name="space3d-$version-$target"
mkdir -p "$out"
out=$(cd "$out" && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/$name"
cp "$root/LICENSE" "$root/NOTICE" "$root/README.md" "$stage/$name/"
cp "$bin" "$stage/$name/$exe"
chmod +x "$stage/$name/$exe"

archive="$name.$ext"
rm -f "$out/$archive" "$out/$archive.sha256"
if [ "$ext" = zip ]; then
  # bsdtar ships with Windows 10+ (C:\Windows\System32\tar.exe) and writes zip with -a;
  # elsewhere (packaging a Windows build on Linux/macOS) use zip.
  if [ -x /c/Windows/System32/tar.exe ]; then
    (cd "$stage" && /c/Windows/System32/tar.exe -a -c -f "$(cygpath -w "$out/$archive")" "$name")
  else
    (cd "$stage" && zip -qr "$out/$archive" "$name")
  fi
else
  tar -C "$stage" -czf "$out/$archive" "$name"
fi

if command -v sha256sum >/dev/null; then
  (cd "$out" && sha256sum -- "$archive" >"$archive.sha256")
else
  (cd "$out" && shasum -a 256 -- "$archive" >"$archive.sha256")
fi
echo "$out/$archive"
