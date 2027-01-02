"""Build the game-local provider from your licensed NVIDIA SDK. Never modifies Space3D."""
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

ROOT = Path(__file__).resolve().parent
WIN = sys.platform == "win32"
ENGINE = "space3d.dll" if WIN else "libspace3d.so"
PLUGIN = "space3d_dlss.dll" if WIN else "libspace3d_dlss.so"


def digest(file):
    with file.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def build(sdk, env):
    command = ["cargo", "build", "--locked", "--profile", "dlss", "--manifest-path", str(ROOT / "Cargo.toml"),
               "--message-format=json-render-diagnostics"]
    for key in ["DLSS_SDK", "VULKAN_SDK"]:
        if not env.get(key) or not Path(env[key]).is_dir():
            raise SystemExit(f"Set {key} to your SDK folder. See dlss/README.md")
        env[key] = str(Path(env[key]).resolve())
    if env.get("LIBCLANG_PATH"):
        env["PATH"] = env["LIBCLANG_PATH"] + os.pathsep + env["PATH"]
    # Leave a verified, potentially read-only SDK untouched.
    env.setdefault("CARGO_TARGET_DIR", str(Path.home() / ".cache/space3d/cargo-target"))
    env["SPACE3D_SDK"] = str(sdk)
    result = subprocess.run(command, env=env, check=True, stdout=subprocess.PIPE)
    for line in result.stdout.splitlines():
        artifact = json.loads(line)
        if artifact["reason"] == "compiler-artifact" and artifact["target"]["name"] == "space3d_dlss":
            for name in artifact["filenames"]:
                if Path(name).name == PLUGIN:
                    return Path(name)
    raise RuntimeError(f"No {PLUGIN} in Cargo output")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk", default=ROOT.parent, type=Path)
    parser.add_argument("--game-dir", required=True, type=Path, help="directory containing the game executable")
    parser.add_argument("--test", action="store_true", help="require an RTX GPU and verify five frames")
    args = parser.parse_args()
    if sys.platform not in ("win32", "linux") or platform.machine().lower() not in ("x86_64", "amd64"):
        parser.error("DLSS requires Windows or Linux x64 and Vulkan")
    sdk, game = args.sdk.resolve(), args.game_dir.resolve()
    if game.is_relative_to(sdk):
        parser.error("Keep the game outside the verified SDK")
    info = json.loads((sdk / "manifest.json").read_text(encoding="utf-8"))
    if info["version"] != "0.5.1" or info["abi"] != 65536:
        parser.error("Requires Space3D 0.5.1 with ABI 1")
    env = os.environ.copy()
    # Ask rustup to use the exact paired compiler, even from another project's directory.
    env["RUSTUP_TOOLCHAIN"] = info["rustc"].split()[1]
    if subprocess.check_output(["rustc", "-vV"], text=True, env=env).strip() != info["rustc"]:
        parser.error("Install the exact compiler in manifest.json")
    engine = sdk / "bin" / ENGINE
    if digest(engine) != info["files"]["bin/" + ENGINE]:
        parser.error("SDK engine failed checksum verification")
    if (game / ENGINE).exists() and digest(game / ENGINE) != digest(engine):
        parser.error("Game engine differs from this SDK")
    plugin = build(sdk, env)
    vendor = Path(env["DLSS_SDK"]) / "lib" / ("Windows_x86_64" if WIN else "Linux_x86_64") / "rel"
    if WIN:
        library = vendor / "nvngx_dlss.dll"
    else:
        library = next(iter(sorted(vendor.glob("libnvidia-ngx-dlss.so*"))), None)
    if library is None or not library.is_file():
        parser.error(f"Missing Super Resolution release library in {vendor}")
    if args.test:
        with tempfile.TemporaryDirectory(prefix="space3d-dlss-") as tmp:
            directory = Path(tmp)
            exe = directory / ("probe.exe" if WIN else "probe")
            for file in (plugin, library):
                shutil.copyfile(file, directory / file.name)
            variable = "PATH" if WIN else "LD_LIBRARY_PATH"
            env[variable] = os.pathsep.join([str(sdk / "bin"), str(directory), env.get(variable, "")])
            subprocess.run(["rustc", "--edition=2024", *(["-Clinker=rust-lld.exe"] if WIN else []),
                            "--extern", f"space3d={engine}", "-L", f"dependency={sdk / 'deps'}",
                            "-L", f"native={sdk / 'native'}", ROOT / "probe.rs", "-o", exe], env=env, check=True)
            # GPU driver helpers can outlive the probe and inherit its working
            # directory. Keep that directory outside the temporary output.
            subprocess.run([exe], env=env, check=True)
    game.mkdir(exist_ok=True, parents=True)
    for source in (library, plugin):
        dest = game / source.name
        if dest.is_symlink() or (dest.exists() and digest(dest) != digest(source)):
            parser.error(f"Move the previous {dest} before installing")
    for source in (library, plugin):
        dest = game / source.name
        if not dest.exists():
            shutil.copyfile(source, dest)
    print(f"Installed {PLUGIN} and {library.name} beside the game. Restart with DLSS enabled.")


if __name__ == "__main__":
    main()
