"""Draws every frame of the desktop cat into cat.txt (read by src/bots/sprite.rs).

    python make-cat.py [preview.png]     the preview needs Pillow

Letters are colours: o outline, f fur, s stripe/shade, w light fur, p points (ears, paws, tail tip),
n nose and inner ear, e eye, h highlight, k dark, l laptop, g glow, y sparkle, r heart, z sleep, b drop.
"""
import sys

W, H = 36, 34

def rows(t): return [r for r in t.strip("\n").split("\n")]

HEAD = rows("""
...o............o...
..opo..........opo..
..onpo........opno..
.opnnpo......opnnpo.
.opnnfoooooooofnnpo.
.offfffffssfffffffo.
offffsffssssffsffffo
offffffffssffffffffo
offffffffffffffffffo
offffffffffffffffffo
offffffffffffffffffo
offfffffwnnwfffffffo
ossffffwwwwwwffffsso
.osffffwwwwwwffffso.
..oosffffffffffsoo..
...oooooooooooooo...
""")
FLAP = rows("""
.oooo.
opnnfo
.opnff
..oofo
""")
BODY = rows("""
...offfffffffffo...
..offfffwwwfffffo..
..ofsffwwwwwffsfo..
.offfffwwwwwfffffo.
.ofsfffwwwwwfffsfo.
.offfffwwwwwfffffo.
.offofffwwwfffoffo.
.ofpoffofffoffopfo.
.oppppoooooooppppo.
..oooo.......oooo..
""")
LIE = rows("""
..........oooooooooooo....
.......ooofffffffffffoo...
......offfffsffsffsffffo..
.....ofsfffffsffsffsffffo.
.....offfffffffffffffffsfo
.....offffffffffffffffffso
.....offffffffffffffffffso
.....offffffffffffffffffo.
.....opppfffffffffpppfoo..
......oooooooooooooooo....
""")
HANG = rows("""
...offfffffffffo...
..offfffwwwfffffo..
..oppofwwwwwfoppo..
..oppofwwwwwfoppo..
...oofwwwwwwwfoo...
....offwwwwwffo....
....offwwwwwffo....
....offfffffffo....
....offfooofffo....
....offo...offo....
....oppo...oppo....
.....oo.....oo.....
""")
TAILS = {  # drawn from the right hip
 "rest": rows("""
......
......
......
..oo..
.oppo.
.offo.
.offo.
offo..
sfo...
oo....
"""),
 "up": rows("""
.oo...
oppo..
offo..
.offo.
.offo.
.osfo.
.offo.
offo..
sfo...
oo....
"""),
 "out": rows("""
......
......
......
......
...ooo
..offp
.offpo
offoo.
sfo...
oo....
"""),
}
LAPTOP = rows("""
.oooooooooooooo.
.olllllllllllgo.
.ollllllllllllo.
.olllllnnlllllo.
.olllllnnlllllo.
.ollllllllllllo.
oooooooooooooooo
""")
EYES = {  # the left eye; the right one is its mirror image, except when it looks aside
 "open":  ["kkk.", "khk.", "kkk.", "kek."],
 "left":  ["kkk.", "khk.", "kkk.", "kek."],
 "right": ["..kkk", "..khk", "..kkk", "..kek"],
 "up":    ["kek.", "khk.", "kkk."],
 "shut":  ["....", "kkk.", "...."],
 "happy": [".kk.", "k..k", "...."],
 "sleep": ["....", "k..k", ".kk."],
 "wide":  ["kkkk", "khkk", "kkkk", "keek"],
 "sad":   ["....", "kkk.", "khk.", "kek."],
}
HEART = ["r.r", "rrr", ".r."]
SPARK = [".y.", "yhy", ".y."]
BANG = ["rr", "rr", "rr", "..", "rr"]
Z1 = ["zz.", ".z.", ".zz"]
Z2 = ["zzzz", "..z.", ".z..", "zzzz"]
DROP = [".b", "bb", "bb"]

class Frame:
    def __init__(s): s.g = [["."] * W for _ in range(H)]
    def put(s, part, x, y):
        for j, r in enumerate(part):
            for i, c in enumerate(r):
                if c != "." and 0 <= x + i < W and 0 <= y + j < H: s.g[y + j][x + i] = c
        return s
    def text(s): return "\n".join("".join(r) for r in s.g)

