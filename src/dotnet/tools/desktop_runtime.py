"""Build the Rust SDK once and stage its desktop runtime verbatim for .NET."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile


ROOT = Path(__file__).resolve().parents[3]
ARTIFACTS = ROOT / "src/dotnet/artifacts"
PLATFORMS = {
    ("win32", "x86_64"): ("win-x64", "space3d.dll", "std-*.dll"),
    ("linux", "x86_64"): ("linux-x64", "libspace3d.so", "libstd-*.so"),
    ("darwin", "arm64"): ("osx-arm64", "libspace3d.dylib", "libstd-*.dylib"),
}


def stage(sdk, artifacts, system, *, archive):
    rid, library, dependency = PLATFORMS[system]
    binary = sdk / "bin" / library
    if not binary.is_file() or not (sdk / "manifest.json").is_file():
        raise FileNotFoundError(f"Expected bin/{library} and manifest.json under {sdk}")
    # Only archive declared SDK files. This also catches stale files when reusing an extracted SDK.
    manifest = json.loads((sdk / "manifest.json").read_text(encoding="utf-8"))
    files = sorted(sdk.rglob("*"))
    if any(f.is_symlink() for f in files):
        raise ValueError(f"Unexpected symlink in the SDK: {sdk}")
    actual = {}
    for file in files:
        if file.is_file() and file != sdk / "manifest.json":
            with file.open("rb") as stream:
                actual[file.relative_to(sdk).as_posix()] = hashlib.file_digest(stream, "sha256").hexdigest()
    if actual != manifest["files"]:
        raise ValueError(f"Runtime files differ from manifest.json under {sdk}")
    std = list(binary.parent.glob(dependency))
    if len(std) > 1:
        raise ValueError(f"Ambiguous standard libraries beside {binary}")

    # Keep managed Space3d.dll and native space3d.dll apart on case-insensitive volumes.
    native = artifacts / "native"
    if native.exists():
        shutil.rmtree(native)
    runtime = native / "runtime"
    runtime.mkdir(parents=True)
    for file in [binary, *std]:
        shutil.copyfile(file, runtime / file.name)
    if std:
        shutil.copytree(sdk / "rust-licenses", runtime / "rust-licenses")
    print(f"Staged {rid} for .NET in {runtime}")

    if archive:
        # The Rust SDK includes compiler metadata and import libraries. Stream its
        # files directly instead of loading the whole dependency graph into memory.
        bundle = artifacts / "bundle"
        bundle.mkdir(exist_ok=True)
        target = bundle / f"space3d-runtime-{rid}.zip"
        with ZipFile(target, "w", compression=ZIP_DEFLATED) as output:
            for file in files:
                if file.is_file():
                    output.write(file, file.relative_to(sdk))
        print(f"Packed {target}")


def verify(bundle, rid):
    """Check all three archives together after the independent CI jobs finish."""
    _, library, dependency = next(target for target in PLATFORMS.values() if target[0] == rid)
    with (
        ZipFile(bundle / f"space3d-runtime-{rid}.zip") as sdk,
        ZipFile(bundle / f"space3d-dotnet-{rid}.zip") as testing,
        ZipFile(bundle / f"space3d-dotnet-player-{rid}.zip") as player,
    ):
        manifest = json.loads(sdk.read("manifest.json"))
        testing.getinfo("native/Space3d.dll")
        dependencies = [name for name in manifest["files"] if Path(name).match(f"bin/{dependency}")]
        for name in [f"bin/{library}", *dependencies]:
            expected = manifest["files"][name]
            for archive, prefix in (
                (sdk, "bin"),
                (testing, "native/runtime"),
                (player, f"player/{rid}/runtime"),
            ):
                with archive.open(f"{prefix}/{Path(name).name}") as stream:
                    if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
                        raise ValueError(f"{archive.filename} contains a different {name}")
        print(f"{rid} engine and dependencies match in Rust, .NET tests and desktop player")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", action="store_true", help="also package the Rust SDK")
    parser.add_argument("--verify", nargs="+", choices=[target[0] for target in PLATFORMS.values()])
    args = parser.parse_args()
    if args.verify:
        for rid in args.verify:
            verify(ARTIFACTS / "bundle", rid)
        return
    arch = platform.machine().lower().replace("amd64", "x86_64")
    system = sys.platform, arch
    if system not in PLATFORMS:
        parser.error(f"unsupported desktop target {system}")
    if given := os.environ.get("SPACE3D_RUNTIME_SDK"):
        stage(Path(given).resolve(), ARTIFACTS, system, archive=args.archive)
        return
    ARTIFACTS.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="rust-sdk-", dir=ARTIFACTS) as scratch:
        sdk = Path(scratch)
        subprocess.run(
            [sys.executable, "src/scripts/build-runtime.py", "--out", str(sdk)],
            cwd=ROOT, check=True,
        )
        stage(sdk, ARTIFACTS, system, archive=args.archive)


if __name__ == "__main__":
    main()
