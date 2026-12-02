#!/usr/bin/env python3
"""Build the kifune brand art from pixel sources.

The script writes the mark, the animated banner (SVG and GIF) and the social
card SVG. One timeline drives both banner formats, so the SVG keyframes and
the GIF frames show the same story. It needs Python 3.9 or later and Pillow. The asset script needs 3.11 for kiconmaker.

Usage: build.py OUT_DIR [--freeze SECONDS]
"""
from __future__ import annotations

import argparse
import math
import os
from fractions import Fraction as F

from PIL import Image

Pixels = dict  # maps (x, y) to a "#rrggbb" colour
Track = list  # list of (time, value, steps) keys

HERE = os.path.dirname(os.path.abspath(__file__))

# Palette. The boat colours come from the mark. The sky and sea are a dusk
# scene, so the banner reads on the GitHub light and dark themes alike.
PAL = {
    "O": "#3d2412", "L": "#d39a5e", "D": "#a3683a", "d": "#7a4a24",
    "B": "#8a5530", "S": "#f4e8cc", "s": "#d8c39a", "M": "#5b371b",
    "k0": "#121c33", "k1": "#18294a", "k2": "#213a63", "k3": "#2c5079",
    "w0": "#1b4965", "w1": "#133b55", "wc": "#5fa8c4", "wf": "#cfe8ef",
    "st": "#cfe3ea", "cO": "#2b5566", "cC": "#e3f1f5", "cc": "#b4d3de",
    "cG": "#1e6f7f", "cP": "#f2b84b", "cX": "#ffffff",
}

LOOP = F(8)          # seconds for one loop of the banner
W, H = 320, 80       # banner logical pixels
SCALE = 4            # banner output is 1280x320
SEA_Y = 56           # top row of the sea
FPS_DELAY = F(1, 20)  # GIF frame time: 50 ms
# A viewer that does not run CSS animation shows the scene at this time.
POSTER = F(16, 5)

# Pixel font: 5 wide, 9 tall, baseline on row 6. Rows 7 and 8 hold descenders.
FONT = {
    "a": [".....", ".....", ".###.", "....#", ".####", "#...#", ".####"],
    "b": ["#....", "#....", "####.", "#...#", "#...#", "#...#", "####."],
    "d": ["....#", "....#", ".####", "#...#", "#...#", "#...#", ".####"],
    "e": [".....", ".....", ".###.", "#...#", "#####", "#....", ".###."],
    "f": ["..##.", ".#...", "####.", ".#...", ".#...", ".#...", ".#..."],
    "h": ["#....", "#....", "####.", "#...#", "#...#", "#...#", "#...#"],
    "i": ["..#..", ".....", ".##..", "..#..", "..#..", "..#..", ".###."],
    "j": ["...#.", ".....", "..##.", "...#.", "...#.", "...#.", "...#.", "#..#.", ".##.."],
    "k": ["#....", "#....", "#..#.", "#.#..", "##...", "#.#..", "#..#."],
    "l": [".##..", "..#..", "..#..", "..#..", "..#..", "..#..", ".###."],
    "n": [".....", ".....", "####.", "#...#", "#...#", "#...#", "#...#"],
    "o": [".....", ".....", ".###.", "#...#", "#...#", "#...#", ".###."],
    "r": [".....", ".....", "#.##.", "##..#", "#....", "#....", "#...."],
    "s": [".....", ".....", ".###.", "#....", ".###.", "....#", ".###."],
    "t": [".#...", ".#...", "####.", ".#...", ".#...", ".#..#", "..##."],
    "u": [".....", ".....", "#...#", "#...#", "#...#", "#..##", ".##.#"],
    "v": [".....", ".....", "#...#", "#...#", "#...#", ".#.#.", "..#.."],
    "w": [".....", ".....", "#...#", "#...#", "#.#.#", "#.#.#", ".#.#."],
    "x": [".....", ".....", "#...#", ".#.#.", "..#..", ".#.#.", "#...#"],
    "y": [".....", ".....", "#...#", "#...#", "#...#", "#...#", ".####", "....#", ".###."],
    ".": [".....", ".....", ".....", ".....", ".....", ".##..", ".##.."],
    ",": [".....", ".....", ".....", ".....", ".....", ".##..", ".##..", "..#..", ".#..."],
    "~": [".....", ".....", ".....", ".##.#", "#..#.", ".....", "....."],
    "2": [".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"],
    "0": [".###.", "#...#", "#..##", "#.#.#", "##..#", "#...#", ".###."],
    "4": ["...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#."],
    " ": ["....."],
}


