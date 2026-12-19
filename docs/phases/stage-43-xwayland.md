# Stage 43 — X11 Apps through Xwayland

**What it is.** Apps that only speak X11 (Steam, many games, older tools) run
in 0xin. Xwayland, an X server that is itself a Wayland client of 0xin, gives
them an X display; wlroots' window manager for it (the xwm) turns each X11
window into a `wlr_xwayland_surface`, and 0xin treats it as a window like any
other. It is on by default and costs nothing until the first X11 app starts
(`oxin.xwayland`). Before, an X11 app failed to start: there was no display.

**Gate:** *the `x11` scenario passes on 0xin's own renderer and on wlroots'
drawing, with `tools/x11win.c`, an X11 window in plain xcb that prints what
the X server tells it. It checks that:*

- *an X11 window alone takes the one tile, and is told where it is (its
  ConfigureNotify names the tile's position and size);*
- *Xwayland starts with it, and it gets typed keys;*
- *a Wayland terminal shares the workspace with it, and it is told its new
  place;*
- *hover gives it focus, and keys follow focus;*
- *it goes fullscreen, told it fills the output, and comes back to its tile;*
- *one with WM_CLASS `floaty` floats by the scenarios' window rule, over the
  tiles;*
- *an override-redirect window typed as a popup menu shows where it asks,
  without taking focus;*
- *`close` asks it to close (WM_DELETE_WINDOW), and it goes.*

*With `oxin.xwayland = false`, there is no `DISPLAY` and an X11 app can't
start. The full suite still passes.*

## How it works

- **One window, two shells** (`src/window.rs`). A `Toplevel` holds a `Shell`:
  `Xdg` or `X11`. Everything outside the shells' own code asks `window` about
  a window's surface, app id, title, size and state, and tells it its size,
  fullscreen, tiled state, focus and close. Fifty-odd places used the
  `xdg_toplevel` directly before.
- **Shared life** (`src/toplevel.rs`). What happens as a window maps
  (`mapped`: rules, workspace, tiling, focus, the open animation, events),
  unmaps (`unmapped`) and goes (`destroyed`) is the same for both; each shell
  only listens and calls it. So is the first size a window is told
  (`first_configure`): an xdg window in answer to its first commit, an X11
  one when it asks to map.
- **An X11 window's surface comes and goes** (`src/xwayland.rs`). It has a
  `wlr_surface` only between `associate` and `dissociate`, so its map, unmap
  and commit listeners live that long. Its scene tree is made as it maps and
  destroyed as it unmaps, as dwl does.
- **Told where it is.** An X11 app places its menus and dialogs from its own
  position, so every placement (`anim::set_target`, which tiling, floats,
  scratchpads and the move grab all go through) sends an X11 window its rect,
  where it is going rather than where a glide draws it, and only when the X
  server has another. A request to move or resize itself is granted to a
  floating window (its size, where it is) and answered with its rect again
  otherwise, as ICCCM wants.
- **Focus.** An X11 app takes keys only once told it is the active window:
  as keyboard focus moves (`toplevel::focus_changed`), the X11 window losing
  it is deactivated and the one gaining it activated and raised above the
  other X11 windows.
- **Names.** Its WM_CLASS class is its app id, for rules, scratchpads and
  `0xinctl windows`. A parent, being modal, or a type of dialog, utility,
  toolbar or splash makes it a dialog, which floats; equal minimum and
  maximum sizes make it a fixed-size window, which floats too.
- **Menus and tooltips** (override-redirect windows) are no windows of ours.
  Each gets a scene tree of its own in `tree_x11_popups`, over the special
  workspace's fullscreen windows and under overlays, at the position it asks
  for, and follows it as it moves. It takes the keyboard only when it says
  it wants it.
- **Started lazily.** `wlr_xwayland_create(…, lazy = true)` makes the X
  display at startup and starts Xwayland the first time an X11 app connects.
  `DISPLAY` is set for every program 0xin starts, and cleared when
  `oxin.xwayland = false`, so a nested 0xin doesn't send X11 apps to the
  host's display. The seat is shared, so the clipboard passes between X11
  and Wayland apps, and X11 apps get the theme's arrow as their default
  cursor.
- **Children reaped by a flag** (`main::setup_signals`). 0xin had the kernel
  reap the programs it starts by ignoring `SIGCHLD`. An ignored signal
  survives `exec`, so the Xwayland wlroots starts inherited it; Xwayland
  then couldn't read the exit status of the `xkbcomp` it runs to compile
  its keymap, took that as a failure, and quit ("Failed to activate virtual
  core keyboard"). `SA_NOCLDWAIT` reaps the same way, and `exec` drops it.

## Tradeoffs

- **Scale 1.** wlroots 0.19 has no Xwayland scaling, so an X11 app on a
  monitor with a larger scale is drawn at 1 and stretched: soft, but the
  right size.
- **X11's own security.** X11 apps can read each other's keys and windows.
  They can't read Wayland apps'.
- **A window that becomes override-redirect after it was made** (rare) stays
  what it was made as.
- **Changing `oxin.xwayland` takes a restart.** The display is made once.
