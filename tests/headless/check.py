"""Checks the headless scenarios run on their screenshots (PPM, from `grim -t
ppm`) and client logs (WAYLAND_DEBUG). Every command prints one short value
for `expect` to compare (see lib.sh).

    red PPM               tiles with the focused (pure red) border: out1-LB,...
    bbox PPM              the red border's bounding box: x1,y1,x2,y2
    preview PPM           the tile-drag preview's box: x,y,w,h
    white PPM X Y W H     near-white pixels in a region (the cursor's size)
    green PPM X Y W H     pure green pixels in a region (the rain's glyphs)
    lit PPM X Y W H       pixels in a region that aren't (near) black
    hot PPM X Y W H       glowing orange and yellow pixels (a burning edge)
    same PPM X Y W H RGB  pixels in a region exactly r,g,b
    pixel PPM X Y         one pixel: r,g,b
    size PPM              the screenshot's size: w,h
    differ PPM PPM        how many pixels differ between two screenshots
    origins WL X0 STEP    a dragged client's surface origin per motion
    compare-dirs A B      every PPM in A against the same one in B
"""

import os
import re
import sys

# Outputs are 1280x720 and placed left to right (WLR_HEADLESS_OUTPUTS).
OUT_W, OUT_H = 1280, 720


def ppm(path):
    data = open(path, "rb").read()
    parts, i = [], 0
    while len(parts) < 4:
        while data[i : i + 1].isspace():
            i += 1
        j = i
        while not data[j : j + 1].isspace():
            j += 1
        parts.append(data[i:j])
        i = j
    return int(parts[1]), int(parts[2]), data[i + 1 :]


def is_red(px, o):
    return px[o] > 240 and px[o + 1] < 15 and px[o + 2] < 15


def red(path):
    w, h, px = ppm(path)
    cells = {}
    for y in range(0, h, 2):
        for x in range(0, w, 2):
            if is_red(px, (y * w + x) * 3):
                side = "L" if x % OUT_W < OUT_W // 2 else "R"
                half = "T" if y < OUT_H // 2 else "B"
                cell = f"out{x // OUT_W + 1}-{side}{half}"
                cells[cell] = cells.get(cell, 0) + 1
    found = sorted(c for c, n in cells.items() if n > 50)
    return ",".join(found) or "none"


def bbox(path):
    w, h, px = ppm(path)
    xs, ys = [], []
    for y in range(h):
        for x in range(w):
            if is_red(px, (y * w + x) * 3):
                xs.append(x)
                ys.append(y)
    if not xs:
        return "none"
    return f"{min(xs)},{min(ys)},{max(xs)},{max(ys)}"


def preview(path):
    """The focus-red preview at 30% over dark content: the rows and columns
    where it is most of the line, so stray reddish text can't widen it."""
    w, h, px = ppm(path)
    cols, rows = [0] * w, [0] * h
    for y in range(h):
        for x in range(w):
            o = (y * w + x) * 3
            r, g, b = px[o], px[o + 1], px[o + 2]
            if 65 <= r <= 120 and g < 40 and b < 40 and r > g + 35:
                cols[x] += 1
                rows[y] += 1
    xs = [x for x in range(w) if cols[x] > 200]
    ys = [y for y in range(h) if rows[y] > 200]
    if not xs or not ys:
        return "none"
    return f"{xs[0]},{ys[0]},{xs[-1] - xs[0] + 1},{ys[-1] - ys[0] + 1}"


def white(path, x0, y0, cw, ch):
    w, _, px = ppm(path)
    n = 0
    for y in range(y0, y0 + ch):
        for x in range(x0, x0 + cw):
            o = (y * w + x) * 3
            if min(px[o], px[o + 1], px[o + 2]) > 200:
                n += 1
    return str(n)


def green(path, x0, y0, cw, ch):
    w, _, px = ppm(path)
    n = 0
    for y in range(y0, y0 + ch):
        for x in range(x0, x0 + cw):
            o = (y * w + x) * 3
            if px[o + 1] > 200 and px[o] < 60 and px[o + 2] < 60:
                n += 1
    return str(n)