def text_pixels(text: str, color: str) -> Pixels:
    """Return a sparse sprite {(x, y): colour} for one line of text."""
    px = {}
    for i, ch in enumerate(text):
        for y, row in enumerate(FONT[ch]):
            for x, c in enumerate(row):
                if c == "#":
                    px[(i * 6 + x, y)] = color
    return px


def load_boat() -> Pixels:
    rows = [r for r in open(os.path.join(HERE, "boat.txt"), encoding="utf-8").read().split("\n") if r]
    px = {}
    for y, row in enumerate(rows):
        for x, c in enumerate(row):
            if c in PAL:
                px[(x, y)] = PAL[c]
    return px


BAYER = [[0, 2], [3, 1]]


def make_cloud() -> tuple[Pixels, set[tuple[int, int]]]:
    """The sandbox cloud: a pixel cloud with a terminal prompt and a progress track."""
    blobs = [(12, 12, 7.5), (22, 9, 8.5), (32, 12, 7.5)]

    def inside(x, y):
        cx, cy = x + 0.5, y + 0.5
        if 5 <= cx <= 39 and 12 <= cy <= 18:
            return True
        return any((cx - bx) ** 2 + (cy - by) ** 2 <= r * r for bx, by, r in blobs)

    body = {(x, y) for x in range(44) for y in range(19) if inside(x, y)}
    px = {}
    for (x, y) in body:
        edge = any((x + dx, y + dy) not in body for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)))
        px[(x, y)] = PAL["cO"] if edge else (PAL["cc"] if y >= 16 else PAL["cC"])
    for (x, y) in ((15, 7), (16, 8), (17, 9), (16, 10), (15, 11)):
        px[(x, y)] = PAL["cG"]
    for x in range(19, 25):
        px[(x, 11)] = PAL["cG"]
    for x in range(13, 31):
        px[(x, 14)] = PAL["cc"]
    return px, body


def make_sea() -> Pixels:
    """Sea strip, 16 px wider than the banner so it can scroll one tile."""
    crest = "..##.......###.."
    glint1 = "......#........."
    glint2 = "..........#....."
    px = {}
    for y in range(SEA_Y, H):
        for x in range(W + 16):
            c = PAL["w0"] if y < 64 else PAL["w1"]
            t = x % 16
            if y == SEA_Y and crest[t] == "#":
                c = PAL["wc"]
            elif y == SEA_Y + 1 and crest[(t + 1) % 16] == "#":
                c = PAL["wf"] if crest[t] == "#" else c
            elif y in (60, 68, 75) and (glint1 if y != 68 else glint2)[(t + y) % 16] == "#":
                c = PAL["wc"]
            px[(x, y)] = c
    return px


def make_sky(width: int, height: int, tops: tuple[int, ...] = (0, 18, 34, 46)) -> Pixels:
    bands = list(zip(tops, ("k0", "k1", "k2", "k3")))
    px = {}
    for y in range(height):
        name = [n for top, n in bands if y >= top][-1]
        c = PAL[name]
        for top, n in bands[1:]:
            prev = bands[[b[1] for b in bands].index(n) - 1][1]
            if y == top - 1:
                c = None
                for x in range(width):
                    px[(x, y)] = PAL[n] if (x + y) % 2 == 0 else PAL[prev]
        if c is not None:
            for x in range(width):
                px[(x, y)] = c
    for (x, y) in ((22, 6), (61, 14), (97, 4), (203, 9), (241, 17), (283, 5), (304, 22), (44, 27), (268, 30)):
        if x < width and y < height:
            px[(x, y)] = PAL["st"]
    return px


