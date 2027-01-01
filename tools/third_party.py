"""Writes the licence notices of the Windows viewer and thumbnail worker dependencies (MIT, BSD and similar
licences ask for their copyright text to go along with the program) into one text file:

    python tools/third_party.py dist/stage/Skyleaf/licenses/rust-crates.txt

Inter's licence goes at the end of the same file: installed versions accept an update only with the
file names they already know (tools/package-files.txt), so it can't be a file of its own.
PDFium's own licences are in vendor/pdfium/licenses, GPUI's in vendor/gpui.
"""
import json
import os
import subprocess
import sys

NAMES = ("license", "licence", "copying", "notice", "unlicense")


def main():
    out = sys.argv[1]
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    # the crates in the Windows build (normal dependencies only, no build or test tools)
    tree = subprocess.run(
        ["cargo", "tree", "--workspace", "--locked", "-e", "normal", "--target", "x86_64-pc-windows-msvc", "--prefix", "none", "-f", "{p}"],
        cwd=root, capture_output=True, text=True, encoding="utf-8", check=True).stdout
    wanted = set()
    for line in tree.splitlines():
        parts = line.replace(" (*)", "").split()
        if len(parts) >= 2 and parts[1].startswith("v"):
            wanted.add((parts[0], parts[1][1:]))
    meta = json.loads(subprocess.run(["cargo", "metadata", "--locked", "--filter-platform", "x86_64-pc-windows-msvc", "--format-version", "1"], cwd=root,
                                     capture_output=True, text=True, encoding="utf-8", check=True).stdout)
    sections = []
    for pkg in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
        if (pkg["name"], pkg["version"]) not in wanted or pkg["id"] in meta["workspace_members"]:
            continue
        folder = os.path.dirname(pkg["manifest_path"])
        texts = []
        for f in sorted(os.listdir(folder)):
            if f.lower().startswith(NAMES) and os.path.isfile(os.path.join(folder, f)):
                with open(os.path.join(folder, f), encoding="utf-8", errors="replace") as fh:
                    texts.append("--- %s ---\n%s" % (f, fh.read().strip()))
        authors = ", ".join(pkg.get("authors") or [])
        head = "%s %s\nLicence: %s" % (pkg["name"], pkg["version"], pkg.get("license") or "see below")
        if authors:
            head += "\nAuthors: %s" % authors
        if pkg.get("repository"):
            head += "\nSource: %s" % pkg["repository"]
        if not texts:
            texts.append("(no licence file in the package; its licence is the one named above)")
        sections.append(head + "\n\n" + "\n\n".join(texts))
    os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
    with open(out, "w", encoding="utf-8", newline="\r\n") as fh:
        fh.write("Skyleaf includes the following Rust crates. Their licences and copyright notices:\n\n")
        fh.write(("\n\n" + "=" * 78 + "\n\n").join(sections) + "\n")
        with open(os.path.join(root, "resources/fonts/Inter-OFL.txt"), encoding="utf-8") as font:
            fh.write("\n\n" + "=" * 78 + "\n\nSkyleaf's text is set in Inter (Regular and SemiBold), included in skyleaf.exe:\n\n" + font.read().strip() + "\n")
    print("%d crates -> %s" % (len(sections), out))


if __name__ == "__main__":
    main()
