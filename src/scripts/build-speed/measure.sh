#!/usr/bin/env bash
# Build and test timings of the Space3d workspace (src/docs/build-speed.md has the results and how
# they were taken).
#
#   src/scripts/build-speed/measure.sh <repo-dir> <target-dir> <out-dir>
#
# Env:
#   PHASES            space-separated subset of: cold noop scene core core_ws render render_test check run nextest
#                     (default: all but nextest)
#   REPEAT            runs per edit phase, the median is reported (default 3)
#   RENDER_TEST_FILE  the render test file the render_test phase edits (default: tests/headless.rs,
#                     or tests/it/headless.rs when that exists)
#   EXCLUDE           cargo --exclude flags (default: --exclude hello_cube_mobile, as CI)
#
# The run and nextest phases use CI's settings: SPACE3D_NO_GPU=1 (GPU tests take their skip
# path; a shared desktop GPU makes their timings and even their completion depend on what else
# runs) and SPACE3D_PERF_BUDGET_SCALE=4. Set RUN_GPU=1 to run the GPU tests too.
#
# Every edit appends a private, unused function to one file and rebuilds; the file is restored
# with `git checkout` at the end of the phase (and the rebuild after that is not timed).
# sccache is switched off (RUSTC_WRAPPER empty) so the timings are the compiler's, not the cache's.
# On Windows a sampler records the peak working set of the build's rustc + linker processes and
# the time spent in the linker during the cold build.
set -u
REPO=$(cd "$1" && pwd)
TD=$2
OUT=$3
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
HERE=$(cd "$(dirname "$0")" && pwd)
export CARGO_TARGET_DIR="$TD" RUSTC_WRAPPER= CARGO_TERM_COLOR=never
PHASES=${PHASES:-cold noop scene core core_ws render render_test check run}
REPEAT=${REPEAT:-3}
EXCLUDE=${EXCLUDE:---exclude hello_cube_mobile}
if [ -n "${RUN_GPU:-}" ]; then RUN_ENV="SPACE3D_PERF_BUDGET_SCALE=4"; else RUN_ENV="SPACE3D_NO_GPU=1 SPACE3D_PERF_BUDGET_SCALE=4"; fi
cd "$REPO"
if [ -z "${RENDER_TEST_FILE:-}" ]; then
  if [ -f src/crates/space3d-render/tests/it/headless.rs ]; then RENDER_TEST_FILE=src/crates/space3d-render/tests/it/headless.rs
  else RENDER_TEST_FILE=src/crates/space3d-render/tests/headless.rs; fi
fi
RES="$OUT/results.txt"
{
  echo "# $(date -Iseconds) repo=$REPO commit=$(git rev-parse --short HEAD) dirty=$(git status --porcelain | wc -l)"
  echo "# $(rustc -V) jobs=${CARGO_BUILD_JOBS:-default} target_dir=$TD"
} >> "$RES"

now() { date +%s.%N; }
# timed <label> <cmd...>: runs the command, appends "<label> <seconds> rc=<rc>" to results
timed() {
  local label=$1; shift
  local s e rc
  s=$(now); "$@" > "$OUT/$label.log" 2>&1; rc=$?; e=$(now)
  local d; d=$(awk -v a="$s" -v b="$e" 'BEGIN{printf "%.1f", b-a}')
  echo "$label $d rc=$rc" | tee -a "$RES"
  echo "$d"  > "$OUT/.last"
}
median() { sort -n | awk '{a[NR]=$1} END{ if (NR%2) print a[(NR+1)/2]; else printf "%.1f\n", (a[NR/2]+a[NR/2+1])/2 }'; }

start_sampler() {
  SAMPLER_STOP="$OUT/.sampler-stop"; rm -f "$SAMPLER_STOP"
  if command -v powershell >/dev/null 2>&1; then
    powershell -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$HERE/sampler.ps1" 2>/dev/null || echo "$HERE/sampler.ps1")" \
      -TargetDir "$TD" -OutFile "$OUT/$1.sampler.txt" -StopFile "$(cygpath -w "$SAMPLER_STOP" 2>/dev/null || echo "$SAMPLER_STOP")" &
    SAMPLER_PID=$!
  else SAMPLER_PID=; fi
}
stop_sampler() {
  [ -n "${SAMPLER_PID:-}" ] || return 0
  touch "$SAMPLER_STOP"; wait "$SAMPLER_PID" 2>/dev/null
  cat "$OUT/$1.sampler.txt" 2>/dev/null | sed "s/^/$1 /" | tee -a "$RES"
}

# edit_phase <name> <file> <cargo args...>: REPEAT edits of <file>, each followed by the build
edit_phase() {
  local name=$1 file=$2; shift 2
  cargo "$@" > /dev/null 2>&1   # warm
  local times=()
  for i in $(seq 1 "$REPEAT"); do
    printf '\n#[allow(dead_code)]\nfn __build_speed_probe_%s() {}\n' "$i" >> "$file"
    timed "$name.$i" cargo "$@"
    times+=("$(cat "$OUT/.last")")
  done
  git checkout -q -- "$file"
  cargo "$@" > /dev/null 2>&1   # back to clean, untimed
  echo "$name median $(printf '%s\n' "${times[@]}" | median)" | tee -a "$RES"
}

for p in $PHASES; do
  case $p in
    cold)
      rm -rf "$TD"
      start_sampler cold
      timed cold cargo test --workspace $EXCLUDE --no-run --timings
      stop_sampler cold
      cp "$TD"/cargo-timings/cargo-timing.html "$OUT/cold-timings.html" 2>/dev/null
      echo "cold test_binaries $(grep -c 'Executable' "$OUT/cold.log")" | tee -a "$RES"
      ;;
    noop) timed noop cargo test --workspace $EXCLUDE --no-run ;;
    scene) edit_phase scene src/crates/space3d-scene/src/lib.rs test -p space3d-scene --no-run ;;
    core) edit_phase core src/crates/space3d-core/src/lib.rs test -p space3d-core --no-run ;;
    core_ws) REPEAT=1 edit_phase core_ws src/crates/space3d-core/src/lib.rs test --workspace $EXCLUDE --no-run ;;
    render) edit_phase render src/crates/space3d-render-backend/src/lib.rs test -p space3d-render-backend -p space3d-render --no-run ;;
    render_test) edit_phase render_test "$RENDER_TEST_FILE" test -p space3d-render --no-run ;;
    check)
      timed check_first cargo check --workspace $EXCLUDE --all-targets
      edit_phase check_core src/crates/space3d-core/src/lib.rs check --workspace $EXCLUDE --all-targets
      cargo test --workspace $EXCLUDE --no-run > /dev/null 2>&1   # test binaries current again, untimed
      ;;
    run)
      timed run env $RUN_ENV cargo test --workspace $EXCLUDE --no-fail-fast
      grep -E '^test result:' "$OUT/run.log" | awk '{p+=$4; f+=$6; i+=$8} END{print "run passed="p" failed="f" ignored="i}' | tee -a "$RES"
      ;;
    nextest)
      timed nextest env $RUN_ENV cargo nextest run --workspace $EXCLUDE --no-fail-fast
      timed doctest env $RUN_ENV cargo test --workspace $EXCLUDE --doc
      grep -E 'Summary' "$OUT/nextest.log" | tail -1 | sed 's/^/nextest /' | tee -a "$RES"
      ;;
    *) echo "unknown phase $p" >&2 ;;
  esac
done