# Timeline. A track is a list of (time, value, steps). steps is the number of
# equal jumps to the next key. 0 holds the value until the next key.
BOAT_X = [(F(0), -34, 173), (F(12, 5), 139, 0), (F(5), 139, 183), (LOOP, 322, 0)]
BOAT_Y = 28
MAST_X = 139 + 15
CLOUD_X, CLOUD_Y = MAST_X - 22, 3


def window(on: F, off: F) -> Track:
    return [(F(0), 0, 0), (on, 1, 0), (off, 0, 0), (LOOP, 0, 0)]


def track_value(track: Track, t: F, period: F) -> F:
    t = t % period
    for i in range(len(track) - 1):
        t0, v0, n = track[i]
        t1, v1, _ = track[i + 1]
        if t0 <= t < t1:
            if n == 0:
                return v0
            step = math.floor((t - t0) / (t1 - t0) * n)
            return v0 + F(step * (v1 - v0), n)
    return track[-1][1]


def engraved_coast() -> Pixels:
    """Copper moon, terraced headlands and fine parallel wave cuts."""
    px = make_sky(W, SEA_Y)
    for x in range(W):
        coast = min(1, abs(x - 151) / 150) ** 1.8
        for y in range(H):
            r = math.hypot(x - 222, y - 27)
            if r < 17:
                px[x, y] = "#ebbc80" if y % 4 else "#d8a773"
            elif 19.8 < r < 20.6:
                px[x, y] = "#ab8a69"
            if y < SEA_Y:
                for k, color in enumerate(("#52616b", "#354e57", "#203c46")):
                    ridge = 56 - coast * (29 - 5*k + 8*math.sin(x*.055+k) + 3*math.sin(x*.21+k))
                    if y >= ridge:
                        px[x, y] = "#92a09a" if y-ridge < .7 and k == 0 else color
            else:
                depth = (y - SEA_Y) / (H - SEA_Y)
                wave = math.sin(x*.09 + y*.6) + .5*math.sin(x*.19 - y*.72)
                cut = (y + (1 + 3*depth)*wave) % (2 + depth*4)
                reflected = abs(x - 222 + 9*wave) < 6 + depth*28
                px[x, y] = ("#e1b57e" if reflected else "#67948f") if cut < .7 else (
                    "#315b62" if wave > .25 else "#183a46")
    return px


def build_layers() -> list[dict]:
    """Return the ordered scene layers. Each layer holds pixels and animations."""
    boat = load_boat()
    cloud, body = make_cloud()
    layers = [{"id": "sky", "px": engraved_coast(), "anims": []}]

    # Cloud appears in four dither steps, then dissolves in the same order.
    for k in range(4):
        part = {p: c for p, c in cloud.items() if BAYER[p[1] % 2][p[0] % 2] == k}
        on = F(4, 5) + F(3, 20) * k
        off = F(5) + F(3, 20) * k
        layers.append({"id": f"c{k}", "px": part, "at": (CLOUD_X, CLOUD_Y),
                       "anims": [("o", LOOP, window(on, off))]})
    # Progress track fills in eight segments while the job runs.
    for j in range(8):
        seg = {(13 + 2 * j + i, 14): PAL["cP"] for i in range(2) if 13 + 2 * j + i < 31}
        layers.append({"id": f"p{j}", "px": seg, "at": (CLOUD_X, CLOUD_Y),
                       "anims": [("o", LOOP, window(F(27, 10) + F(1, 4) * j, F(5)))]})
    # Work flash over the cloud body.
    flash = {p: PAL["cX"] for p in body}
    layers.append({"id": "fl", "px": flash, "at": (CLOUD_X, CLOUD_Y),
                   "anims": [("o", LOOP, [(F(0), 0, 0), (F(37, 10), 1, 0), (F(19, 5), 0, 0),
                                          (F(23, 5), 1, 0), (F(19, 4), 0, 0), (LOOP, 0, 0)])]})
    # Label: the link time.
    label = text_pixels("~20 s", PAL["S"])
    layers.append({"id": "lb", "px": label, "at": (CLOUD_X + 47, CLOUD_Y + 5),
                   "anims": [("o", LOOP, window(F(27, 10), F(5)))]})
    # Tether from the cloud down to the mast top, in three segments.
    top = CLOUD_Y + 18
    for i in range(3):
        seg = {(MAST_X, top + 3 * i + r): PAL["st"] for r in range(3) if r != 2}
        layers.append({"id": f"t{i}", "px": seg,
                       "anims": [("o", LOOP, window(F(12, 5) + F(1, 10) * i, F(49, 10) - F(1, 10) * i))]})
    # Spark: one bright pixel that runs down the tether on a 0.5 s loop.
    layers.append({"id": "sp", "px": {(MAST_X, top): PAL["cP"]},
                   "anims": [("o", LOOP, window(F(27, 10), F(47, 10))),
                             ("y", F(1, 2), [(F(0), 0, 9), (F(1, 2), 9, 0)])]})
    layers.append({"id": "bt", "px": boat, "at": (0, BOAT_Y),
                   "anims": [("x", LOOP, BOAT_X), ("y", F(1), [(F(0), 0, 0), (F(1, 2), 1, 0), (F(1), 1, 0)])]})
    # A short wake follows the wooden hull as it crosses the etched water.
    wake = {(x, 57 + row): "#b4c8b6" for row in range(3) for x in range(-7, 25)
            if (x + row * 5) % 13 < 5 - row}
    layers.append({"id": "wake", "px": wake, "anims": [("x", LOOP, BOAT_X)]})
    return layers


