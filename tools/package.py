"""Build the updater's ZIP and checksum from dist/stage/Skyleaf.

    python tools/package.py 0.12.0

Run on Windows and use the same release build for all binaries. Stage the paths listed in
tools/package-files.txt and the notices in vendor/pdfium/licenses. Requires Python 3.11+.
"""
import ctypes
import hashlib
import os
from pathlib import Path
import shutil
import stat
import sys
import tempfile
import tomllib
import zipfile


def digest(path):
    with path.open("rb") as src:
        return hashlib.file_digest(src, "sha256").hexdigest()


def require_regular(path, directory=False):
    meta = path.lstat()
    redirected = getattr(meta, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    expected = stat.S_ISDIR(meta.st_mode) if directory else stat.S_ISREG(meta.st_mode) and meta.st_size
    if redirected or not expected:
        raise ValueError(f"unexpected or empty package entry: {path}")


def inventory(root, src):
    required = set((root / "tools/package-files.txt").read_text(encoding="utf-8").splitlines())
    originals = {
        "LICENSE.txt": root / "LICENSE",
        "licenses/gpui-LICENSE.txt": root / "vendor/gpui/LICENSE-APACHE",
        "licenses/pdfium/LICENSE.txt": root / "vendor/pdfium/LICENSE",
        "pdfium.dll": root / "vendor/pdfium/pdfium.dll",
        "tools/register.ps1": root / "tools/register.ps1",
        "tools/thumbnail-registration.ps1": root / "tools/thumbnail-registration.ps1",
    }
    for notice in (root / "vendor/pdfium/licenses").iterdir():
        if notice.suffix not in (".txt", ".ijg", ".md"):
            raise ValueError(f"review new PDFium notice format with the updater: {notice.name}")
        originals["licenses/pdfium/" + notice.name] = notice
    required.update(originals)
    directories = {p.as_posix() for name in required for p in Path(name).parents}
    found = set()
    todo = [src]
    while todo:
        folder = todo.pop()
        require_regular(folder, directory=True)
        for entry in folder.iterdir():
            name = entry.relative_to(src).as_posix()
            if name in directories:
                todo.append(entry)
            elif name in required:
                require_regular(entry)
                if name in originals and digest(entry) != digest(originals[name]):
                    raise ValueError(f"staged file differs from source: {name}")
                found.add(name)
            else:
                raise ValueError(f"unexpected package entry: {name}")
    if missing := sorted(required - found):
        raise ValueError("missing " + ", ".join(missing))
    return sorted(found)


def check_executable(path, version):
    """Read the fixed version resource without loading or running staged code."""
    api = ctypes.WinDLL("version")
    size = api.GetFileVersionInfoSizeW(str(path), None)
    if size:
        buf = ctypes.create_string_buffer(size)
        words = ctypes.POINTER(ctypes.c_uint32)()
        length = ctypes.c_uint()
        if (api.GetFileVersionInfoW(str(path), 0, size, buf)
                and api.VerQueryValueW(buf, "\\", ctypes.byref(words), ctypes.byref(length))
                and length.value >= 24 and words[0] == 0xFEEF04BD):
            expected = tuple(map(int, version.split("."))) + (0,)
            if all((words[i] >> 16, words[i] & 65535, words[i+1] >> 16, words[i+1] & 65535) == expected
                   for i in (2, 4)):
                return
    raise ValueError(f"staged EXE has missing or mismatched version, expected {version}")


def pack(root, version):
    package = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))["package"]
    if version != package["version"]:
        raise ValueError(f"requested {version}, Cargo.toml has {package['version']}")
    dist = root / "dist"
    src = dist / "stage/Skyleaf"
    require_regular(dist, directory=True)
    require_regular(dist / "stage", directory=True)
    names = inventory(root, src)
    check_executable(src / "skyleaf.exe", version)
    out = dist / f"Skyleaf-{version}-win-x64.zip"
    destination = out.with_suffix(".zip.sha256")
    with tempfile.TemporaryDirectory(dir=dist) as staging:
        archive = Path(staging) / out.name
        checksum = Path(staging) / destination.name
        with zipfile.ZipFile(archive, "x", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
            for name in names:
                # Do not encode local file times, attributes or directory order.
                info = zipfile.ZipInfo("Skyleaf/" + name)
                info.create_system = 0
                info.external_attr = 0x20
                z.writestr(info, (src / name).read_bytes(), zipfile.ZIP_DEFLATED, compresslevel=9)
        with zipfile.ZipFile(archive) as z:
            if bad := z.testzip():
                raise ValueError(f"ZIP verification failed: {bad}")
        sha = digest(archive)
        checksum.write_text(f"{sha}  {out.name}\n", encoding="ascii", newline="\n")
        old_checksum = Path(staging) / "previous.sha256"
        if destination.is_file():
            shutil.copyfile(destination, old_checksum)
        os.replace(checksum, destination)
        try:
            os.replace(archive, out)
        except OSError:
            if old_checksum.exists():
                os.replace(old_checksum, destination)
            else:
                destination.unlink()
            raise
    return out, sha


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: python tools/package.py VERSION")
    try:
        out, sha = pack(Path(__file__).resolve().parents[1], sys.argv[1])
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        sys.exit(str(error))
    print(f"{out}  {out.stat().st_size} bytes  sha256 {sha}")
