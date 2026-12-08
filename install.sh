#!/bin/sh
# Install the prebuilt `space3d` CLI from a GitHub Release (Linux x64/arm64, macOS arm64/x64).
#
#   curl -fsSL https://raw.githubusercontent.com/SpaceCorps/Space3d/main/install.sh | sh
#
# Environment:
#   SPACE3D_VERSION      release tag to install (default: the latest release), e.g. v0.1.1
#   SPACE3D_INSTALL_DIR  where to put the binary (default: $HOME/.space3d/bin)
#   SPACE3D_REPO         owner/name of the repository (default: SpaceCorps/Space3d)
#
# Downloads space3d-<tag>-<target>.tar.gz and the release's SHA256SUMS, refuses to install
# when the archive's SHA-256 does not match, then copies the binary into the install dir.
# Windows: use install.ps1. Other platforms: build from source (README "Install").
set -eu

repo=${SPACE3D_REPO:-SpaceCorps/Space3d}
dir=${SPACE3D_INSTALL_DIR:-$HOME/.space3d/bin}

say() { printf 'space3d-install: %s\n' "$*" >&2; }
die() { say "error: $*"; exit 1; }

fetch() { # url dest
  if command -v curl >/dev/null 2>&1; then
    curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o "$2" "$1"
  elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$2" "$1"
  else
    die "needs curl or wget"
  fi
}

case "$(uname -s)" in
  Linux) os=unknown-linux-gnu ;;
  Darwin) os=apple-darwin ;;
  *) die "no prebuilt binary for $(uname -s); on Windows run install.ps1, elsewhere build from source" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  aarch64 | arm64) arch=aarch64 ;;
  *) die "no prebuilt binary for $(uname -m); build from source" ;;
esac
target="$arch-$os"

tag=${SPACE3D_VERSION:-}
if [ -z "$tag" ]; then
  # The /releases/latest page redirects to /releases/tag/<tag>; no API token or rate limit.
  if command -v curl >/dev/null 2>&1; then
    url=$(curl --proto '=https' -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$repo/releases/latest")
  else
    url=$(wget -q -S --spider "https://github.com/$repo/releases/latest" 2>&1 | sed -n 's/^ *[Ll]ocation: *//p' | tail -n 1 | tr -d '\r')
  fi
  tag=${url##*/}
  case "$tag" in v*) ;; *) die "could not find the latest release of $repo (got '$url')" ;; esac
fi

name="space3d-$tag-$target"
base="https://github.com/$repo/releases/download/$tag"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

say "downloading $name.tar.gz ($tag)"
fetch "$base/$name.tar.gz" "$tmp/$name.tar.gz" || die "no $name.tar.gz in release $tag"
fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS" || die "release $tag has no SHA256SUMS"

# Lines are "<hash>  <file>" (or "<hash> *<file>").
want=$(awk -v f="$name.tar.gz" '{ n = $2; sub(/^\*/, "", n); if (n == f) print $1 }' "$tmp/SHA256SUMS")
[ -n "$want" ] || die "SHA256SUMS of $tag does not list $name.tar.gz"
if command -v sha256sum >/dev/null 2>&1; then
  got=$(sha256sum "$tmp/$name.tar.gz" | awk '{ print $1 }')
else
  got=$(shasum -a 256 "$tmp/$name.tar.gz" | awk '{ print $1 }')
fi
[ "$got" = "$want" ] || die "checksum mismatch for $name.tar.gz: expected $want, got $got"
say "checksum ok ($got)"

tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
mkdir -p "$dir"
cp "$tmp/$name/space3d" "$dir/space3d.new"
chmod +x "$dir/space3d.new"
mv -f "$dir/space3d.new" "$dir/space3d"
say "installed $("$dir/space3d" --version 2>/dev/null || echo space3d) to $dir/space3d"

case ":$PATH:" in
  *":$dir:"*) ;;
  *) say "add it to your PATH, e.g.:  echo 'export PATH=\"$dir:\$PATH\"' >> ~/.profile" ;;
esac
say "next: space3d doctor   (lists what web / Android / iOS builds still need)"
