#!/usr/bin/env bash
# .NET for the browser with Space3d.dll, trimmed once for all games (artifacts/dotnet), the assemblies
# that games are compiled against (artifacts/references), and the compile service.
# Needs a .NET 11 SDK and no workload. SPACE3D_DOTNET names another dotnet than the one on the path.
set -euo pipefail
cd "$(dirname "$0")/.."
dotnet="${SPACE3D_DOTNET:-dotnet}"
# Old files would be published and referenced again.
rm -rf artifacts/dotnet/publish/Space3d.Browser artifacts/references
"$dotnet" publish src/Space3d.Browser -c Release --nologo
# The trimmed files themselves: whatever the browser does not have is a compile error with a line.
# Not the shell and the way to JavaScript: games have no business with them.
mkdir -p artifacts/references
cp artifacts/dotnet/obj/Space3d.Browser/release/linked/{Space3d,System.Private.CoreLib,System.Collections,System.Linq}.dll artifacts/references/
cp artifacts/dotnet/bin/Space3d/release/Space3d.xml artifacts/references/
"$dotnet" build tools/Space3d.Compile -c Release --nologo
