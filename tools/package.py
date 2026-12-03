"""Packs dist/stage/Skyleaf into the release zip and its checksum, the two files Skyleaf's updater
looks for on a release:

    python tools/package.py 0.7.1
    -> dist/Skyleaf-0.7.1-win-x64.zip and dist/Skyleaf-0.7.1-win-x64.zip.sha256

Paths in the zip use "/" (Windows' tar, which the updater unpacks with, reads them as folders).
Stage skyleaf.exe, pdfium.dll, skyleaf_thumbnail.dll and skyleaf-thumbnail-worker.exe
from the same release build. Put register.ps1 and thumbnail-registration.ps1 under tools/.
"""
import hashlib
import os
import shutil
import sys
import tempfile
import zipfile


def main():
    version = sys.argv[1]
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    src = os.path.join(root, "dist", "stage", "Skyleaf")
    name = "Skyleaf-%s-win-x64.zip" % version
    out = os.path.join(root, "dist", name)
    for need in ("skyleaf.exe", "pdfium.dll", "skyleaf_thumbnail.dll", "skyleaf-thumbnail-worker.exe",
                 "tools/register.ps1", "tools/thumbnail-registration.ps1"):
        if not os.path.isfile(os.path.join(src, need)):
            sys.exit("missing " + need)
    with tempfile.TemporaryDirectory(dir=os.path.dirname(out)) as staging:
        archive = os.path.join(staging, name)
        checksum = archive + ".sha256"
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
            for base, dirs, files in os.walk(src, onerror=raise_walk_error):
                dirs.sort()
                for f in sorted(files):
                    full = os.path.join(base, f)
                    z.write(full, "Skyleaf/" + os.path.relpath(full, src).replace("\\", "/"))
        sha = hashlib.sha256()
        with open(archive, "rb") as fh:
            for block in iter(lambda: fh.read(1024 * 1024), b""):
                sha.update(block)
        digest = sha.hexdigest()
        with open(checksum, "w", newline="\n") as fh:
            fh.write("%s  %s\n" % (digest, name))
        old_checksum = os.path.join(staging, "previous.sha256")
        destination = out + ".sha256"
        if os.path.isfile(destination):
            shutil.copyfile(destination, old_checksum)
        os.replace(checksum, destination)
        try:
            os.replace(archive, out)
        except OSError:
            if os.path.exists(old_checksum):
                os.replace(old_checksum, destination)
            else:
                os.remove(destination)
            raise
    print("%s  %d bytes  sha256 %s" % (out, os.path.getsize(out), digest))


def raise_walk_error(error):
    raise error


if __name__ == "__main__":
    main()
