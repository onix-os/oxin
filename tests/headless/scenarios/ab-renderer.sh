#!/bin/sh
# 0xin's own renderer draws what wlroots draws: a scaled wallpaper,
# translucent tiled and floating windows, borders, the cursor, fullscreen and
# back, a rotated output; at scale 1 and 1.5.
# gpu: ab
# variants: scale1 scale15
. "$TESTS/lib.sh"
python3 - "$OUT/wall.png" <<'PY'
import sys, zlib, struct
w, h = 1600, 900
rows = b"".join(b"\0" + bytes(v for x in range(w) for v in ((x * 255) // w, (y * 255) // h, (x ^ y) & 0xff)) for y in range(h))
chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
open(sys.argv[1], "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
PY
0xinctl wallpaper "$OUT/wall.png"
home; P 640 360
foot sh -c 'printf "tiled one\n"; sleep 300' & sleep 1.5
foot sh -c 'printf "tiled two\n"; sleep 300' & sleep 1.5
foot --app-id floaty -W 50x12 sh -c 'printf "floating\n"; sleep 300' & sleep 1.5
P 0 -200; sleep 1
shot scene
grim -c -t ppm "$OUT/scene-cursor.ppm"
key -M logo -k f -m logo; sleep 0.6
shot fullscreen
key -M logo -k f -m logo; sleep 0.6
shot back
0xinctl rotate HEADLESS-1 90; sleep 1.5
shot rotated
expect "frames taken" "$(ls "$OUT"/*.ppm | wc -l | tr -d ' ')" 5
finish
