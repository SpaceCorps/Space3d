"""Warm, edit and relink a renderer example; run in a disposable Space3d checkout.

The script changes the shadow fade, matrix gather threshold or bloom knee twice and restores the
original source for the last measured build. Compare revisions using this same script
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
    cases = parser.add_mutually_exclusive_group()
    cases.add_argument("--gather", action="store_true", help="edit the ECS matrix gather threshold")
    cases.add_argument("--bloom", action="store_true", help="edit the bloom shader instead of shadow fitting")
    args = parser.parse_args()
    if args.gather:
        source = Path("src/crates/space3d-render-extract/src/lib.rs")
        if not source.exists():
            source = Path("src/crates/space3d-render-backend/src/frame/extract.rs")
        key = b"const PARALLEL_GATHER: usize = 32_768;"
        values = (b"31_744", b"33_792", b"32_768")
    elif args.bloom:
        source = Path("src/crates/space3d-render-post/src/shaders/bloom.wgsl")
        if not source.exists():
            source = Path("src/crates/space3d-render-backend/src/shaders/post/bloom.wgsl")
        key = b"const S3D_BLOOM_KNEE: f32 = 32.0;"
        values = (b"30.0", b"31.0", b"32.0")
    else:
        source = Path("src/crates/space3d-render-lighting/src/shadow.rs")
        if not source.exists():
            source = Path("src/crates/space3d-render-backend/src/lighting/shadow.rs")
        key = b"const FADE_START: f32 = 0.9;"
        values = (b"0.88", b"0.89", b"0.9")
    subprocess.run(["git", "diff", "--exit-code", "HEAD", "--", str(source)], check=True)
    original = source.read_bytes()
    if original.count(key) != 1:
        raise SystemExit("Expected exactly one occurrence of the benchmark constant")
    build(args.linker, warmup=True)
    written = original
    samples = []
    try:
        for value in values:
            if source.read_bytes() != written:
                raise SystemExit("Concurrent edit detected")
            written = original.replace(key, key.replace(values[-1], value))
            source.write_bytes(written)
            samples.append(build(args.linker))
    finally:
        if written != original and source.read_bytes() == written:
            source.write_bytes(original)
    print(f"Median {statistics.median(samples):.3f}s")


if __name__ == "__main__":
    main()
