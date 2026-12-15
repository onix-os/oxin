#!/bin/sh
# A wallpaper is made in the background: `0xinctl wallpaper` answers at once
# and the picture shows a moment later, on every monitor, one plugged in
# afterwards included. A file that is no image is refused at once, and the
# picture stays. Down from a big image and up from a small one both fill,
# and one the config names comes with a reload.
. "$TESTS/lib.sh"
python3 - "$OUT" <<'PY'
import sys, zlib, struct
def png(path, w, h, rgb):
    rows = b"".join(b"\0" + bytes(rgb) * w for _ in range(h))
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    open(path, "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
png(sys.argv[1] + "/red.png", 2400, 1600, (255, 0, 0))
png(sys.argv[1] + "/blue.png", 64, 48, (0, 0, 255))
open(sys.argv[1] + "/not.png", "w").write("not a picture\n")
PY
px() { check pixel "$1" "$2" "$3"; }
expect "set" "$(0xinctl wallpaper "$OUT/red.png" | head -1)" ok
sleep 1; shot red
expect "red, down from 2400x1600" "$(px "$OUT/red.ppm" 640 360)" 255,0,0
expect "not an image: refused" "$(0xinctl wallpaper "$OUT/not.png" | head -1 | cut -c1-5)" error
expect "no file: refused" "$(0xinctl wallpaper "$OUT/none.png" | head -1 | cut -c1-5)" error
sleep 1; shot kept
expect "the picture stays" "$(px "$OUT/kept.ppm" 640 360)" 255,0,0
0xinctl headless-output add 640x480; sleep 1.5
grim -o HEADLESS-2 -t ppm "$OUT/plugged.ppm"
expect "on a monitor plugged in later" "$(px "$OUT/plugged.ppm" 320 240)" 255,0,0
0xinctl wallpaper "$OUT/blue.png" > /dev/null; sleep 1
shot blue
grim -o HEADLESS-2 -t ppm "$OUT/blue-2.ppm"
expect "blue, up from 64x48" "$(px "$OUT/blue.ppm" 640 360)" 0,0,255
expect "blue on the second" "$(px "$OUT/blue-2.ppm" 320 240)" 0,0,255
0xinctl wallpaper clear > /dev/null; sleep 0.5
shot cleared
expect "cleared" "$(px "$OUT/cleared.ppm" 640 360)" 0,0,0
printf 'oxin.wallpaper = "%s"\n' "$OUT/red.png" >> "$CONFIG"
0xinctl reload > /dev/null; sleep 1
shot reloaded
expect "from the config, on reload" "$(px "$OUT/reloaded.ppm" 640 360)" 255,0,0
expect_log "logged" "wallpaper ready in"
finish
