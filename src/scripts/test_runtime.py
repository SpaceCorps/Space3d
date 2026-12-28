"""Verify the archive formats that Rust emits on desktop targets."""
import runpy
import tempfile
import unittest
from pathlib import Path

metadata_only = runpy.run_path(str(Path(__file__).with_name("build-runtime.py")))["metadata_only"]


def member(name, data):
    return f"{name:<16}{0:<12}{0:<6}{0:<6}{644:<8}{len(data):<10}".encode() + b"\x60\n" + data + b"\n" * (len(data) % 2)


class MetadataTests(unittest.TestCase):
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
