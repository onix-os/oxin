#!/bin/sh
# A drop-down scratchpad (position = "top") hangs from the top of the area
# the tiles fill: under a bar across the top (a top-layer surface, from
# gtk-layer-shell's demo), the gap in from it and from the sides, so at full
# width its border lines up with a tile's on the left, top and right. It is
# 40% of that area high.
. "$TESTS/lib.sh"
edges() { echo "$1" | cut -d, -f1-3; }

"$LAYER_DEMO" -l t -a ltr -e &
sleep 4
home
term                                  # A, tiled under the bar
shot tile
tile=$(check bbox "$OUT/tile.ppm")
0xinctl scratchpad pad; sleep 2       # the drop-down, over A
shot pad
pad=$(check bbox "$OUT/pad.ppm")
expect "lined up with the tile" "$(edges "$pad")" "$(edges "$tile")"
# The tile's border box is the tiles' area: the drop-down's, 40% of it.
top=$(echo "$tile" | cut -d, -f2) tile_bottom=$(echo "$tile" | cut -d, -f4)
pad_bottom=$(echo "$pad" | cut -d, -f4)
area=$((tile_bottom - top + 1)) height=$((pad_bottom - top + 1))
inner=$((area * 40 / 100 + 2 * 6))      # its window, 40%, and the border
expect "40% of that high" "$height" "$inner"
finish
