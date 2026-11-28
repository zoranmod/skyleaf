"""Writes test PDFs for Skyleaf's measurements (no third-party modules).

    python tools/make_test_pdf.py out_dir

text.pdf  - 300 A4 pages of text, rules and shapes (a long report)
mixed.pdf - 40 pages, A4 portrait, A4 landscape and Letter mixed, with fine lines to check sharpness
"""

import math
import os
import sys
import zlib

WORDS = ("skyleaf reader page render tile pixel sharp zoom scroll print fast small window theme glass "
         "light dark oled cloud folder document vector font line curve shade colour margin column").split()


def pdf(pages, fonts=True):
    """pages: list of (width, height, content stream bytes). Returns the file's bytes."""
    objs = []

    def add(body):
        objs.append(body)
        return len(objs)

    catalog = add(None)
    pages_id = add(None)
    font = add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    font_b = add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>")
    kids = []
    for w, h, content in pages:
        data = zlib.compress(content)
        c = add(b"<< /Length %d /Filter /FlateDecode >>\nstream\n" % len(data) + data + b"\nendstream")
        kids.append(add(b"<< /Type /Page /Parent %d 0 R /MediaBox [0 0 %g %g] /Contents %d 0 R "
                        b"/Resources << /Font << /F1 %d 0 R /F2 %d 0 R >> >> >>" % (pages_id, w, h, c, font, font_b)))
    objs[catalog - 1] = b"<< /Type /Catalog /Pages %d 0 R >>" % pages_id
    objs[pages_id - 1] = (b"<< /Type /Pages /Kids [" + b" ".join(b"%d 0 R" % k for k in kids)
                          + b"] /Count %d >>" % len(kids))
    out = bytearray(b"%PDF-1.5\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for i, body in enumerate(objs, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    for o in offsets:
        out += b"%010d 00000 n \n" % o
    out += b"trailer\n<< /Size %d /Root %d 0 R /Info << /Title (Skyleaf test) >> >>\nstartxref\n%d\n%%%%EOF\n" % (
        len(objs) + 1, catalog, xref)
    return bytes(out)


def esc(s):
    return s.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")


def text_page(n, w=595.0, h=842.0, seed=0):
    ops = []
    ops.append(b"0.06 0.36 0.78 rg 56 %g 483 3 re f" % (h - 70))
    ops.append(b"BT /F2 20 Tf 0.1 0.11 0.13 rg 56 %g Td (%s) Tj ET" % (h - 100, esc("Chapter %d" % (n + 1)).encode()))
    y = h - 130
    k = seed + n * 7919
    while y > 120:
        line = []
        for _ in range(12):
            k = (k * 1103515245 + 12345) & 0x7FFFFFFF
            line.append(WORDS[k % len(WORDS)])
        ops.append(b"BT /F1 10.5 Tf 0.15 0.15 0.17 rg 56 %g Td (%s) Tj ET" % (y, esc(" ".join(line)).encode()))
        y -= 15
    # a figure: circles drawn with curves, and hairlines (0.25 pt) to judge sharpness
    cx, cy = w - 150, 90
    for r in (12, 24, 36):
        c = 0.5523 * r
        ops.append(b"0.8 0.18 0.35 RG 1 w %g %g m %g %g %g %g %g %g c %g %g %g %g %g %g c "
                   b"%g %g %g %g %g %g c %g %g %g %g %g %g c S" % (
                       cx + r, cy, cx + r, cy + c, cx + c, cy + r, cx, cy + r,
                       cx - c, cy + r, cx - r, cy + c, cx - r, cy,
                       cx - r, cy - c, cx - c, cy - r, cx, cy - r,
                       cx + c, cy - r, cx + r, cy - c, cx + r, cy))
    for i in range(20):
        ops.append(b"0 0 0 RG 0.25 w %g 60 m %g 110 l S" % (56 + i * 6, 56 + i * 6 + 30))
    ops.append(b"BT /F1 9 Tf 0.4 0.4 0.45 rg %g 40 Td (%d) Tj ET" % (w / 2 - 6, n + 1))
    return (w, h, b"\n".join(ops))


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else "."
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(out, "text.pdf"), "wb") as f:
        f.write(pdf([text_page(i) for i in range(300)]))
    sizes = [(595.0, 842.0), (842.0, 595.0), (612.0, 792.0)]
    with open(os.path.join(out, "mixed.pdf"), "wb") as f:
        f.write(pdf([text_page(i, *sizes[i % 3], seed=5) for i in range(40)]))
    print("ok")


if __name__ == "__main__":
    main()
