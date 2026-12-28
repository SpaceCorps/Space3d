#!/usr/bin/env bash
# What the iOS app of the template's game has to have, on a Mac with Xcode, for the simulator and for iPhones: its
# program exports every function that C# calls; the game's files are in it; Info.plist names the engine's scene
# delegate; the privacy manifest and the icon are there. Prints the sizes.
#   bash tools/check-app.sh <app bundle>...
set -euo pipefail
[ $# -gt 0 ] || { echo "usage: $0 <app bundle>..." >&2; exit 1; }
# .NET looks these up by name in the running program ("__Internal"): the linker must keep them, and the build of an
# iPhone app, which strips its program, too.
imports="$(grep -oE ' s3d_[a-z0-9_]+\(' "$(dirname "$0")/../src/Space3d.Hosting/Native.cs" | tr -d ' (')"
grep -qx s3d_window <<< "$imports" || { echo "Native.cs was not searched rightly" >&2; exit 1; }
missing=0
lacks() { echo "$app $1" >&2; missing=1; }
for app in "$@"; do
  [ -f "$app/Info.plist" ] || { echo "there is no app at '$app'" >&2; exit 1; }
  program="$app/$(plutil -extract CFBundleExecutable raw "$app/Info.plist")"
  exports="$(xcrun dyld_info -exports "$program")"
  for name in $imports; do
    grep -qw "_$name" <<< "$exports" || lacks "does not export $name"
  done
  [ -f "$app/assets/scene.ron" ] || lacks "does not have the game's files"
  grep -q Space3dSceneDelegate <<< "$(plutil -convert xml1 -o - "$app/Info.plist")" || lacks "does not name the engine's scene delegate"
  [ -f "$app/PrivacyInfo.xcprivacy" ] || lacks "has no privacy manifest"
  [ -f "$app/Icon60x60@3x.png" ] || lacks "has no icon"
  du -sh "$app"
  ls -l "$program"
done
[ "$missing" = 0 ]
