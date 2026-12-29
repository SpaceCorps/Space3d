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
    "win32": ("win", "space3d.dll", "std-*.dll"),
    "linux": ("linux", "libspace3d.so", "libstd-*.so"),
    "darwin": ("osx", "libspace3d.dylib", "libstd-*.dylib"),
}
ARCHES = {"amd64": "x64", "x86_64": "x64", "arm64": "arm64", "aarch64": "arm64"}
TARGETS = {
    f"{os_name}-{arch}": (library, dependency)
    for os_name, library, dependency in PLATFORMS.values()
    for arch in ("x64", "arm64")
}


def desktop_rid(system, machine):
    return f"{PLATFORMS[system][0]}-{ARCHES[machine.lower()]}"


def check_target(manifest, rid):
    # The two CPUs on each OS use identical library names. Check the actual SDK compiler.
    host = next(line[6:] for line in manifest["rustc"].splitlines() if line.startswith("host: "))
    os_name, arch = rid.split("-")
    cpu = {"arm64": "aarch64", "x64": "x86_64"}[arch]
    target = {"linux": "unknown-linux-gnu", "win": "pc-windows-msvc", "osx": "apple-darwin"}[os_name]
    if host != f"{cpu}-{target}":
        raise ValueError(f"Wrong SDK for {rid}: {host}")


def stage(sdk, artifacts, rid, *, archive):
    library, dependency = TARGETS[rid]
    binary = sdk / "bin" / library
    if not binary.is_file() or not (sdk / "manifest.json").is_file():
        raise FileNotFoundError(f"Expected bin/{library} and manifest.json under {sdk}")
    # Only archive declared SDK files. This also catches stale files when reusing an extracted SDK.
    manifest = json.loads((sdk / "manifest.json").read_text(encoding="utf-8"))
    check_target(manifest, rid)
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
    library, dependency = TARGETS[rid]
    sdk_path = bundle / f"space3d-runtime-{rid}.zip"
    signed = bundle / f"space3d-runtime-{rid}-signed.zip"
    if rid.startswith("win-") and signed.exists():
        sdk_path = signed
    with (
        ZipFile(sdk_path) as sdk,
        ZipFile(bundle / f"space3d-dotnet-{rid}.zip") as testing,
        ZipFile(bundle / f"space3d-dotnet-player-{rid}.zip") as player,
    ):
        manifest = json.loads(sdk.read("manifest.json"))
        check_target(manifest, rid)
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
    parser.add_argument("--verify", nargs="+", choices=TARGETS)
    args = parser.parse_args()
    if args.verify:
        for rid in args.verify:
            verify(ARTIFACTS / "bundle", rid)
        return
    try:
        rid = desktop_rid(sys.platform, platform.machine())
    except KeyError:
        parser.error(f"unsupported desktop target {sys.platform} {platform.machine()}")
    if given := os.environ.get("SPACE3D_RUNTIME_SDK"):
        stage(Path(given).resolve(), ARTIFACTS, rid, archive=args.archive)
        return
    ARTIFACTS.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="rust-sdk-", dir=ARTIFACTS) as scratch:
        sdk = Path(scratch)
        subprocess.run(
            [sys.executable, "src/scripts/build-runtime.py", "--out", str(sdk)],
            cwd=ROOT, check=True,
        )
        stage(sdk, ARTIFACTS, rid, archive=args.archive)


if __name__ == "__main__":
    main()
