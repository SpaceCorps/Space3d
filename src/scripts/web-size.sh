#!/usr/bin/env bash
# Report the download size of a web build (`space3d build --target web`): every .wasm and .js
# raw, gzip -9 and brotli -q 11, plus the total of everything else (HTML, assets).
#   usage: src/scripts/web-size.sh <dist/web dir> [label]
# Prints one Markdown table row per file and a total row; src/docs/web-size.md is built from these.
set -euo pipefail
dir=${1:?usage: web-size.sh <dist dir> [label]}
label=${2:-$(basename "$dir")}
kib() { awk -v b="$1" 'BEGIN { printf "%.1f", b / 1024 }'; }
total_raw=0 total_gz=0 total_br=0
for f in "$dir"/*.wasm "$dir"/*.js; do
  [ -f "$f" ] || continue
  raw=$(wc -c <"$f")
  gz=$(gzip -9 -c "$f" | wc -c)
  br=$(brotli -q 11 -c "$f" | wc -c)
  total_raw=$((total_raw + raw)) total_gz=$((total_gz + gz)) total_br=$((total_br + br))
  echo "| $label | $(basename "$f") | $(kib "$raw") | $(kib "$gz") | $(kib "$br") |"
done
# Everything else (index.html, assets/, precompressed copies excluded).
other=$(find "$dir" -type f ! -name '*.wasm' ! -name '*.js' ! -name '*.gz' ! -name '*.br' -printf '%s\n' | awk '{ s += $1 } END { print s + 0 }')
echo "| $label | other files (html, assets) | $(kib "$other") | | |"
echo "| $label | **wasm + js** | **$(kib "$total_raw")** | **$(kib "$total_gz")** | **$(kib "$total_br")** |"
