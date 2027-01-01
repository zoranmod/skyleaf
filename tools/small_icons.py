"""Draws the 16, 20 and 24 px frames of resources/skyleaf.ico: two plain greens and a clear cut,
without the veins, which only blur at that size. The larger frames stay as they are.

    python tools/small_icons.py        (needs Pillow)
"""
from pathlib import Path
import re

from PIL import Image, ImageChops, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
ICO = ROOT / "resources/skyleaf.ico"
OVER = 24  # drawn this much larger, then reduced


def outline(path_id):
    """The points of a path (absolute M, C, L, Z) in design/logos/skyleaf.svg."""
    svg = (ROOT / "design/logos/skyleaf.svg").read_text(encoding="utf-8")
    d = re.search(rf'<path id="{path_id}" d="([^"]+)"', svg).group(1)
    points = []
    for op, args in re.findall(r"([MCLZ])([^MCLZ]*)", d):
        n = [float(v) for v in re.findall(r"-?[\d.]+", args)]
        pairs = list(zip(n[::2], n[1::2]))
        if op in "ML":
            points += pairs
        elif op == "C":
            for i in range(0, len(pairs), 3):
                a, (b, c, e) = points[-1], pairs[i:i + 3]
                for k in range(1, 25):
                    t = k / 24
                    w = ((1 - t) ** 3, 3 * t * (1 - t) ** 2, 3 * t * t * (1 - t), t ** 3)
                    points.append(tuple(sum(f * p[j] for f, p in zip(w, (a, b, c, e))) for j in (0, 1)))
    return points


def frame(size):
    side = size * OVER
    leaf, fold = outline("leaf"), outline("fold")
    left, top = min(x for x, _ in leaf), min(y for _, y in leaf)
    span = max(max(x for x, _ in leaf) - left, max(y for _, y in leaf) - top)
    k = (side - OVER) / span

    def mask(points):
        m = Image.new("L", (side, side))
        ImageDraw.Draw(m).polygon([((x - left) * k + OVER / 2, (y - top) * k + OVER / 2) for x, y in points], fill=255)
        return m

    whole, lower = mask(leaf), mask(fold)
    cut = lower.filter(ImageFilter.MaxFilter(int(OVER * 1.5) | 1))  # a cut of about a pixel and a half
    upper = ImageChops.subtract(whole, cut)

    def shade(a, b):
        ramp = Image.linear_gradient("L").resize((side, side))
        return Image.merge("RGB", [ramp.point([round(p + (q - p) * i / 255) for i in range(256)]) for p, q in zip(a, b)])

    big = Image.new("RGBA", (side, side))
    big.paste(shade((176, 236, 92), (62, 190, 98)), mask=upper)
    big.paste(shade((8, 122, 74), (74, 186, 72)), mask=lower)
    return big.resize((size, size), Image.Resampling.BOX)


if __name__ == "__main__":
    icon = Image.open(ICO)
    sizes = sorted(icon.info["sizes"])
    frames = {}
    for s in sizes:
        icon.size = s
        frames[s] = icon.convert("RGBA").copy()
    for s in (16, 20, 24):
        frames[s, s] = frame(s)
    largest = frames[sizes[-1]]
    largest.save(ICO, sizes=sizes, append_images=[f for s, f in frames.items() if s != sizes[-1]])
    print("wrote", ICO, sizes)