def count(path, x0, y0, cw, ch, test):
    w, _, px = ppm(path)
    n = 0
    for y in range(y0, y0 + ch):
        for x in range(x0, x0 + cw):
            o = (y * w + x) * 3
            if test(px[o], px[o + 1], px[o + 2]):
                n += 1
    return str(n)


def pixel(path, x, y):
    w, _, px = ppm(path)
    o = (y * w + x) * 3
    return f"{px[o]},{px[o + 1]},{px[o + 2]}"


def size(path):
    w, h, _ = ppm(path)
    return f"{w},{h}"


def differ(a, b):
    _, _, pa = ppm(a)
    _, _, pb = ppm(b)
    return str(sum(1 for i in range(0, min(len(pa), len(pb)), 3) if pa[i : i + 3] != pb[i : i + 3]))


def origins(log, x0, step):
    """A drag sends motion relative to the pressed surface; with the cursor at
    x0 + step·n on the n-th motion, cursor − x is the surface's origin.
    Distinct origins in order, from the press to the release."""
    pressed, n, seen = False, 0, []
    for line in open(log):
        if re.search(r"wl_pointer#\d+\.button\(.*, 1\)", line):
            pressed = True
            continue
        if re.search(r"wl_pointer#\d+\.button\(.*, 0\)", line):
            break
        m = re.search(r"wl_pointer#\d+\.motion\(\d+, ([-0-9.]+),", line)
        if pressed and m:
            n += 1
            origin = round(x0 + step * n - float(m.group(1)))
            if not seen or seen[-1] != origin:
                seen.append(origin)
    return " ".join(map(str, seen)) or "none"


def compare_dirs(a, b):
    """PASS/FAIL per screenshot: frames by two renderers match within one
    level per channel (fractional scale and rotation round a few pixels
    differently)."""
    lines = []
    for name in sorted(os.listdir(a)):
        if not name.endswith(".ppm") or not os.path.exists(os.path.join(b, name)):
            continue
        wa, ha, pa = ppm(os.path.join(a, name))
        wb, hb, pb = ppm(os.path.join(b, name))
        if (wa, ha) != (wb, hb):
            lines.append(f"FAIL ab {name}: size {wa}x{ha} vs {wb}x{hb}")
            continue
        diff = worst = 0
        for i in range(0, len(pa), 3):
            d = max(abs(pa[i + k] - pb[i + k]) for k in range(3))
            if d:
                diff += 1
                worst = max(worst, d)
        verdict = "PASS" if worst <= 1 else "FAIL"
        lines.append(f"{verdict} ab {name}: {diff} pixels differ, by at most {worst}")
    return "\n".join(lines) or "FAIL ab: no screenshots to compare"


def main(args):
    cmd = args[0]
    if cmd == "red":
        return red(args[1])
    if cmd == "bbox":
        return bbox(args[1])
    if cmd == "preview":
        return preview(args[1])
    if cmd == "white":
        return white(args[1], *map(int, args[2:6]))
    if cmd == "green":
        return green(args[1], *map(int, args[2:6]))
    if cmd == "lit":
        return count(args[1], *map(int, args[2:6]), lambda r, g, b: max(r, g, b) > 30)
    if cmd == "hot":
        # Orange to yellow: kine's ember colours, not a pure red border, a
        # dark window, or white text.
        return count(args[1], *map(int, args[2:6]), lambda r, g, b: r > 120 and g > 40 and r - b > 80)
    if cmd == "same":
        want = tuple(map(int, args[6].split(",")))
        return count(args[1], *map(int, args[2:6]), lambda r, g, b: (r, g, b) == want)
    if cmd == "pixel":
        return pixel(args[1], int(args[2]), int(args[3]))
    if cmd == "differ":
        return differ(args[1], args[2])
    if cmd == "size":
        return size(args[1])
    if cmd == "origins":
        return origins(args[1], float(args[2]), float(args[3]))
    if cmd == "compare-dirs":
        return compare_dirs(args[1], args[2])
    raise SystemExit(f"unknown check: {cmd}")


if __name__ == "__main__":
    print(main(sys.argv[1:]))
