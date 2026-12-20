"""Warm, edit and relink a renderer example; run in a disposable Space3d checkout.

The script changes the shadow fade threshold twice and restores the original
source for the last measured build. Compare revisions using this same script
with an idle build cache. Timings include Cargo startup and link time.
"""

import argparse
import json
from pathlib import Path
import statistics
import subprocess
import sys
import time


def build(linker, warmup=False):
    cmd = ["cargo", "rustc" if linker else "build", "--locked", "--profile", "iterate",
           "-p", "space3d-render", "--example", "headless_capture",
           "--timings", "--message-format=json-render-diagnostics"]
    if linker:
        cmd.extend(["--", f"-Clinker={linker}", "-Cstrip=debuginfo"])
    start = time.perf_counter()
    result = subprocess.run(cmd, text=True, capture_output=True)
    elapsed = time.perf_counter() - start
    sys.stderr.write(result.stderr)
    result.check_returncode()
    if not warmup and "waiting for file lock" in result.stderr:
        raise SystemExit("Lock wait during measured build. Retry on an idle cache.")
    messages = [json.loads(line) for line in result.stdout.splitlines()]
    targets = sorted({m["target"]["name"] for m in messages
                      if m["reason"] == "compiler-artifact" and not m["fresh"]})
    if warmup:
        print(f"Warmup took {elapsed:.3f}s ({len(targets)} targets rebuilt)", flush=True)
    else:
        print(f"{elapsed:.3f}s rebuilt {targets}", flush=True)
        if "headless_capture" not in targets:
            raise SystemExit("Example did not relink. Discarding run.")
    return elapsed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--linker", help="e.g. rust-lld (only changes the example)")
    args = parser.parse_args()
    source = Path("crates/space3d-render-lighting/src/shadow.rs")
    if not source.exists():
        source = Path("crates/space3d-render-backend/src/lighting/shadow.rs")
    subprocess.run(["git", "diff", "--exit-code", "HEAD", "--", str(source)], check=True)
    key = b"const FADE_START: f32 = 0.9;"
    original = source.read_bytes()
    if original.count(key) != 1:
        raise SystemExit("Expected one shadow fade constant")
    build(args.linker, warmup=True)
    written = original
    samples = []
    try:
        for value in (b"0.88", b"0.89", b"0.9"):
            if source.read_bytes() != written:
                raise SystemExit("Concurrent edit detected")
            written = original.replace(key, key.replace(b"0.9", value))
            source.write_bytes(written)
            samples.append(build(args.linker))
    finally:
        if written != original and source.read_bytes() == written:
            source.write_bytes(original)
    print(f"Median {statistics.median(samples):.3f}s")


if __name__ == "__main__":
    main()
