"""Measure real mesh simplifier edits in a disposable Space3d checkout (warm builds)."""
import argparse
import json
from pathlib import Path
import subprocess
import time


def build(package, profile):
    start = time.perf_counter()
    proc = subprocess.run(
        ["cargo", "build", "--locked", "--profile", profile, "-p", package,
         "--message-format=json-render-diagnostics"],
        stdout=subprocess.PIPE, text=True, check=True,
    )
    elapsed = time.perf_counter() - start
    messages = [json.loads(line) for line in proc.stdout.splitlines()]
    targets = sorted({m["target"]["name"] for m in messages
                      if m["reason"] == "compiler-artifact" and not m["fresh"]})
    print(f"{package} {elapsed:.3f}s rebuilt {targets}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--package", default="space3d-render")
    parser.add_argument("--profile", default="iterate")
    args = parser.parse_args()
    key = b"const LENGTH_COST: f64 = 1e-4;"
    paths = [p for p in Path("src/crates").glob("space3d-*/src/**/*.rs") if key in p.read_bytes()]
    if len(paths) != 1:
        raise SystemExit(f"Expected one mesh simplifier, found {paths}")
    source = paths[0]
    subprocess.run(["git", "diff", "--exit-code", "HEAD", "--", str(source)], check=True)
    original = source.read_bytes()
    print(f"Warmup for {source}", flush=True)
    build(args.package, args.profile)
    current = original
    try:
        for value in (2, 3, 1):
            if source.read_bytes() != current:
                raise RuntimeError("Source changed during benchmark. Stopping.")
            current = original.replace(key, key.replace(b"1e-4", f"{value}e-4".encode()))
            source.write_bytes(current)
            build(args.package, args.profile)
    finally:
        if current != original and source.read_bytes() == current:
            source.write_bytes(original)


if __name__ == "__main__":
    main()
