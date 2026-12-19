# Stage 42 — Bars over the Special Workspace

**What it is.** A bar stays usable while its monitor's special workspace is
open. It shows over the special workspace, not dimmed, and it and its menus can
be clicked. A fullscreen window still covers it, in the special workspace or
out of it.

Before, the special workspace painted over the bars as well. They were dimmed
with everything behind it, and a click on them landed on the dim, which a click
can't go through, so a bar's dropdowns couldn't be opened there either.

**Gate:** *the `special-bar` scenario passes on 0xin's own renderer and on
wlroots' drawing. With a top-layer bar down the left edge (gtk-layer-shell's
demo), it checks that:*

- *with the special workspace open, the window behind is dimmed and the bar
  isn't;*
- *a click on the bar opens its menu over the special workspace;*
- *a fullscreen window in the special workspace covers the bar;*
- *with the special closed, the bar is as it was, and a fullscreen window
  covers it.*

*Against the build before this stage, it fails on the dimmed bar and the
missing menu. `layer-popup`, `layer`, `layer-keyboard`, `layer-unplug` and
`special` still pass.*

## How it works

The scene paints in a fixed order of trees, bottom to top (`src/main.rs`):
background, bottom-layer bars, tiled, floating, top-layer bars, fullscreen, then
the special workspace's dim, tiled and floating windows, its fullscreen ones,
and overlay.

No fixed order can do what is wanted. A fullscreen window has to be over the
bars and under the special workspace, while the bars have to be over the special
workspace. So a bar moves:

- **A tree for it.** `tree_special_top` sits over the special workspace's tiled
  and floating windows, and under its fullscreen ones.
- **Which tree** (`layer_shell::tree_for`). A top-layer surface goes in
  `tree_special_top` while its output's special workspace is open, and in
  `tree_layer_top` otherwise. The other layers have one tree each, as before.
- **Kept there** (`tiling::refresh`). Every refresh puts each layer surface in
  the tree `tree_for` says, as it already does for windows. Opening or closing
  the special workspace, switching workspace and output changes all end in a
  refresh. This also moves a surface that changes layer after it was made,
  which before stayed where it started.
- **Menus come along.** A top-layer surface's popups are part of its own scene
  tree. The pointer finds the bar before the dim, because the scene is searched
  top-down, and our renderer draws it in the same order.

The special workspace already tiles inside the space a bar reserves, so the bar
covers none of its tiled windows.

## Tradeoffs

- **Top layer only.** A bar on the bottom layer stays under the special
  workspace, as it stays under floating windows. Most bars ask for the top
  layer.
- **A fullscreen window behind the special workspace doesn't hide the bar**
  while the special workspace is open. You are working in the special workspace
  then, and the fullscreen window is dimmed behind it.
