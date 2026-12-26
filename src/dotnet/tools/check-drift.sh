#!/usr/bin/env bash
# The made files are what the Rust layout says; and when two fields change places in Rust only, the
# comparison fails. Needs only rustc: both crates have no dependencies.
set -euo pipefail
cd "$(dirname "$0")/../.."
root="$(pwd -W 2>/dev/null || pwd)"
work="$root/dotnet/artifacts/drift"
build() { # source of the layout, name of the program
  rustc --edition 2024 --crate-type rlib --crate-name space3d_dotnet_wire "$1" --out-dir "$work"
  rustc --edition 2024 --crate-type rlib --crate-name space3d_dotnet_gen --extern space3d_dotnet_wire="$work/libspace3d_dotnet_wire.rlib" crates/space3d-dotnet-gen/src/lib.rs --out-dir "$work"
  CARGO_MANIFEST_DIR="$root/crates/space3d-dotnet-gen" rustc --edition 2024 --extern space3d_dotnet_gen="$work/libspace3d_dotnet_gen.rlib" -L "$work" crates/space3d-dotnet-gen/src/main.rs -o "$work/$2.exe"
}
mkdir -p "$work"
trap 'rm -rf "$work"' EXIT
build crates/space3d-dotnet-wire/src/lib.rs same
"$work/same.exe" --check
echo "unchanged: the made files are right"
# In the row, `position` and `velocity` change names.
sed '/Row, ROW {/,/^}/{s/position: \[/swapped: [/;s/velocity: \[/position: [/;s/swapped: \[/velocity: [/}' \
  crates/space3d-dotnet-wire/src/lib.rs > "$work/moved.rs"
cmp -s crates/space3d-dotnet-wire/src/lib.rs "$work/moved.rs" && { echo "nothing was moved"; exit 1; }
build "$work/moved.rs" moved
if "$work/moved.exe" --check; then echo "NOT NOTICED"; exit 1; fi
echo "moved: the comparison fails, as it should"
