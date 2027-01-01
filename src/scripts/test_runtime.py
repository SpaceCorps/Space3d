"""Verify Cargo dependency paths and Rust metadata archives for desktop SDKs."""
import json
import runpy
import tempfile
import unittest
from pathlib import Path

driver = runpy.run_path(str(Path(__file__).with_name("build-runtime.py")))
metadata_only = driver["metadata_only"]


def member(name, data):
    return f"{name:<16}{0:<12}{0:<6}{0:<6}{644:<8}{len(data):<10}".encode() + b"\x60\n" + data + b"\n" * (len(data) % 2)


class DesktopTests(unittest.TestCase):
    def test_desktop_targets(self):
        pack = runpy.run_path(str(Path(__file__).resolve().parents[1] / "dotnet/tools/desktop_runtime.py"))
        systems = [
            ("win32", "AMD64", "win-x64", "x86_64-pc-windows-msvc"),
            ("win32", "ARM64", "win-arm64", "aarch64-pc-windows-msvc"),
            ("linux", "x86_64", "linux-x64", "x86_64-unknown-linux-gnu"),
            ("linux", "aarch64", "linux-arm64", "aarch64-unknown-linux-gnu"),
            ("darwin", "x86_64", "osx-x64", "x86_64-apple-darwin"),
            ("darwin", "arm64", "osx-arm64", "aarch64-apple-darwin"),
        ]
        self.assertEqual(set(pack["TARGETS"]), {row[2] for row in systems})
        for platform, machine, rid, host in systems:
            with self.subTest(rid=rid):
                self.assertEqual(pack["desktop_rid"](platform, machine), rid)
                manifest = {"rustc": f"rustc 1.98.1\nhost: {host}\nrelease: 1.98.1"}
                pack["check_target"](manifest, rid)
                for other in pack["TARGETS"]:
                    if other != rid:
                        with self.assertRaises(ValueError):
                            pack["check_target"](manifest, other)
        with self.assertRaises(KeyError):
            pack["desktop_rid"]("win32", "x86")


class MetadataTests(unittest.TestCase):
    def test_target_and_host_metadata(self):
        def artifact(kind, path):
            return json.dumps({"reason": "compiler-artifact", "target": {"kind": [kind]}, "filenames": [str(path)]})

        target = Path("build/target/runtime/deps").resolve()
        host = Path("build/runtime/deps").resolve()
        for directory in (target, host):
            with self.subTest(directory=directory):
                lines = [
                    artifact("lib", target / "libspace3d_core-123.rlib"),
                    artifact("lib", target.parent / "libspace3d_dotnet_native.rlib"),
                    artifact("proc-macro", directory / "libderive-456.so"),
                    artifact("proc-macro", directory / "libderive-789.so"),
                    artifact("custom-build", host.parent / "build" / "build-script"),
                ]
                _, _, _, search = driver["runtime_artifacts"]("\n".join(lines))
                expected = sorted({target, target.parent, directory})
                self.assertEqual(search, expected)
                flags = [arg for path in expected for arg in ("-L", f"dependency={path}")]
                self.assertEqual(driver["dependency_flags"](search), flags)

        core = target / "build/space3d-core/123/out"
        ui = target / "build/space3d-ui/456/out"
        derive = host / "build/derive/789/out"
        lines = [
            artifact("lib", core / "libspace3d_core-123.rlib"),
            artifact("lib", ui / "libspace3d_ui-456.rlib"),
            artifact("lib", target / "libspace3d_dotnet_native.rlib"),
            artifact("proc-macro", derive / "libderive-789.so"),
            artifact("custom-build", host / "other/build-script"),
        ]
        _, _, _, search = driver["runtime_artifacts"]("\n".join(lines))
        self.assertEqual(search, sorted({core, ui, derive, target}))

    def test_isolated_metadata(self):
        for name, prefix in [("lib.rmeta/", b""), ("#1/12", b"lib.rmeta\0\0\0")]:
            with self.subTest(name=name), tempfile.TemporaryDirectory() as tmp:
                src, dst = Path(tmp) / "in.rlib", Path(tmp) / "out.rlib"
                magic = b"!<arch>\n"
                metadata = member(name, prefix + b"rustc")
                src.write_bytes(magic + member("#1/4", b"foo\0body") + metadata + member("obj.o/", b"object"))
                metadata_only(src, dst)
                self.assertEqual(dst.read_bytes(), magic + metadata)
                src.write_bytes(magic + metadata[:-3])
                with self.assertRaises(ValueError):
                    metadata_only(src, dst)


if __name__ == "__main__":
    unittest.main()