# ---------- SVG ----------

def pixels_to_paths(px: Pixels, ox: int = 0, oy: int = 0) -> str:
    by_color = {}
    for (x, y), c in px.items():
        by_color.setdefault(c, set()).add((x, y))
    out = []
    for c in sorted(by_color):
        pts = by_color[c]
        d = []
        for y in sorted({p[1] for p in pts}):
            xs = sorted(p[0] for p in pts if p[1] == y)
            i = 0
            while i < len(xs):
                j = i
                while j + 1 < len(xs) and xs[j + 1] == xs[j] + 1:
                    j += 1
                d.append(f"M{xs[i] + ox} {y + oy}h{j - i + 1}v1h-{j - i + 1}z")
                i = j + 1
        out.append(f'<path fill="{c}" d="{"".join(d)}"/>')
    return "".join(out)


def pct(t: F, period: F) -> str:
    v = float(t / period * 100)
    return f"{v:.4f}".rstrip("0").rstrip(".") + "%"


def keyframes(name: str, prop: str, period: F, track: Track) -> str:
    rules = []
    for t, v, n in track:
        if prop == "o":
            val = f"opacity:{int(v)}"
        else:
            axis = "X" if prop == "x" else "Y"
            val = f"transform:translate{axis}({float(v):g}px)"
        tf = f"steps({n})" if n else "step-end"
        rules.append(f"{pct(t, period)}{{{val};animation-timing-function:{tf}}}")
    return f"@keyframes {name}{{{''.join(rules)}}}"


def build_svg(layers: list[dict], freeze: F | None = None) -> str:
    css, body = [], []
    for layer in layers:
        ox, oy = layer.get("at", (0, 0))
        inner = pixels_to_paths(layer["px"], ox, oy)
        for idx, (prop, period, track) in enumerate(reversed(layer["anims"])):
            name = f"{layer['id']}{prop}{idx}"
            css.append(keyframes(name, prop, period, track))
            delay = f"-{float(freeze % period):g}s" if freeze is not None else "0s"
            state = "paused" if freeze is not None else "running"
            css.append(f".{name}{{animation:{name} {float(period):g}s {delay} infinite {state}}}")
            still = track_value(track, POSTER, period)
            if prop == "o":
                attr = f'opacity="{int(still)}"'
            else:
                axis = (f"{float(still):g} 0" if prop == "x" else f"0 {float(still):g}")
                attr = f'transform="translate({axis})"'
            inner = f'<g class="{name}" {attr}>{inner}</g>'
        body.append(inner)
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 80" width="1280" height="320" '
            'shape-rendering="crispEdges" role="img" aria-label="A wooden boat links to a sandbox cloud, '
            'runs one job, and the cloud dissolves.">'
            f"<style>{''.join(css)}@media(prefers-reduced-motion:reduce){{g[class]{{animation:none}}}}</style>{''.join(body)}</svg>\n")


