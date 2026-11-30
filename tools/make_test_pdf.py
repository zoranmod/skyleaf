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


PAD = bytes.fromhex("28BF4E5E4E758A4164004E56FFFA01082E2E00B6D0683E802F0CA9FE6453697A")


def rc4(key, data):
    s = list(range(256))
    j = 0
    for i in range(256):
        j = (j + s[i] + key[i % len(key)]) % 256
        s[i], s[j] = s[j], s[i]
    out = bytearray()
    i = j = 0
    for byte in data:
        i = (i + 1) % 256
        j = (j + s[i]) % 256
        s[i], s[j] = s[j], s[i]
        out.append(byte ^ s[(s[i] + s[j]) % 256])
    return bytes(out)


def locked_pdf(password=b"skyleaf"):
    """A one-page PDF protected with `password` (the standard 40-bit RC4 handler, R2)."""
    import hashlib
    pad = (password + PAD)[:32]
    owner = rc4(hashlib.md5(pad).digest()[:5], pad)
    p = (-4).to_bytes(4, "little", signed=True)
    file_id = hashlib.md5(b"skyleaf-locked").digest()
    key = hashlib.md5(pad + owner + p + file_id).digest()[:5]
    user = rc4(key, PAD)
    content = b"BT /F1 24 Tf 72 700 Td (Unlocked: Skyleaf) Tj ET"
    obj_key = hashlib.md5(key + (4).to_bytes(3, "little") + (0).to_bytes(2, "little")).digest()[:10]
    data = rc4(obj_key, content)
    objs = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
        b"<< /Length %d >>\nstream\n" % len(data) + data + b"\nendstream",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        b"<< /Filter /Standard /V 1 /R 2 /O <" + owner.hex().encode() + b"> /U <" + user.hex().encode() + b"> /P -4 >>",
    ]
    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for i, body in enumerate(objs, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    for o in offsets:
        out += b"%010d 00000 n \n" % o
    fid = file_id.hex().encode()
    out += b"trailer\n<< /Size %d /Root 1 0 R /Encrypt 6 0 R /ID [<%s> <%s>] >>\nstartxref\n%d\n%%%%EOF\n" % (
        len(objs) + 1, fid, fid, xref)
    return bytes(out)


def links_pdf():
    """Three pages; page 1 has a link to page 3 and a web address (an annotation and plain text)."""
    objs = []

    def add(body):
        objs.append(body)
        return len(objs)

    catalog = add(None)
    pages_id = add(None)
    font = add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    page_ids = [len(objs) + 1 + i * 2 for i in range(3)]  # each page is followed by its contents
    for n in range(3):
        if n == 0:
            text = (b"BT /F1 20 Tf 72 760 Td (Contents) Tj ET "
                    b"BT /F1 14 Tf 72 720 Td (Chapter three ... page 3) Tj ET "
                    b"BT /F1 12 Tf 72 680 Td (Web: https://example.com/skyleaf) Tj ET")
            annots = (b" /Annots [<< /Type /Annot /Subtype /Link /Rect [70 714 300 734] /Border [0 0 0] "
                      b"/Dest [%d 0 R /XYZ 0 842 0] >>]" % page_ids[2])
        else:
            text = b"BT /F1 20 Tf 72 760 Td (Page %d) Tj ET" % (n + 1)
            annots = b""
        add(b"<< /Type /Page /Parent %d 0 R /MediaBox [0 0 595 842] /Contents %d 0 R "
            b"/Resources << /Font << /F1 %d 0 R >> >>%s >>" % (pages_id, len(objs) + 2, font, annots))
        add(b"<< /Length %d >>\nstream\n" % len(text) + text + b"\nendstream")
    # an outline ("Contents"): Contents -> page 1, Chapter three -> page 3 (with a sub-entry)
    root = len(objs) + 1
    a, b, c = root + 1, root + 2, root + 3
    add(b"<< /Type /Outlines /First %d 0 R /Last %d 0 R /Count 3 >>" % (a, b))
    add(b"<< /Title (Contents) /Parent %d 0 R /Next %d 0 R /Dest [%d 0 R /XYZ 0 842 0] >>" % (root, b, page_ids[0]))
    add(b"<< /Title (Chapter three) /Parent %d 0 R /Prev %d 0 R /First %d 0 R /Last %d 0 R /Count 1 "
        b"/Dest [%d 0 R /XYZ 0 842 0] >>" % (root, a, c, c, page_ids[2]))
    add(b"<< /Title (Section 3.1) /Parent %d 0 R /Dest [%d 0 R /XYZ 0 421 0] >>" % (b, page_ids[2]))
    objs[catalog - 1] = b"<< /Type /Catalog /Pages %d 0 R /Outlines %d 0 R >>" % (pages_id, root)
    objs[pages_id - 1] = b"<< /Type /Pages /Kids [" + b" ".join(b"%d 0 R" % k for k in page_ids) + b"] /Count 3 >>"
    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for i, body in enumerate(objs, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    for o in offsets:
        out += b"%010d 00000 n \n" % o
    out += b"trailer\n<< /Size %d /Root %d 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, catalog, xref)
    return bytes(out)


def form_pdf():
    """One page with a form: a name field, a multi-line note, a check box and a choice."""
    objs = []

    def add(body):
        objs.append(body)
        return len(objs)

    def stream(data, extra=b""):
        return b"<< /Length %d%s >>\nstream\n" % (len(data), extra) + data + b"\nendstream"

    catalog = add(None)
    pages_id = add(None)
    font = add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    page = add(None)
    text = (b"BT /F1 20 Tf 72 760 Td (Application) Tj ET "
            b"BT /F1 12 Tf 72 712 Td (Name) Tj ET "
            b"BT /F1 12 Tf 72 652 Td (Note) Tj ET "
            b"BT /F1 12 Tf 100 556 Td (I agree) Tj ET "
            b"BT /F1 12 Tf 72 512 Td (City) Tj ET")
    contents = add(stream(text))
    on = add(stream(b"0 0 0 rg 3 7 m 7 3 l 13 12 l 12 13 l 7 5 l 4 8 l f", b" /BBox [0 0 18 18]"))
    off = add(stream(b"", b" /BBox [0 0 18 18]"))
    da = b"/DA (/Helv 12 Tf 0 g)"
    name = add(b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /Rect [140 704 420 724] /F 4 /P %d 0 R %s "
               b"/MK << /BC [0.5 0.5 0.5] >> >>" % (page, da))
    note = add(b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (note) /Ff 4096 /Rect [140 600 420 664] /F 4 /P %d 0 R %s "
               b"/MK << /BC [0.5 0.5 0.5] >> >>" % (page, da))
    agree = add(b"<< /Type /Annot /Subtype /Widget /FT /Btn /T (agree) /V /Off /AS /Off /Rect [72 552 90 570] /F 4 "
                b"/P %d 0 R /MK << /BC [0.5 0.5 0.5] /CA (4) >> /AP << /N << /Yes %d 0 R /Off %d 0 R >> >> >>"
                % (page, on, off))
    city = add(b"<< /Type /Annot /Subtype /Widget /FT /Ch /Ff 131072 /T (city) "
               b"/Opt [(Sarajevo) (Mostar) (Tuzla) (Zenica)] /V (Sarajevo) /Rect [140 504 320 524] /F 4 "
               b"/P %d 0 R %s /MK << /BC [0.5 0.5 0.5] >> >>" % (page, da))
    # shown on screen but not printed (no Print flag): it must not reach paper
    screen = add(b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (screen) /V (Screen only) /Rect [140 440 420 460] "
                 b"/F 0 /P %d 0 R %s /MK << /BC [0.5 0.5 0.5] >> >>" % (page, da))
    fields = [name, note, agree, city, screen]
    refs = b" ".join(b"%d 0 R" % f for f in fields)
    objs[page - 1] = (b"<< /Type /Page /Parent %d 0 R /MediaBox [0 0 595 842] /Contents %d 0 R "
                      b"/Resources << /Font << /F1 %d 0 R >> >> /Annots [%s] >>" % (pages_id, contents, font, refs))
    helv = add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>")
    objs[catalog - 1] = (b"<< /Type /Catalog /Pages %d 0 R /AcroForm << /Fields [%s] /NeedAppearances true "
                         b"/DR << /Font << /Helv %d 0 R >> >> /DA (/Helv 12 Tf 0 g) >> >>" % (pages_id, refs, helv))
    objs[pages_id - 1] = b"<< /Type /Pages /Kids [%d 0 R] /Count 1 >>" % page
    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for i, body in enumerate(objs, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    for o in offsets:
        out += b"%010d 00000 n \n" % o
    out += b"trailer\n<< /Size %d /Root %d 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, catalog, xref)
    return bytes(out)


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else "."
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(out, "links.pdf"), "wb") as f:
        f.write(links_pdf())
    with open(os.path.join(out, "text.pdf"), "wb") as f:
        f.write(pdf([text_page(i) for i in range(300)]))
    sizes = [(595.0, 842.0), (842.0, 595.0), (612.0, 792.0)]
    with open(os.path.join(out, "mixed.pdf"), "wb") as f:
        f.write(pdf([text_page(i, *sizes[i % 3], seed=5) for i in range(40)]))
    with open(os.path.join(out, "form.pdf"), "wb") as f:
        f.write(form_pdf())
    with open(os.path.join(out, "locked.pdf"), "wb") as f:  # password: skyleaf
        f.write(locked_pdf())
    print("ok")


if __name__ == "__main__":
    main()