def head(f, x, y, eyes, mouth=None, ears=None):
    f.put(HEAD, x, y)
    if ears == "down":
        for j in range(5):
            for i in range(20): f.g[y + j][x + i] = "."
        f.put([".....oooooooooo.....", "...oofffssssfffoo...", "..offffffssffffffo.."], x, y + 3)
        f.put(FLAP, x - 2, y + 4).put([r[::-1] for r in FLAP], x + 16, y + 4)
    other = EYES[eyes] if eyes in ("left", "right", "wide") else [r[::-1] for r in EYES[eyes]]
    f.put(EYES[eyes], x + 4, y + 7).put(other, x + 12, y + 7)
    if mouth == "open": f.put(["knnk", "knnk", ".kk."], x + 8, y + 12)
    elif mouth == "smile": f.put(["k..k", ".kk."], x + 8, y + 12)
    return f

def sit(eyes="open", tail="rest", dip=0, up=0, mouth="smile", ears=None, lean=0):
    f = Frame()
    f.put(BODY, 8, 24 - up).put(TAILS[tail], 24, 23 - up)
    return head(f, 7 + lean, 9 - up + dip, eyes, mouth, ears)

def lie(dip, z):
    f = Frame().put(LIE, 9, 24)
    head(f, 1, 17 + dip, "sleep", None)
    # the near paw tucks under the chin
    f.put(["oooooo"], 7, 33)
    if z == 1: f.put(Z1, 23, 17)
    if z == 2: f.put(Z1, 23, 18).put(Z2, 27, 11)
    if z == 3: f.put(Z2, 28, 9)
    return f

def work(l, r, eyes="open"):
    f = Frame().put(BODY, 8, 24).put(TAILS["rest"], 24, 23)
    head(f, 7, 8, eyes, None)
    f.put(LAPTOP, 9, 27)
    f.put(["oppo", "oppo", ".oo."], 10, 25 + l).put(["oppo", "oppo", ".oo."], 20, 25 + r)
    return f

def wash(paw):
    f = sit("shut", "rest", 1, mouth=None)
    return f.put([".oooo.", "oppppo", "oppppo", "offffo", ".offfo", ".offfo", ".offfo", ".offfo", "..ooo."], 8, 18 + paw)

def hang(lean, eyes="wide"):
    f = Frame().put(HANG, 8 + lean, 20).put(TAILS["rest"], 21 + lean, 19)
    return head(f, 7, 6, eyes, None)

def wave(y):
    f = sit("open", "rest")
    f.put(["...oo..", "..oppo.", "..oppo.", "..offo.", ".offo..", "offfo..", "fffo...", "ffo...."], 22, 17 + y)
    return f.put(BANG, 30, 7 + (y > 0))

A = {}  # name -> [(milliseconds, frame)]
A["sleep"] = [(900, lie(0, 0)), (900, lie(1, 1)), (900, lie(1, 2)), (900, lie(0, 3))]
A["idle"] = [(1400, sit()), (260, sit(tail="out")), (900, sit(tail="rest", dip=1)), (120, sit("shut", dip=1)),
             (900, sit()), (260, sit(tail="up")), (420, sit(tail="out")), (1200, sit()), (120, sit("shut"))]
A["watch"] = [(1100, sit("left", "rest")), (120, sit("shut")), (1100, sit("right", "up")), (300, sit("right", "out", 1)),
              (900, sit("up", "up", 1)), (300, sit("open", "out"))]
A["work"] = [(140, work(0, 1)), (140, work(1, 0)), (140, work(0, 1)), (140, work(1, 1)), (140, work(1, 0)),
             (140, work(0, 1, "shut")), (260, work(1, 1, "left"))]
A["ask"] = [(220, wave(0)), (220, wave(2)), (220, wave(0)), (900, wave(2))]
def spark(f, n):
    pts = [[(2, 6), (31, 12)], [(4, 2), (30, 4)], [(1, 14), (32, 8)]][n]
    for x, y in pts: f.put(SPARK, x, y)
    return f
A["done"] = [(130, spark(sit("happy", "up", 1), 0)), (110, spark(sit("happy", "up", up=3), 1)), (130, spark(sit("happy", "out", up=5), 2)),
             (110, spark(sit("happy", "up", up=3), 0)), (130, spark(sit("happy", "up", 1), 1)), (700, spark(sit("happy", "up"), 2))]
