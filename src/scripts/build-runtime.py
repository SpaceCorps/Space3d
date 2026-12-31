#!/usr/bin/env python3
"""Build a desktop Space3D distribution using the workspace's pinned compiler."""
import argparse
import ctypes
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[2]
WIN = sys.platform == "win32"
MAC = sys.platform == "darwin"
DLL = "space3d.dll" if WIN else "libspace3d.dylib" if MAC else "libspace3d.so"
RUSTC = ["rustc", "--edition=2024", "-Cstrip=debuginfo"]
if WIN:
    RUSTC += ["-Clinker=rust-lld.exe"]


def run(cmd, **kw):
    # The per-crate search paths can exceed the Windows command line limit.
    if WIN and cmd[0] == "rustc" and len(subprocess.list2cmdline(cmd)) > 30000:
        with tempfile.TemporaryDirectory(prefix="space3d-rustc-") as tmp:
            args = Path(tmp) / "args.txt"
            args.write_text("\n".join(map(str, cmd[1:])) + "\n", encoding="utf-8", newline="\n")
            return subprocess.run(["rustc", f"@{args}"], check=True, cwd=ROOT, **kw)
    return subprocess.run(cmd, check=True, cwd=ROOT, **kw)


def read(cmd):
    return run(cmd, capture_output=True, text=True).stdout.strip()


