"""Draws neko.ico, the head of the ivory cat in cat.txt, for the bots' program. Needs Pillow."""
import io, os, struct
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
LINES = open(os.path.join(HERE, "cat.txt"), encoding="utf-8").read().split("\n")
W = int(LINES[0].split(" ")[0])
FRAME = LINES[LINES.index(next(l for l in LINES if l.startswith("@idle "))) + 1:]
# The same part of the frame as `Sprites::face`, and the colours of its first coat.
HEAD = [list(FRAME[y][7:27]) for y in range(9, 25)]
HEAD[14][18:] = ".."; HEAD[15][17:] = "..."
COLOURS = dict(zip("ofswpnehk", ("2a2430", "f4f1ea", "d9d3c8", "ffffff", "e9e3d8", "ff6f8a", "ff4d6d", "ffffff", "1b1620")))

head = Image.new("RGBA", (20, 16))
for y, row in enumerate(HEAD):
    for x, c in enumerate(row):
        if c != ".":
            head.putpixel((x, y), tuple(bytes.fromhex(COLOURS[c])) + (255,))

def icon(size):
    k = size // 20
    if k * 20 >= size * 0.8:  # whole pixels fit well
        pic = head.resize((20 * k, 16 * k), Image.NEAREST)
    else:
        pic = head.resize((2000, 1600), Image.NEAREST).resize((size, round(size * 0.8)), Image.BOX)
    out = Image.new("RGBA", (size, size))
    out.paste(pic, ((size - pic.width) // 2, (size - pic.height) // 2))
    return out

SIZES = (16, 20, 24, 32, 40, 48, 64, 128, 256)
pngs = []
for s in SIZES:
    b = io.BytesIO(); icon(s).save(b, "PNG", optimize=True); pngs.append(b.getvalue())
at, table = 6 + 16 * len(SIZES), b""
for s, p in zip(SIZES, pngs):
    table += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(p), at); at += len(p)
open(os.path.join(HERE, "neko.ico"), "wb").write(struct.pack("<HHH", 0, 1, len(SIZES)) + table + b"".join(pngs))
