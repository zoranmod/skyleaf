"""Offline release inventory and rollback tests. Run with python tools/test_package.py."""
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import package


class Packaging(unittest.TestCase):
    def setUp(self):
        # Synthetic payloads have no Win32 version resource.
        self.enterContext(patch.object(package, "check_executable"))
        workspace = tempfile.TemporaryDirectory()
        self.addCleanup(workspace.cleanup)
        self.root = root = Path(workspace.name)
        self.src = root / "dist/stage/Skyleaf"
        (root / "Cargo.toml").write_text('[package]\nversion = "1.2.3"\n')
        manifest = Path(__file__).with_name("package-files.txt").read_bytes()
        (root / "tools").mkdir()
        (root / "tools/package-files.txt").write_bytes(manifest)
        for name in ["LICENSE", "tools/register.ps1", "tools/thumbnail-registration.ps1",
                     "vendor/gpui/LICENSE-APACHE", "vendor/pdfium/LICENSE", "vendor/pdfium/pdfium.dll",
                     "vendor/pdfium/licenses/test.txt"]:
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_bytes(b"data")
        self.names = manifest.decode().splitlines() + ["licenses/pdfium/test.txt"]
        for name in self.names:
            (self.src / name).parent.mkdir(parents=True, exist_ok=True)
            (self.src / name).write_bytes(b"data")

    def test_inventory_and_reproducibility(self):
        out, sha = package.pack(self.root, "1.2.3")
        with zipfile.ZipFile(out) as z:
            self.assertEqual(z.namelist(), ["Skyleaf/" + n for n in sorted(self.names)])
        os.utime(self.src / "skyleaf.exe", (1, 1))
        self.assertEqual(package.pack(self.root, "1.2.3")[1], sha)
        self.assertEqual(out.with_suffix(".zip.sha256").read_bytes(), f"{sha}  {out.name}\n".encode())

    def test_reject_wrong_version_stale_dll_missing_and_extra_files(self):
        with self.assertRaisesRegex(ValueError, "Cargo.toml"):
            package.pack(self.root, "1.2.4")
        for name, data, reason in [("notes.pdf", b"personal", "unexpected"),
                                   ("pdfium.dll", b"stale", "differs"),
                                   ("licenses/pdfium/test.txt", None, "missing"),
                                   ("skyleaf-thumbnail-worker.exe", b"", "empty")]:
            path = self.src / name
            if data is None:
                path.unlink()
            else:
                path.write_bytes(data)
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, reason):
                package.pack(self.root, "1.2.3")
            if name == "notes.pdf":
                path.unlink()
            else:
                path.write_bytes(b"data")

    def test_replace_failure_preserves_both_outputs(self):
        out, sha = package.pack(self.root, "1.2.3")
        replace = os.replace

        def fail_archive(source, target):
            if target == out:
                raise PermissionError("in use")
            replace(source, target)

        (self.src / "skyleaf.exe").write_bytes(b"changed")
        with patch.object(os, "replace", fail_archive), self.assertRaises(PermissionError):
            package.pack(self.root, "1.2.3")
        self.assertEqual(package.digest(out), sha)
        self.assertEqual(out.with_suffix(".zip.sha256").read_bytes(), f"{sha}  {out.name}\n".encode())


if __name__ == "__main__":
    unittest.main()