def sha256(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def manifest(out):
    data = {
        "version": tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"],
        "abi": 65536,
        "rustc": read(["rustc", "-vV"]),
        "commit": read(["git", "rev-parse", "HEAD"]),
        "files": {
            path.relative_to(out).as_posix(): sha256(path)
            for path in sorted(out.rglob("*"))
            if path.is_file() and path != out / "manifest.json"
        },
    }
    (out / "manifest.json").write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8", newline="\n")


def compile_engine(dlss):
    # A single Cargo build picks one version and feature set for the entire SDK.
    # The companion provider and the engine exchange Rust GPU objects. Reject
    # a plugin built against any other revision, compiler or feature set.
    identity = read(["git", "rev-parse", "HEAD"]) + read(["rustc", "-vV"]) + str(dlss)
    env = dict(os.environ, SPACE3D_PROVIDER_ID=hashlib.sha256(identity.encode()).hexdigest())
    result = run([
        "cargo", "rustc", "--profile", "runtime", "--locked", "-p", "space3d-dotnet-native",
        "--lib", "--crate-type=rlib", "--features", "dlss" if dlss else "sdk,tools" if MAC else "sdk",
        "--message-format=json-render-diagnostics",
    ], stdout=subprocess.PIPE, env=env)
    return runtime_artifacts(result.stdout)


def runtime_artifacts(messages):
    paths, native, search = set(), set(), set()
    for line in messages.splitlines():
        item = json.loads(line)
        if item["reason"] == "build-script-executed":
            for value in item["linked_paths"]:
                p = Path(value.removeprefix("native="))
                if p.is_dir():
                    native.add(p.resolve())
        if item["reason"] == "compiler-artifact":
            files = {Path(f).resolve() for f in item["filenames"]}
            paths.update(files)
            # Cargo 1.100+ can put each crate under its own build/<crate>/<hash>/out.
            # Host proc macros may also live outside the target directory.
            search.update(f.parent for f in files if f.suffix == ".rlib" or "proc-macro" in item["target"]["kind"])
    engine, = [f for f in paths if f.name.startswith("libspace3d_dotnet_native") and f.suffix == ".rlib"]
    return engine, paths, sorted(native), sorted(search)


def dependency_flags(directories):
    return [arg for path in directories for arg in ("-L", f"dependency={path}")]


def metadata_only(src, dest):
    # rustc expects an ar member named lib.rmeta inside an rlib for downstream
    # monomorphization. Ship no object code or static copies of the renderer.
    with src.open("rb") as f:
        magic = f.read(8)
        if magic != b"!<arch>\n":
            raise ValueError(f"Bad archive {src}")
        while h := f.read(60):
            size = int(h[48:58].strip())
            padded = size + size % 2
            # BSD/Darwin archives store long member names (including
            # lib.rmeta) in the payload. Keep the original ar header and
            # padding so that rustc can map the metadata without copying it.
            name = h[:16].rstrip(b" /")
            prefix = b""
            if name.startswith(b"#1/"):
                count = int(name[3:])
                if count > size:
                    raise ValueError(f"Invalid archive member in {src}")
                prefix = f.read(count)
                name = prefix.rstrip(b"\0")
            if name == b"lib.rmeta":
                body = prefix + f.read(padded - len(prefix))
                if len(body) != padded:
                    raise ValueError(f"Truncated metadata {src}")
                dest.write_bytes(magic + h + body)
                return
            f.seek(padded - len(prefix), 1)
    raise ValueError(f"Missing lib.rmeta in {src}")


def check_binary(folder):
    # Load by absolute path so an old engine elsewhere cannot pass this test.
    lib = ctypes.CDLL(str(folder / DLL))
    lib.s3d_hash.restype = ctypes.c_uint64
    if lib.s3d_abi_version() != 65536 or not lib.s3d_hash():
        raise RuntimeError("C ABI mismatch")
    for name in ("s3d_new", "s3d_step", "s3d_free", "s3d_window", "s3d_run", "s3d_region"):
        getattr(lib, name)


def link_sdk(out, engine, paths, native, search):
    binaries, deps, libs = (out / d for d in ("bin", "deps", "native"))
    for d in (binaries, deps, libs):
        d.mkdir(parents=True)
    libdir = Path(read(["rustc", "--print", "target-libdir"]))
    std, = libdir.glob("std-*.dll" if WIN else "libstd-*.dylib" if MAC else "libstd-*.so")
    shutil.copyfile(std, binaries / std.name)
    if WIN:
        for directory in native:
            for lib in directory.glob("windows.*.lib"):
                shutil.copyfile(lib, libs / lib.name)
    loader = [] if WIN else ["-Clink-arg=-Wl,-rpath," + ("@loader_path" if MAC else "$ORIGIN")]
    if MAC:
        loader += ["-Clink-arg=-Wl,-install_name,@rpath/libspace3d.dylib"]
    run(RUSTC + [
        "--crate-type=dylib", "--crate-name=space3d", "-Cmetadata=space3d040",
        "-Cprefer-dynamic", "-Copt-level=3", "--out-dir", binaries,
        "src/runtime/exports.rs", "--extern", f"native={engine}",
        *dependency_flags(search), *loader,
        *[arg for p in native for arg in ("-L", f"native={p}")],
    ])
    for extra in binaries.glob("*.pdb"):
        extra.unlink()
    check_binary(binaries)
    # Discover exactly the outputs rustc reads, not everything in a shared target.
    # An isolated second link catches omissions and compiler log format changes.
    with tempfile.TemporaryDirectory(prefix="space3d-runtime-probe-") as tmp:
        exe = Path(tmp) / ("probe.exe" if WIN else "probe")
        env = os.environ.copy()
        variable = "PATH" if WIN else "DYLD_LIBRARY_PATH" if MAC else "LD_LIBRARY_PATH"
        env[variable] = str(binaries) + os.pathsep + env.get(variable, "")
        def smoke(metadata, trace):
            child = env.copy()
            if trace:
                child["RUSTC_LOG"] = "rustc_metadata::locator=info"
            try:
                result = run(RUSTC + [
                    "--extern", f"space3d={binaries / DLL}", *dependency_flags(metadata),
                    "-L", f"native={libs}", "-o", exe, "src/runtime/probe.rs",
                ], env=child, stderr=subprocess.PIPE)
            except subprocess.CalledProcessError as e:
                sys.stderr.buffer.write(e.stderr[-4096:])
                raise
            run([exe], env=env)
            return result.stderr.decode("utf-8")
        used = set()
        for line in smoke(search, True).splitlines():
            _, sep, name = line.partition("reading metadata from: ")
            if sep:
                path = Path(name.strip()).resolve()
                # Cargo reports the top-level primary artifact, but rustc
                # resolves its hashed hard link under deps.
                primary = path.name.startswith("libspace3d_dotnet_native-") and sha256(path) == sha256(engine)
                if (path in paths or primary) and path.parent in search and path.suffix != ".rmeta":
                    used.add(path)
        for src in sorted(used):
            if src.suffix == ".rlib":
                metadata_only(src, deps / src.name)
            elif src.suffix in (".dll", ".so", ".dylib"):
                shutil.copyfile(src, deps / src.name)
            else:
                raise ValueError(src)
        smoke([deps], False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--dlss", action="store_true", help="requires the NVIDIA and Vulkan SDKs")
    parser.add_argument("--after-signing", action="store_true", help="rehash signed files in this build")
    args = parser.parse_args()
    out = args.out.resolve()
    if args.after_signing:
        prior = json.loads((out / "manifest.json").read_text(encoding="utf-8"))
        if prior["commit"] != read(["git", "rev-parse", "HEAD"]) or prior["rustc"] != read(["rustc", "-vV"]):
            raise ValueError("Rebuild before signing with another revision or compiler")
        check_binary(out / "bin")
        manifest(out)
        return
    if out.exists() and any(out.iterdir()):
        parser.error("Choose an empty output directory")
    link_sdk(out, *compile_engine(args.dlss))
    (out / "rust").mkdir()
    run(RUSTC + [
        "--crate-type=rlib", "--crate-name=player", "--cfg", "unified_runtime",
        "-Copt-level=3", "-Cpanic=abort", "src/rust-player/player.rs",
        "-o", out / "rust/libplayer.rlib",
    ])
    starter = out / "starter"
    starter.mkdir()
    version = tomllib.loads((ROOT / "rust-toolchain.toml").read_text(encoding="utf-8"))["toolchain"]["channel"]
    (starter / "rust-toolchain.toml").write_text(f'[toolchain]\nchannel = "{version}"\nprofile = "minimal"\n')
    for path in ("src/rust-player/game.rs", "src/rust-player/scene.ron", "src/runtime/build.py"):
        shutil.copyfile(ROOT / path, starter / Path(path).name)
    for name in ("LICENSE", "NOTICE"):
        shutil.copyfile(ROOT / name, out / name)
    doc = Path(read(["rustc", "--print", "sysroot"])) / "share/doc/rust"
    shutil.copytree(doc / "licenses", out / "rust-licenses")
    shutil.copyfile(doc / "COPYRIGHT-library.html", out / "rust-licenses/COPYRIGHT-library.html")
    shutil.copyfile(ROOT / "src/runtime/README.md", out / "README.md")
    shutil.copyfile(ROOT / "src/runtime/probe.rs", out / "probe.rs")
    # Never include local build output, generated bindings or vendor SDK files.
    if not MAC and not args.dlss and "host: x86_64-" in read(["rustc", "-vV"]):
        plugin = ROOT / "src/runtime/dlss"
        for name in (
            "Cargo.toml", "Cargo.lock", "README.md", "enable.py", "probe.rs", "src/lib.rs",
            "ash/Cargo.toml", "ash/src/lib.rs", "wgpu/Cargo.toml", "wgpu/src/lib.rs",
            "sdk/Cargo.toml", "sdk/build.rs", "sdk/src/lib.rs",
        ):
            target = out / "dlss" / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(plugin / name, target)
    shutil.copyfile(ROOT / "src/runtime/benchmark.py", out / "benchmark.py")
    manifest(out)
    with tempfile.TemporaryDirectory(prefix="space3d-portable-") as tmp:
        project = Path(tmp) / "game"
        shutil.copytree(starter, project)
        run([sys.executable, project / "build.py", "--sdk", out, "--test"])


if __name__ == "__main__":
    main()
