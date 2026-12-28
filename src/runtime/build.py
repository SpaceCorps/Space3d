#!/usr/bin/env python3
"""Build a Rust game against a trusted extracted Space3D desktop SDK."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--sdk", default=os.environ.get("SPACE3D_SDK"), help="verified Space3D SDK root")
parser.add_argument("--release", action="store_true", help="optimize game code")
parser.add_argument("--test", action="store_true", help="run deterministic movement test")
parser.add_argument("--run", action="store_true", help="launch game")
args = parser.parse_args()
if not args.sdk:
    parser.error("Pass --sdk PATH or set SPACE3D_SDK")
sdk = Path(args.sdk).resolve()
os.chdir(Path(__file__).parent)
info = json.loads((sdk / "manifest.json").read_text(encoding="utf-8"))
if info["version"] != "0.4.0" or info["abi"] != 65536:
    sys.exit("This starter requires the 0.4.0 SDK with ABI 1")
if subprocess.check_output(["rustc", "-vV"], text=True).strip() != info["rustc"]:
    sys.exit("Use the matching Rust toolchain from manifest.json")
win = sys.platform == "win32"
mac = sys.platform == "darwin"
out = Path("out")
out.mkdir(exist_ok=True)
exe = out / ("game.exe" if win else "game")


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify(path):
    if digest(path) != info["files"][path.relative_to(sdk).as_posix()]:
        sys.exit(f"SDK file failed its integrity check: {path}")


# Keep only the libraries needed to run the game beside the executable.
player = sdk / "rust/libplayer.rlib"
verify(player)
for lib in (sdk / "bin").glob("*.dll" if win else "*.dylib" if mac else "*.so"):
    verify(lib)
    dest = out / lib.name
    if not dest.is_file() or digest(dest) != info["files"][f"bin/{lib.name}"]:
        shutil.copyfile(lib, dest)
flags = ["-Clinker=rust-lld.exe"] if win else [
    "-Clink-arg=-Wl,-rpath," + ("@loader_path" if mac else "$ORIGIN")
]
start = time.perf_counter()
subprocess.run([
    "rustc", "--edition=2024", "-Cpanic=abort", "-Copt-level=3" if args.release else "-Copt-level=0",
    *flags, "--extern", f"player={player}", "-L", f"native={sdk / 'bin'}", "game.rs", "-o", exe,
], check=True)
print(f"Compile + link {(time.perf_counter() - start) * 1000:.1f} ms", flush=True)
if args.test:
    subprocess.run([exe, "--test"], check=True)
if args.run:
    subprocess.run([exe], check=True)