# ---------- GIF ----------

def build_frames(layers: list[dict]) -> list[Image.Image]:
    colors = sorted({c for layer in layers for c in layer["px"].values()})
    index = {c: i for i, c in enumerate(colors)}
    flat = []
    for c in colors:
        flat += [int(c[1:3], 16), int(c[3:5], 16), int(c[5:7], 16)]
    flat += [0] * (768 - len(flat))
    frames = []
    n = int(LOOP / FPS_DELAY)
    for f in range(n):
        t = FPS_DELAY * f
        canvas = bytearray(W * H)
        for layer in layers:
            dx, dy, vis = 0, 0, 1
            for prop, period, track in layer["anims"]:
                v = track_value(track, t, period)
                if prop == "o":
                    vis = v
                elif prop == "x":
                    dx += int(v)
                else:
                    dy += int(v)
            if not vis:
                continue
            ox, oy = layer.get("at", (0, 0))
            for (x, y), c in layer["px"].items():
                X, Y = x + ox + dx, y + oy + dy
                if 0 <= X < W and 0 <= Y < H:
                    canvas[Y * W + X] = index[c]
        im = Image.frombytes("P", (W, H), bytes(canvas))
        im.putpalette(flat)
        frames.append(im.resize((W * SCALE, H * SCALE), Image.NEAREST))
    return frames


def save_gif(frames: list[Image.Image], path: str) -> None:
    frames[0].save(path, save_all=True, append_images=frames[1:], duration=int(FPS_DELAY * 1000),
                   loop=0, optimize=False, disposal=1)


# ---------- mark and social card ----------

def build_mark() -> str:
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" width="256" height="256" '
            'shape-rendering="crispEdges" role="img" aria-label="kifune">'
            f"{pixels_to_paths(load_boat())}</svg>\n")


def build_social() -> str:
    sw, sh = 640, 320
    sea_top = sh - (H - SEA_Y)
    sky = make_sky(sw, sea_top, (0, 60, 120, 262))
    sea = {}
    for (x, y), c in make_sea().items():
        if y >= SEA_Y:
            for rep in range(0, sw, W + 16):
                if x + rep < sw:
                    sea[(x + rep, y - SEA_Y + sea_top)] = c
    parts = [pixels_to_paths(sky), pixels_to_paths(sea)]
    boat = load_boat()
    parts.append(f'<g transform="translate(40 52) scale(4)">{pixels_to_paths(boat)}</g>')
    parts.append(f'<g transform="translate(200 84) scale(7)">{pixels_to_paths(text_pixels("kifune", PAL["S"]))}</g>')
    line1 = text_pixels("a throwaway boat.dev sandbox for one heavy job,", PAL["st"])
    line2 = text_pixels("linked in ~20 s", PAL["cP"])
    parts.append(f'<g transform="translate(46 204) scale(2)">{pixels_to_paths(line1)}</g>')
    parts.append(f'<g transform="translate(46 232) scale(2)">{pixels_to_paths(line2)}</g>')
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 320" width="1280" height="640" '
            f'shape-rendering="crispEdges">{"".join(parts)}</svg>\n')


def write(path: str, text: str) -> None:
    with open(path, "w", encoding="utf-8", newline="\n") as fh:
        fh.write(text)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("out")
    ap.add_argument("--freeze", type=F, help="write a paused banner SVG at this time, for review")
    ap.add_argument("--formats", default="mark,svg,gif,social")
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    layers = build_layers()
    fmts = args.formats.split(",")
    if args.freeze is not None:
        write(os.path.join(args.out, f"banner-t{float(args.freeze):g}.svg"), build_svg(layers, args.freeze))
        return
    if "mark" in fmts:
        write(os.path.join(args.out, "mark.svg"), build_mark())
    if "svg" in fmts:
        write(os.path.join(args.out, "banner.svg"), build_svg(layers))
    if "gif" in fmts:
        save_gif(build_frames(layers), os.path.join(args.out, "banner.gif"))
    if "social" in fmts:
        write(os.path.join(args.out, "social.svg"), build_social())


if __name__ == "__main__":
    main()