A["sad"] = [(900, sit("sad", "rest", 1, mouth=None, ears="down").put(DROP, 30, 12)), (900, sit("sad", "rest", 2, mouth=None, ears="down").put(DROP, 30, 15)),
            (160, sit("shut", "rest", 2, mouth=None, ears="down"))]
A["drag"] = [(180, hang(-1)), (180, hang(0)), (180, hang(1)), (180, hang(0))]
A["pet"] = [(240, sit("happy", "up", 1).put(HEART, 3, 5)), (240, sit("happy", "out", 0).put(HEART, 2, 3).put(HEART, 30, 8)),
            (240, sit("happy", "up", 1).put(HEART, 30, 5)), (240, sit("happy", "rest", 0).put(HEART, 31, 3).put(HEART, 3, 8))]
A["yawn"] = [(200, sit("shut", "rest")), (900, sit("shut", "up", 0, mouth="open")), (300, sit("shut", "out", 1)), (200, sit())]
A["wash"] = [(200, wash(0)), (200, wash(-2)), (200, wash(0)), (200, wash(-2)), (200, wash(0)), (260, sit("shut"))]

with open("cat.txt", "w", newline="\n") as out:
    out.write(f"{W} {H}\n")
    for name, frames in A.items():
        for ms, f in frames: out.write(f"@{name} {ms}\n{f.text()}\n")

if len(sys.argv) > 1:
    from PIL import Image
    COATS = {
     "mu":     dict(o="#2a2430", f="#f4f1ea", s="#d9d3c8", w="#ffffff", p="#e9e3d8", n="#ff6f8a", e="#ff4d6d"),
     "ginger": dict(o="#3a1f18", f="#f2a154", s="#d97a2f", w="#fff1dc", p="#f2a154", n="#ff8f8f", e="#58b368"),
     "smoke":  dict(o="#1d2230", f="#8f9bb0", s="#66718a", w="#dfe5ee", p="#8f9bb0", n="#ff9aa9", e="#ffd166"),
     "tux":    dict(o="#0d0d13", f="#3a3a48", s="#2d2d39", w="#ffffff", p="#ffffff", n="#ff8fa3", e="#7ee081"),
     "siam":   dict(o="#2b1d1a", f="#f3e3c8", s="#dfc7a2", w="#fff7e8", p="#6b4a3c", n="#e79a94", e="#5aa9ff"),
    }
    MORE = dict(h="#ffffff", k="#1b1620", l="#565869", g="#7ee081", y="#ffd166", r="#ff4d6d", z="#9fb4ff", b="#6cc5ff")
    S = 4; n = max(len(v) for v in A.values()); names = list(A)
    im = Image.new("RGB", (n * W * S, (len(names) + 1) * H * S), "#26262c")
    px = im.load()
    def draw(f, coat, cx, cy):
        pal = {**MORE, **COATS[coat]}
        for y in range(H):
            for x in range(W):
                c = f.g[y][x]
                if c != ".":
                    rgb = tuple(int(pal[c][i:i+2], 16) for i in (1, 3, 5))
                    for a in range(S):
                        for b in range(S): px[cx * W * S + x * S + a, cy * H * S + y * S + b] = rgb
    for j, name in enumerate(names):
        for i, (_, f) in enumerate(A[name]): draw(f, "mu", i, j)
    for i, c in enumerate(COATS): draw(A["idle"][0][1], c, i, len(names))
    im.save(sys.argv[1])
    pick = [("sleep", 2), ("idle", 0), ("watch", 0), ("watch", 4), ("work", 0), ("ask", 0), ("done", 2), ("sad", 0), ("drag", 0), ("pet", 1), ("wash", 1), ("yawn", 1)]
    big = Image.new("RGB", (6 * W * 8, 2 * H * 8), "#e9e9ee"); q = big.load()
    for i, (name, k) in enumerate(pick):
        pal = {**MORE, **COATS["mu"]}
        for y in range(H * 8):
            for x in range(W * 8):
                c = A[name][k][1].g[y // 8][x // 8]
                if c != ".": q[i % 6 * W * 8 + x, i // 6 * H * 8 + y] = tuple(int(pal[c][z:z+2], 16) for z in (1, 3, 5))
    big.save(sys.argv[1].replace(".png", "-big.png"))
