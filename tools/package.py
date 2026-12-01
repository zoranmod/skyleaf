"""Packs dist/stage/Skyleaf into the release zip and its checksum, the two files Skyleaf's updater
looks for on a release:

    python tools/package.py 0.7.1
    -> dist/Skyleaf-0.7.1-win-x64.zip and dist/Skyleaf-0.7.1-win-x64.zip.sha256

Paths in the zip use "/" (Windows' tar, which the updater unpacks with, reads them as folders).
"""
import hashlib
import os
import sys
import zipfile


def main():
    version = sys.argv[1]
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    src = os.path.join(root, "dist", "stage", "Skyleaf")
    name = "Skyleaf-%s-win-x64.zip" % version
    out = os.path.join(root, "dist", name)
    for need in ("skyleaf.exe", "pdfium.dll"):
        if not os.path.isfile(os.path.join(src, need)):
            sys.exit("missing " + need)
    if os.path.exists(out):
        os.remove(out)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for base, dirs, files in os.walk(src):
            dirs.sort()
            for f in sorted(files):
                full = os.path.join(base, f)
                z.write(full, "Skyleaf/" + os.path.relpath(full, src).replace("\\", "/"))
    digest = hashlib.sha256(open(out, "rb").read()).hexdigest()
    with open(out + ".sha256", "w", newline="\n") as fh:
        fh.write("%s  %s\n" % (digest, name))
    print("%s  %d bytes  sha256 %s" % (out, os.path.getsize(out), digest))


if __name__ == "__main__":
    main()
