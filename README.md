# 0xin

**A from-scratch tiling Wayland compositor, written in Rust on top of [wlroots](https://gitlab.freedesktop.org/wlroots/wlroots).**

0xin is a personal, learning-first compositor built directly on wlroots 0.20 rather
than on top of any desktop. It's a **dynamic tiling** compositor — windows are arranged
automatically to fill the screen instead of floating and overlapping.

> **Status:** early but real. It runs nested inside another Wayland session for
> development, and on actual hardware as a real DRM/KMS session on a TTY. It is being
> grown into something to daily-drive, one capability at a time.

## What works now

- **Spiral / dwindle tiling** — each new window splits the remaining space, alternating
  vertical (left/right) then horizontal (top/bottom).
- **Workspaces the Hyprland way** — made on demand (any number, not a fixed nine) and
  dropped when empty; switch between them and move windows across them from the
  keyboard, and the window takes you along unless you ask it not to.
- **A special workspace per monitor** — `Mod+A` opens it over whatever that monitor
  shows, dimmed behind it, and closes it again; `Mod+Shift+A` moves a window in, or
  back out.
- **Multi-monitor** with **focus-follows-monitor** — each workspace belongs to one
  monitor, and switching to one on another monitor moves focus there. A monitor
  plugged in gets a fresh workspace; one unplugged hands its workspaces to the
  others and gets them back when it returns. New windows open on the monitor your
  cursor is on. Monitors sit side by side or stacked above the laptop
  (`oxin.monitor_layout`), switchable at runtime; position and scale per named
  output are configurable too (`oxin.monitors["DP-1"] = {…}`).
- **Keyboard-driven**, configured and scripted in **Lua** (`~/.config/0xin/init.lua`)
  through an embedded pure-Rust interpreter: settings are assigned, keybindings and
  behaviour are registered, and a binding can be a Lua function. A broken config is
  reported with its line and 0xin starts on defaults anyway.
- **Plugins** — a neovim-shaped runtimepath (`plugin/` runs, `lua/` is required,
  `after/` last), so config somebody else wrote drops in as a directory.
- **Animations** — windows glide to their new place when the tiles change, open and
  close in a Matrix-style rain of glyphs (or fade and grow in and out, switch off and
  on like an old tube, burn away like paper, or dissolve into rising cells), and
  workspaces slide in and out (`oxin.animations`, `oxin.rain_colors`).
- **Pointer + cursor** with click-to-focus, or focus-follows-mouse
  (`oxin.focus_follows_mouse = true`). Apps ask for their cursor by name
  (`cursor-shape-v1`), drawn from one theme for all, Adwaita unless you pick another
  (`oxin.cursor`), and hidden after a while unused if you like
  (`oxin.cursor = { hide_after = 3000 }`, in ms). Touchpads tap, scroll, click and move as you set them
  (`oxin.touchpad`).
- **Drag and drop** between and within apps (`wl_data_device`): a browser tab along its
  tab bar or out into a window of its own, a file onto another app, with the app's icon
  under the pointer.
- Runs real **xdg-shell apps** (terminals, browsers, …), with their **menus and
  popups** — kept on screen near an edge, and nested submenus included.
- Runs **X11 apps** (Steam, older games and tools) through **Xwayland**, started the
  first time one opens (`oxin.xwayland`, on by default): they tile, float, go
  fullscreen and close like any other window.
- Runs on a **real TTY** via libseat/logind, and **survives VT switching**
  (Ctrl+Alt+Fn away and back) without crashing or losing your windows.
- **Layer-shell** (`wlr-layer-shell-unstable-v1`) — bars, panels and wallpaper (e.g.
  [quickshell](https://quickshell.org)) render in the correct z-order and reserve their
  screen space, so tiled windows never sit underneath them. Their menus (tray,
  dropdowns) draw over windows even from a bottom-layer bar. One that asks for the
  keyboard (slurp's area picker, a launcher, a bar's menu) gets it as it opens, and
  gives it back to your window when it closes.
- **Server-side decorations** (`xdg-decoration-unstable-v1`) — 0xin always claims
  decoration, so clients don't draw their own title bar/border: bare, borderless windows.
- **Screenshots/screen recording** (`wlr-screencopy-unstable-v1` + `xdg-output`) — tools
  like `grim` and `wf-recorder` capture 0xin's real composited output directly.
- **Sharing one window** (`ext-foreign-toplevel-list-v1` + `ext-image-copy-capture`'s
  toplevel source) — Discord, OBS or `grim -T` capture a single window, through the
  portal or directly.
- **Remote desktops get the keyboard** (`keyboard-shortcuts-inhibit-unstable-v1`) — an
  RDP/VNC viewer or VM window that grabs the keyboard (Remmina, FreeRDP's SDL client)
  gets Super and every 0xin chord while focused; `Ctrl+Alt+Escape` gives them back.
  Middle-click paste (`primary-selection-unstable-v1`) works between apps.
- **Reachable from elsewhere** — the protocols a remote-desktop server, clipboard manager
  or wl-clipboard needs (`wlr-virtual-pointer`, `wlr`/`ext-data-control`,
  `ext-image-copy-capture`), plus virtual monitors that only a remote viewer sees
  (`0xinctl headless-output add`), on real hardware too.
- **Real display power-off** (`wlr-output-power-management-unstable-v1`) — a client
  (e.g. [Patin](https://github.com/termworks/patin)'s `patin-lock`) can request an
  actual DPMS on/off per output, distinct from the opaque lock cover below.

## Docs

The full story — architecture, environment/toolchain, and a phase-by-phase
build log (every stage from Stage 0 on, each with its deliverable and how it
actually went) — lives in an [mdBook](https://rust-lang.github.io/mdBook/)
under [`docs/`](docs/introduction.md), published at
**[onix-os.github.io/oxin](https://onix-os.github.io/oxin/)**.
Preview it locally with:

```sh
mdbook serve
```

## Architecture

The split is deliberate:

- **Rust owns all policy** — the window list, tiling layout, workspaces, keybindings,
  config, and overall flow (`src/main.rs`, `src/config/`, `src/lua/`).
- **No C of its own.** 0xin talks to wlroots straight from Rust: `bindgen` gives
  it the real struct layouts, and it listens to wlroots signals itself
  (`src/wl.rs`).
- **wlroots** is the C library doing the heavy lifting (DRM/KMS modesetting, libinput,
  the scene graph, protocol plumbing). We bind to it with `bindgen`, and
  only replace the parts 0xin needs to do differently: frames are drawn by 0xin's
  own GLES2 renderer (`src/render`), which is what rounds window corners for free.

In short: **wlroots = mechanism, 0xin = policy.** See
[`notes/architecture.md`](notes/architecture.md) for the full division of labour.

## Build

Built and run on **Arch Linux**. System dependencies:

```
wlroots0.20 wayland wayland-protocols libxkbcommon libinput libdrm seatd mesa pixman pkgconf clang
libxcb xcb-util-wm xorg-xwayland
```

The Rust toolchain is pinned in `rust-toolchain.toml`. Then:

```sh
cargo build
```

The build script (`build.rs`) finds wlroots via `pkg-config`, generates the
protocol headers wlroots includes with `wayland-scanner`, and runs `bindgen` over
`wrapper.h`.

### Install

`cargo build` leaves the binaries in `target/` and nothing else. `make install` puts
them where a system expects them, using Hyprland's layout:

```sh
make               # cargo build --release
sudo make install  # PREFIX=/usr/local
```

That places `0xin` and `0xinctl` in `$PREFIX/bin` and the session entry
(`dist/0xin.desktop`) in `$PREFIX/share/wayland-sessions/`, so a display manager offers
**0xin** as a session to log into. `PREFIX=/usr` and `DESTDIR=` are honoured for
packaging, and `make uninstall` removes exactly what was installed.

Cargo is still the build system; the Makefile exists only to place the files cargo
cannot — `cargo install` handles binaries alone, and only into `~/.cargo/bin`.

### Prebuilt releases

Each [release](https://github.com/onix-os/oxin/releases) carries
`0xin-linux-arm64-musl.tar.gz`, built on Alpine for aarch64 — for devices that cannot
build 0xin themselves, such as a postmarketOS phone (see
[`profiles/fp5/`](profiles/fp5/README.md)). Unpack it and run the included
`install.sh`, which installs the same files to the same places as `make install`.

Releases are tagged `vMAJOR.MINOR.PATCH`, matching `version` in `Cargo.toml` — the
release workflow refuses to build a tag that disagrees with the manifest. That gives an
update script two fixed points to compare:

```sh
installed=$(0xin --version | cut -d' ' -f2)                    # e.g. 0.2.0
latest=$(curl -fsSL https://api.github.com/repos/onix-os/oxin/releases/latest \
         | sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p')
[ "$installed" = "$latest" ] || echo "0xin $latest is available (have $installed)"
```

The download URL always resolves to the newest release, so a script never has to
construct a version into it:

```
https://github.com/onix-os/oxin/releases/latest/download/0xin-linux-arm64-musl.tar.gz
```

### With Nix

A flake is committed, so 0xin builds without any of the above on a machine that has
Nix — and can be declared as a session on NixOS. The Rust version is not repeated in
`flake.nix`; it is read out of `rust-toolchain.toml`, so both builds use the same
compiler.

```sh
nix build     # the compositor, 0xinctl, and a wayland-sessions entry
nix develop   # wlroots 0.20, clang and the pinned toolchain, then cargo
nix flake check
```

On a non-NixOS host the Nix-built binary builds but won't render — it links Nix's
libglvnd and can't see the system's GPU driver. Build with Nix, run with `cargo`; on
NixOS the module turns on `hardware.graphics` and it runs as a real session.

On NixOS, import the module and the session appears in your display manager:

```nix
{
  inputs.oxin.url = "github:onix-os/oxin/v0.2.0";   # or drop the tag to follow main

  # in configuration.nix
  imports = [ inputs.oxin.nixosModules.default ];
  programs.oxin = {
    enable = true;
    extraPackages = [ pkgs.kitty ];   # Mod+Return spawns kitty by default
    config = ''
      local oxin = require("oxin")
      oxin.gap = 10
    '';
  };
}
```

## Run

### Nested (the fast dev loop)

Inside an existing Wayland session, 0xin opens as a window:

```sh
OXIN_MOD=alt cargo nested -- kitty
```

`cargo nested` is an alias for `cargo run`. `OXIN_MOD=alt` makes the modifier key
**Alt** instead of Super, because the host compositor grabs Super-chords before 0xin
sees them. The trailing `-- kitty` launches a test client against 0xin's socket.

### On a real display (TTY / DRM-KMS)

From a free virtual terminal (e.g. Ctrl+Alt+F5), logged in:

```sh
LIBSEAT_BACKEND=logind ~/proj/0xin/target/debug/0xin kitty 2>~/0xin-tty.log
```

`LIBSEAT_BACKEND=logind` lets logind grant the active VT its devices (no `seat` group
needed). Here the modifier is the real **Super** key. Ctrl+Alt+F1 gets you back to your
main session. More detail and verification recipes are in
[`notes/running-and-verifying.md`](notes/running-and-verifying.md).

## Default keybindings

`Mod` is **Super** by default (**Alt** when running nested with `OXIN_MOD=alt`).

| Keys                | Action                              |
| ------------------- | ----------------------------------- |
| `Mod + Return`      | Open the terminal                   |
| `Mod + Q`           | Close the focused window            |
| `Mod + Shift + Q`   | Quit 0xin                        |
| `Mod + H/J/K/L`     | Focus the window left/down/up/right (the pointer goes along) |
| `Mod + Alt + Down/Up` | Focus the next/previous monitor   |
| `Mod + Shift + H/J/K/L` | Move the focused window left/down/up/right |
| `Mod + F`           | Toggle fullscreen for the focused window |
| `Mod + V`           | Toggle floating for the focused window; tiling a [scratchpad](#scratchpads) keeps it as an ordinary window |
| `Mod + left-drag`   | Move a floating window; drag a tiled one beside another, into its place, or to another monitor |
| `Mod + right-drag`  | Resize a floating window; move a tiled one's edges |
| `Mod + 1…9`         | Switch to workspace 1–9             |
| `Mod + Shift + 1…9` | Move focused window to workspace 1–9 |
| `Mod + A`           | Open or close this monitor's special workspace |
| `Mod + Shift + A`   | Move the focused window into the special workspace, or back out |
| `Ctrl + Alt + Escape` | Pass every key to the focused window, or take them back ([remote desktops](#remote-desktop)) |
| `Ctrl + Alt + F1…F12` | Switch virtual terminal           |

## Configuration

0xin reads `~/.config/0xin/init.lua` (or `$XDG_CONFIG_HOME/0xin/init.lua`), which
is ordinary Lua run by an embedded interpreter. With no config file it uses the
built-in defaults above.

The shape is: **assign the settings, register the behaviour, return nothing.**
Bindings are keyed by chord, so yours override the built-ins one at a time and
every unmentioned default stays active — a two-line config still has working
workspace switches, close and quit.

```lua
local oxin = require("oxin")

-- Set the modifier before any MOD+ binding: chords resolve MOD as written.
oxin.modifier       = "super"
oxin.gap            = 10
oxin.background     = { 0.0, 0.6, 0.6 }
oxin.wallpaper      = "~/Pictures/wallpaper.jpg"
oxin.window_opacity = 1.0
oxin.corner_radius  = 0
oxin.border_width   = 0
oxin.border_color_focused   = { 0.35, 0.65, 1.0 }
oxin.border_color_unfocused = { 0.25, 0.25, 0.25 }
oxin.focus_follows_mouse    = false  -- true: the window the pointer enters gets focus
oxin.cursor_follows_focus   = true   -- false: focus keys leave the pointer where it is
oxin.xwayland               = true   -- false: no X11 apps (takes a restart)
oxin.cursor = { theme = "Adwaita", size = 24,  -- unset: XCURSOR_THEME/SIZE, else these
                hide_after = 0 }               -- ms unused before it hides (3000: 3 s); 0: never
oxin.touchpad = { tap = true, natural_scroll = true, disable_while_typing = false }  -- unset: libinput's
oxin.tile_drag = { sides = { "left", "right", "top", "bottom" }, replace = true }  -- Mod+drag drops
oxin.tile_resize = true             -- Mod+right-drag moves a tiled window's edges
oxin.animations = { layout = 200, open = 360, close = 380, workspace = 250,  -- ms; 0 or false: off
                    style = "rain" }  -- how windows open and close: rain | fade | crt | ember | dissolve
oxin.rain_colors = { { 0.35, 0.65, 1.0 } }  -- the rain's colours, one per column; unset: the focused border's

-- Monitors without a position of their own: "right" of the main one (the
-- laptop's panel, else the first), or "above" it, bottom-left on top-left.
oxin.monitor_layout = "right"
-- Position and scale for a named output (connector name, as logged:
-- "output <name> online..."). Leave out x and y to keep only the scale.
oxin.monitors["HDMI-A-1"] = { x = 0, y = -1080, scale = 1.0 }

oxin.keys["MOD+Return"]  = oxin.action.spawn("kitty")
oxin.keys["MOD+q"]       = oxin.action.close
oxin.keys["MOD+SHIFT+q"] = oxin.action.quit
oxin.keys["MOD+h"]       = oxin.action.focus("left")
oxin.keys["MOD+SHIFT+h"] = oxin.action.move("left")

-- It is a real language, so nine workspace keys take two lines. Workspaces
-- themselves are made on demand, so any number works.
for i = 1, 9 do
  oxin.keys["MOD+" .. i]       = oxin.action.workspace(i)
  oxin.keys["MOD+SHIFT+" .. i] = oxin.action.move_to_workspace(i)
end
-- Moving a window takes you along, as in Hyprland; these stay put.
oxin.keys["MOD+CTRL+1"]     = oxin.action.move_to_workspace(1, { follow = false })
oxin.keys["MOD+CTRL+Right"] = oxin.action.move_to_workspace_next({ follow = false })

-- A chord can have both a tap and a hold; they are separate tables.
oxin.keys["XF86PowerOff"] = oxin.action.spawn("swaylock")
oxin.hold["XF86PowerOff"] = { ms = 2000, action = oxin.action.spawn("session-menu") }

-- Assigning nil removes a binding, including a built-in one.
oxin.keys["MOD+f"] = nil

-- A binding can be a function, and then it can do anything Lua can.
oxin.keys["MOD+g"] = function()
  oxin.gap = (oxin.gap == 0) and 12 or 0
end

-- Optional virtual-keyboard controller. Focused clients using Wayland
-- text-input-v3 invoke the same provider-neutral commands automatically.
oxin.keyboard = {
  show   = "pkill -USR2 -x wvkbd-mobintl",
  hide   = "pkill -USR1 -x wvkbd-mobintl",
  height = 125,
}
oxin.gesture_handle = "hidden"   -- visible (default) | hidden; the visual pill only

-- Touch gestures reach the same actions.
oxin.gestures["bottom-up"]     = oxin.action.keyboard_show
oxin.gestures["edge-left-in"]  = oxin.action.workspace_prev
oxin.gestures["edge-right-in"] = oxin.action.workspace_next
oxin.gestures["top-right"]     = oxin.action.spawn("brightnessctl set +5%")
oxin.gestures["three-left"]    = oxin.action.move_to_workspace_prev
oxin.gestures["double-tap"]    = oxin.action.solo

-- Laptop touchpad gestures, in their own `pad-` namespace.
oxin.gestures["pad-three-left"]  = oxin.action.workspace_prev
oxin.gestures["pad-three-right"] = oxin.action.workspace_next
oxin.gestures["pad-pinch-out"]   = oxin.action.fullscreen

-- Behaviour: handlers can be registered repeatedly and run in order. If one
-- raises it is reported and the rest still run.
local function autostart(cmd)
  oxin.on.startup(function() oxin.spawn(cmd) end)
end
autostart("patin")

oxin.on.window(function(w)
  -- nil = not mine, carry on. A table = do this instead.
  if w.app_id == "pavucontrol" then return { float = true } end
  if w.app_id == "firefox"     then return { workspace = 2 } end
end)

-- A terminal one key hides and brings back, running whatever it runs.
oxin.scratchpads["term"] = { cmd = "kitty --class term -e ~/bin/mytool" }
oxin.keys["MOD+grave"]   = oxin.action.scratchpad("term")

-- A remote desktop or VM window can have every key; see "Remote desktop".
oxin.shortcuts_inhibit      = true    -- grant it when the window asks (default)
oxin.virtual_keyboard_binds = false   -- virtual keyboards only type (default)
```

### Scratchpads

A scratchpad is a floating window that one key hides and brings back, with its
program running the whole time — a terminal, or a tool of your own running in one.

```lua
oxin.scratchpads["term"] = {
  cmd      = "kitty --class term -e ~/bin/mytool",  -- required
  app_id   = "term",       -- optional, defaults to the name
  position = "center",     -- "center" (default) or "top" (a drop-down)
  size     = { 60, 60 },   -- % of the usable area; a drop-down's, of the tiles'
}
oxin.keys["MOD+grave"] = oxin.action.scratchpad("term")
```

The first press runs `cmd`. After that, a press hides the scratchpad when it has
focus, shows it again when hidden, focuses it when it is shown but something else
has focus, and brings it over when it is on another workspace or monitor. While
shown it is an ordinary floating window on the workspace you showed it on. Its
window is recognised by app_id, so `cmd` has to set one (`kitty --class`,
`foot --app-id`); a dialog it opens, or a second window with the same app_id, is
an ordinary window. Without a `size`, a centered scratchpad uses `float_size` and
a drop-down is full width and 40% high. A drop-down hangs from the top of the
area the tiles fill, `gap` in from the bar and the sides, so at full width it
lines up with them; its `size` is a percentage of that area. Hiding it and showing it again look like
a window closing and opening: in the rain, or fading, as `oxin.animations` says
(`open` and `close`; `0` makes it instant). Closing it (`Mod+Q`, or its program
exiting) ends it, and the next press starts a fresh one. Tiling it (`Mod+V`) makes
it an ordinary window for good, even if you float it again, and the next press
starts a fresh scratchpad beside it. Any number can be
defined, and gestures can toggle them too; `0xinctl scratchpad term` does the
same from a script or a bar.

### Special workspaces

Every monitor has a special workspace, like Hyprland's `special` but one per
monitor. `Mod + A` opens it over whatever that monitor shows, which stays in view
behind it, dimmed, and closes it again. Fullscreen windows dim too: it sits over
everything but bars, the lock screen and overlays. A bar (on layer-shell's top
layer, as most are) stays over it, not dimmed, and it and its menus can be used
there; a fullscreen window in the special workspace covers it, as any fullscreen
window covers bars. While it is open it is
where you work on that monitor: new windows open in it, and focus, moves,
fullscreen and solo act in it. The dimmed windows behind it can't be clicked until
it closes. Switching that monitor to another workspace closes it.

`Mod + Shift + A` moves the focused window into the special workspace, or, if it is
in it, back to the workspace underneath. The special opens or closes with it, so
you keep seeing the window, as `move_to_workspace` follows a window. To leave it
as it is instead:

```lua
oxin.keys["MOD+a"]       = oxin.action.special                               -- the default
oxin.keys["MOD+SHIFT+a"] = oxin.action.move_to_special                       -- the default: follows
oxin.keys["MOD+CTRL+a"]  = oxin.action.move_to_special({ follow = false })   -- stays put
```

Each monitor's special is its own. When a monitor is unplugged, its special
workspace's windows join the special workspace of the monitor that takes its
workspaces, so none is out of reach. `0xinctl workspaces` lists one `special`
line per monitor, `0xinctl windows` shows `special` as a window's workspace, and
the event stream sends `special>>shown OUTPUT` and `special>>hidden OUTPUT`.

### X11 apps

Apps that only speak X11 (Steam, many games, older tools) run through Xwayland, an X
server that is itself a client of 0xin. Nothing to set up: 0xin makes an X display at
startup and sets `DISPLAY` for everything it starts, and Xwayland itself starts the
first time an X11 app connects, so it costs nothing until then. `xorg-xwayland` must
be installed (the Nix package brings its own).

An X11 window is a window like any other: it tiles, floats, goes fullscreen, takes
focus by key, click or hover, moves between workspaces and closes with `close`.
Dialogs, tool windows and splash screens float on their own, as do windows that
can't be resized. For window rules and scratchpads its app id is its WM_CLASS class
(`steam`, `xterm`; `xprop WM_CLASS` shows it, the second string); `0xinctl windows`
lists it that way too. Its menus, tooltips and dropdowns are drawn where it asks,
over everything but overlays and the lock screen, a fullscreen game included.

```lua
oxin.xwayland = false   -- no X display, no X11 apps; takes effect at the next start
```

Two things are X11's own. An X11 app is drawn at scale 1 and stretched on a monitor
with a larger scale, so it looks soft there. And X11 apps can read each other's
keystrokes and windows, as they always could under X: run what you don't trust as a
Wayland app.

### Sandboxed apps

A Flatpak app can show windows, be typed into while it has focus, and copy and
paste, but 0xin doesn't offer it the protocols that reach past its own windows:
typing or clicking for you, capturing the screen, reading the clipboard without
focus, listing windows, bars and overlays, locking the screen. It shares the screen
through the portal, which asks you first. Nothing to set up, but the sandbox has to
say which apps are its own (`security-context-v1`): Flatpak does from 1.16 on.

Everything you run outside a sandbox is offered all of it. And a sandboxed app that
is allowed X11 can do to X11 apps what any X11 app can (see above).

### Screen sharing

Apps share the screen (Discord, a browser in a video call, OBS) and take screenshots
through xdg-desktop-portal, whose wlroots backend captures through the standard
protocols 0xin offers. 0xin ships `share/xdg-desktop-portal/0xin-portals.conf`, which
picks that backend in a 0xin session, and when it is the session (not nested) it
hands `WAYLAND_DISPLAY`, `DISPLAY` and `XDG_CURRENT_DESKTOP=0xin` on to D-Bus and
systemd at startup, so the portal finds it. What it needs installed:

```sh
pacman -S xdg-desktop-portal xdg-desktop-portal-wlr xdg-desktop-portal-gtk slurp
```

The portal picks what to share with you. An app that asks for a monitor only gets
`slurp`: click the monitor. One that offers windows too, as Discord and browsers do,
gets a list of monitors and windows in a dmenu-style menu instead: the first of
`wmenu`, `wofi`, `rofi`, `bemenu`, `mew` and `fuzzel` that is installed. With none of
them, no picker shows at all. On NixOS, `programs.oxin.enable` sets the portals up.

A shared window is that window alone, without its border or whatever overlaps it,
and it keeps being shared on a workspace out of sight. Its menus aren't in it.

### Remote desktop

The remote machine doesn't matter: Windows, an Ubuntu desktop (GNOME's built-in
Remote Desktop), an X11 box running xrdp, or another Wayland desktop all speak the
same RDP. What matters is that the viewer runs in 0xin and gets the keyboard.
[Remmina](https://remmina.org) and FreeRDP's SDL client (`sdl-freerdp`) are native
Wayland apps and run as they are.

While a viewer has focus, Super and your 0xin chords should reach the remote
machine rather than 0xin. A viewer that grabs the keyboard asks for exactly that
(`keyboard-shortcuts-inhibit`), and 0xin grants it: every key goes to that window
for as long as it has focus. One chord stays 0xin's, the way back out:

```lua
oxin.keys["CTRL+ALT+Escape"] = oxin.action.pass_keys  -- the default
```

`pass_keys` takes the keys back from a window that has them (the viewer is told,
so a "keyboard grabbed" indicator stays right), gives them again on the next
press, and also works on a window that never asked — a viewer without a keyboard
grab, say. It is not on `Mod` by default because the remote machine already saw
Super go down; Windows would open its Start menu each time you leave. Each change
is published on the event socket as `passkeys>>on` / `passkeys>>off`
(`0xinctl events`), so a bar can show it, and `Ctrl+Alt+F1…F12` still switches
virtual terminals whatever has the keys.

`oxin.shortcuts_inhibit = false` makes a window's request wait for a `pass_keys`
press instead of being granted straight away.

Keys from a virtual keyboard (an on-screen keyboard, or the server side of a
remote-desktop connection into this machine) only type by default. With
`oxin.virtual_keyboard_binds = true` they trigger bindings too, so a remote user
can drive the tiling.

#### Reaching this machine

0xin speaks the standard protocols a remote-desktop server is built on: screen
capture (`ext-image-copy-capture`, and the older `wlr-screencopy`), a virtual
pointer and keyboard for the remote user's input, and `data-control` for keeping
the clipboard in sync — the same ones that let `wl-copy`/`wl-paste` and clipboard
managers work without a window of their own. Until 0xin's own RDP server lands,
[wayvnc](https://github.com/any1/wayvnc) works as it is:

```sh
wayvnc 0.0.0.0 5900        # then connect with any VNC viewer (Remmina does VNC too)
```

wayvnc has no password unless you give it a config file; on anything but a
trusted network, set one up (see `man wayvnc`) or tunnel it over SSH.

A remote viewer can also get a monitor of its own — one that exists only for the
connection, next to whatever is plugged in:

```sh
0xinctl headless-output add 1920x1080   # appears as HEADLESS-1, with its own workspace
wayvnc --output=HEADLESS-1 0.0.0.0 5900
0xinctl headless-output remove HEADLESS-1
```

It is placed like any monitor (`oxin.monitors["HEADLESS-1"] = { … }` to pin it), so
the pointer can wander onto it from your screen.

### Monitor layout

0xin places every monitor itself. One that `oxin.monitors` gives an `x` and `y`
sits there. The rest chain from the main one, which is the laptop's own panel
(`eDP-*`, `LVDS-*`, `DSI-*`), or else the first connected:

- `oxin.monitor_layout = "right"` (the default): each one to the right of the one
  before, tops in line.
- `oxin.monitor_layout = "above"`: each one above the one before, its bottom-left
  corner on that one's top-left. That suits a screen on a stand behind a laptop:
  the pointer leaves the laptop at the top and arrives at the bottom of the screen.

Without any position from the config, the layout's top-left corner is 0,0, so
stacking a monitor above the laptop moves the laptop down by that monitor's height.
Unplugging one closes the gap it leaves.

Switch at runtime, with no key bound by default:

```lua
oxin.keys["MOD+ALT+m"] = oxin.action.monitor_layout("toggle")  -- or "right", "above"
```

```sh
0xinctl dispatch monitor_layout toggle
```

Each monitor takes its windows along, floats keeping their place on it, and the
pointer stays on the monitor it was on. The event stream sends
`monitorlayout>>right` or `monitorlayout>>above`. A switch lasts until the next
switch, or until a reload changes `oxin.monitor_layout` itself; a reload that
leaves the setting alone (a theme script's, say) keeps the monitors where they are.

### Touchpad

`oxin.touchpad` sets how touchpads behave, through libinput, on every touchpad
plugged in, and again on a reload. Each setting you leave out is the touchpad's own
default, which libinput picks for it; taking a line out puts that back.

```lua
oxin.touchpad = {
    tap = true,                    -- tap to click: 1 finger left, 2 right, 3 middle
    tap_button_map = "lrm",        -- or "lmr": 2 fingers middle, 3 right
    drag = true,                   -- tap, then touch again and move: a drag
    drag_lock = false,             -- a tap-drag goes on a moment after lifting
    disable_while_typing = false,  -- a laptop's touchpad stops while keys are down
    disable_while_trackpointing = true,
    natural_scroll = true,         -- content follows the fingers
    scroll_method = "two_finger",  -- or "edge", "none"
    scroll_factor = 1.0,           -- scrolling distance times this
    click_method = "clickfinger",  -- or "button_areas": where on the pad you press
    middle_emulation = false,      -- left and right together: middle
    speed = 0.0,                   -- -1.0 slowest to 1.0 fastest
    accel_profile = "adaptive",    -- or "flat"
    left_handed = false,
}
```

libinput stops a laptop's own touchpad while keys are typed, and for as long as one is
held: in a game, holding WASD freezes the pad. `disable_while_typing = false` lets it
move. A setting a touchpad can't take (edge scrolling on a pad without edges) is
named in the log and skipped. Mice keep libinput's defaults.

### Gestures

Touchscreen and touchpad triggers are separate families, because the devices do not
offer the same gestures. Touchscreen triggers are about *where* a finger lands —
`bottom-up`, `edge-left-in`, `top-down`, `to-top` — plus multi-finger swipes
(`two-left`, `three-up`, …) and `double-tap`.

Touchpad triggers are `pad-three-left/right/up/down` and `pad-pinch-in/out`. They start
at three fingers because libinput treats two fingers on a touchpad as **scrolling** and
delivers axis events instead, and pinch is its own event type rather than a swipe. The
edge triggers have no touchpad equivalent: they describe a relationship to the screen.

Both families reach the same actions, so a config can bind the same behaviour to
whichever device a machine has. Any touchpad gesture you do *not* bind is forwarded to
the focused window, so an application's own pinch-to-zoom keeps working.

A sideways touchpad swipe bound to `workspace_next`, `workspace_prev` or a workspace
number on the same monitor doesn't wait for your fingers to lift: the workspace it
leads to follows them into view, coming from the side its number puts it on, as it
does from the keyboard. Let go past half-way and it switches; short of that, it
slides back. This needs 0xin's own renderer; when wlroots draws, the swipe switches
when it ends, as any other gesture.

A config that raises is reported with its file and line and 0xin starts on the
built-in defaults — it never refuses to start. `0xinctl config-error` repeats the
message once you are in. A config that loops forever is stopped by a fuel budget
and a wall-clock deadline rather than hanging the session. See
[`init.lua.example`](init.lua.example) for the full annotated example.

### Live reload

Saving `init.lua`, or any `.lua` file under a `plugin/`, `after/plugin/` or `lua/`
directory, reloads the config into the running session: change `oxin.gap`, save, and
the windows re-tile. `0xinctl reload` and `oxin.action.reload` do the same on demand.
A save that fails to load is reported (and kept for `0xinctl config-error`), and the
session keeps the config it was already running, so a typo mid-edit costs nothing.
`on.startup` handlers are not run again. New monitor positions and a changed
`monitor_layout` apply at once; a new scale applies when that monitor next connects.

### Plugins

Config somebody else wrote drops in as a directory, following neovim's layout: an
ordered runtimepath (`/etc/xdg/0xin`, then `~/.config/0xin`), each root with
`plugin/` (run at startup, alphabetically), `lua/` (only answers `require`) and
`after/plugin/` (runs last, so overriding a plugin is not editing it). Packages
live at `pack/<any>/start/<name>/`. Load order is `init.lua`, then `plugin/`, then
`after/`. One plugin raising does not stop the others, and `--noplugin` (or
`OXIN_NOPLUGIN=1`) starts without any.

PNG and JPEG wallpapers are decoded by 0xin itself and cover-scaled per output,
at each monitor's own pixel size, so a scaled screen gets a sharp picture; no
external wallpaper program is required. Decoding happens on a thread of its
own, so even a large photo never holds up the screen or the pointer: the old
picture stays until the new one is ready, a moment later, and the log says how
long it took (`wallpaper ready in N ms`). Change or clear the running
wallpaper without restarting:

```sh
0xinctl wallpaper ~/Pictures/another.png
0xinctl wallpaper clear
```

`0xinctl wallpaper` answers as soon as it knows the file is an image it can
read, and refuses one it can't. Runtime changes last until 0xin exits, or until
a reload brings back a different `oxin.wallpaper` from the config. Set
`wallpaper =` in the config to make the selection persistent across sessions.

Toggle a [scratchpad](#scratchpads) — from a bar button or a script — exactly as
its key does:

```sh
0xinctl scratchpad term
```

Re-read the config without waiting for a save (see [Live reload](#live-reload)):

```sh
0xinctl reload
```

End the running compositor cleanly (and return to its login/session chooser)
with:

```sh
0xinctl quit
```

Query workspace state — which workspace each output is showing, and every
workspace that exists, whether it has windows and which output it belongs to —
for building status bars and scripts:

```sh
0xinctl workspaces
```

```
ok
output eDP-1 1
output HDMI-A-1 3
workspace 1 occupied eDP-1
workspace 2 occupied eDP-1
workspace 3 empty HDMI-A-1
special eDP-1 hidden occupied
special HDMI-A-1 hidden empty
```

Workspaces are made on demand and dropped when empty and off screen, so the
numbers can have gaps, and only one that is on screen can be empty.

The `special` lines say whether each output's special workspace is open, and whether
it has windows.

List every window: its workspace (`special` for one in a special workspace, `-` for
a hidden scratchpad), whether it is
`tiled`, `floating`, `fullscreen` or `hidden`, whether it has keyboard focus,
its app_id (`-` if none) and, for the rest of the line, its title:

```sh
0xinctl windows
```

```
ok
window 1 tiled unfocused firefox Mozilla Firefox
window 1 tiled unfocused foot ~/src
window 2 floating focused pavucontrol Volume Control
```

Run any built-in action from a script, by the name it has in `oxin.action`,
with its argument after it. It does what a key bound to it would:

```sh
0xinctl dispatch workspace 3
0xinctl dispatch focus left
0xinctl dispatch move_to_workspace 2 follow=false
0xinctl dispatch move_to_workspace_next follow=false
0xinctl dispatch spawn foot -e htop

# Go to wherever Firefox is.
0xinctl dispatch workspace "$(0xinctl windows | awk '$5 == "firefox" {print $2; exit}')"
```

`0xinctl` exits with status 1 and prints the reason when an action does not
exist or its argument is wrong. While the screen is locked, `workspaces` and
`windows` still answer and `dispatch` is refused.

0xin implements `ext-session-lock-v1` for secure lock clients such as Patin's
touch-capable `patin-lock` or `swaylock`. Accepting a lock immediately covers
every output with an opaque
compositor fallback and routes input exclusively to the lock client. If that
client crashes without unlocking, the fallback remains and the desktop stays
inaccessible.

Application windows can reveal that background with `window_opacity`, where
`1.0` is fully opaque (the default) and `0.0` is fully transparent. The value
applies to XDG application toplevels on any supported Wayland device;
layer-shell surfaces such as panels, Patin, and virtual keyboards are left
fully opaque.

`corner_radius` (pixels, `0` = disabled, the default) rounds tiled/floating
window corners per pixel, so they look right over a wallpaper image, another
window, or a reduced `window_opacity`, not just a flat background colour.
Fullscreen windows, popups and bars are left square. The rounding happens while
each frame is drawn, in the same pass that draws the window — the way Hyprland
does it — so it costs next to nothing: no extra copy, no extra buffers.

0xin's renderer is GLES2, so rounding needs wlroots' **GLES2 renderer**. wlroots
picks a renderer on its own; on a Vulkan or pixman session wlroots draws the
frames instead and `corner_radius` has no effect (the log says which one is
drawing). `WLR_RENDERER=gles2` forces GLES2, and `OXIN_RENDERER=wlroots` hands
drawing back to wlroots for comparison. See
[Stage 33](docs/phases/stage-33-own-renderer.md).

`border_width` (pixels, `0` = none, the default) draws a frame around
tiled and floating windows: `border_color_focused` on the window that has
keyboard focus, `border_color_unfocused` on every other one. It follows the
rounded corners when `corner_radius` is in effect, and is square otherwise
(including when the renderer isn't GLES2). A tiled window gives up the
border's width on each side of its tile, so `gap` stays the space between two
borders. Fullscreen windows have no border. The border is drawn by the scene
graph rather than a shader, so it works on every renderer and costs nothing
per frame. It only changes when a window resizes or focus moves.

`animations` sets how long each animation takes, in milliseconds (at most
5000): `layout` for a window gliding to its new place when the tiles change,
its content stretched to the box on the way until the app redraws at its new
size; `open` and `close` for a window opening and closing; `workspace` for a
switch sliding the old workspace out and the new one in. `0` turns one off,
`oxin.animations = false` turns them all off, and `true` brings back the
defaults. `style` says how windows open and close. `"rain"`, the default, is
a Matrix-style rain of glyphs, after the floats of
[hexe](https://github.com/termworks/hexe): columns of glyphs fall down the
window, each a little sooner or later and faster or slower than the next,
uncovering it as it opens and wiping it away as it closes. `"fade"` fades and
grows a window in, and fades and shrinks it out; it looks right at about 150
ms, the rain at about 360. `"crt"` switches a window off like an old tube:
it squashes into a bright band with scanlines, then a line that shrinks to a
dot, and opening plays that backwards. `"ember"` burns a window away like
paper from the bottom up, a glowing edge eating into it and the ash drifting
up; it needs a GPU with high-precision shaders, and fades windows instead on
one without (the PinePhone's, say). `"dissolve"` takes a window apart in
cells that lift off column by column, shimmer into glyphs in the rain's first
colour and evaporate, leaving a wake. Both play backwards to open. The styles come from
[kine](https://github.com/sn3rt/kine), the animation crate 0xin shares with
other tools; one kine has that 0xin doesn't draw yet is refused with the
list of those it does. `rain_colors` is a list of up to eight colours,
each column falling in one of them; unset, the rain takes the focused
border's colour, so it follows a theme that sets that. Gliding and sliding move on a spring:
they ease in over a frame or two and settle gently, a change of plan mid-way
carries on without a jerk, and each frame is timed by when the monitor shows
it. Fading, scaling, stretching, and keeping a sliding workspace off the
monitor next to it need 0xin's own renderer, and so do the styles, so when
wlroots draws (see above) windows still glide, at their own size, and the
rest is instant. Nothing animates while you drag a window, which follows the
pointer. While something moves, every monitor redraws in full each frame.

`focus_follows_mouse = true` gives keyboard focus to the window the pointer
enters, as a click would. Only entering a *different* window counts, so moving
the mouse inside a window, or across a gap, never undoes focus you moved with
the keyboard. Holding a button (a text selection, a drag) keeps focus where the
press was. Bars, popups and an on-screen keyboard are never focused by hover,
and hover never takes focus from a lock screen or a focused layer surface such
as a launcher. Off by default: click to focus. With it on, when the focused
window goes away (closed, a scratchpad hidden, sent to another workspace),
focus falls to the window the pointer rests on, as in Hyprland, rather than to
the next one in the workspace's list. When a workspace comes back (a switch,
or the special workspace opening or closing), a window you moved the pointer
onto while it was away gets focus straight away (once a sliding workspace has
arrived), without waiting for the mouse to move; one the pointer was already on
when you left doesn't, so a window you picked with the keyboard keeps focus, as
does one a key picks after the switch.

The other way round, `cursor_follows_focus = true` (the default) takes the
pointer to the middle of the window a focus key picks (`focus`, `focus_next`,
`focus_prev`), so the pointer and the keyboard agree, as Hyprland does unless
`cursor:no_warps`. The warp itself never moves focus, not even onto a float
covering the middle of a tile. `focus_monitor_next` and `focus_monitor_prev`
(`Mod + Alt + Down/Up`) go from monitor to monitor in layout order, left to
right and then top to bottom, wrapping round: the monitor's focused window gets
focus, and the pointer goes to it, or to the monitor's middle when it shows none.
Switching to a workspace that is on another monitor (`workspace N`) does the
same.

`Mod + left-drag` on a tiled window picks it out of its place. Drop it near an
edge of another window and that window splits, the dragged one taking that side:
left, right, top or bottom. Drop it in another window's middle and the two trade
places. Drop it on an empty monitor and it fills that monitor. This works within
a workspace and across monitors alike. While you drag, the window stays where it
is and a translucent box in the focus-border colour shows exactly where it will
land; letting go over a gap, or over the window itself, leaves everything as it
was.

`oxin.tile_drag` chooses what is on offer: `sides` lists the edges, e.g.
`{ "left", "right" }` for side-by-side only, and `replace = false` drops the
trading of places, so the whole window splits toward its nearest offered edge.
With no sides and no replace — or `oxin.tile_drag = false` — it is off, and
`Mod + click` on a tiled window reaches the app.

`Mod + right-drag` on a tiled window moves its edges with the mouse: left and
right move the edge it shares with the window beside it, up and down the one it
shares with the window above or below. Every window on either side of that edge
follows — in `A | (B over C)`, dragging B left widens B and C together, and
dragging it down grows B into C. Where a window has a neighbour on both sides,
the edge nearer where you grabbed it moves; an edge that is the screen's stays
put. `oxin.tile_resize = false` turns it off, and `Mod + right-click` on a tiled
window then reaches the app.

0xin also implements `wlr-output-power-management-unstable-v1`, so a client
can request a real DPMS power-off/on per output — independent of, and
usable alongside, the session-lock cover above. wlroots handles the wire
protocol; 0xin just applies the on/off it reports and forces a repaint when
an output comes back on so windows that were visible before power-off
reappear correctly.

## Repository layout

| Path                      | What it is                                                |
| ------------------------- | --------------------------------------------------------- |
| `src/main.rs`             | Compositor orchestrator + all policy (layout, workspaces, input, keybindings) |
| `src/config/`             | Config vocabulary, built-in keymap, key/modifier name resolution |
| `src/lua/`                | Embedded Lua: VM, the `oxin` module, registrars, events, plugins |
| `src/monitors.rs`         | Where monitors sit: right of or above the main one         |
| `src/wallpaper.rs`        | PNG/JPEG wallpapers, decoded and scaled on a worker thread |
| `src/control.rs`          | Local runtime-control socket                               |
| `src/reload.rs`, `src/config_watch.rs` | Live config reload, and the inotify watcher that triggers it on save |
| `src/render/`             | 0xin's own GLES2 renderer: draws each output frame         |
| `src/bin/0xinctl.rs`      | Runtime control command                                    |
| `src/seat.rs`, `src/cursor.rs`, `src/touchpad.rs`, `src/touch.rs` | Keyboards, pointer, touchpad and touchscreen input, gestures included |
| `src/wl.rs`               | Listening to wlroots signals; event-loop fd and timer sources |
| `build.rs`, `wrapper.h`   | The FFI pipeline (pkg-config, wayland-scanner, bindgen)     |
| `notes/`                  | Architecture, toolchain, and run/verify notes (working reference) |
| `docs/`, `book.toml`      | The mdBook doc site source — narrative chapters + phase build log |
| `KICKOFF.md`              | The project's mission and learning-first working rules    |

---

0xin is a personal, learning-first project — built concept-by-concept with every
file and function understood rather than assembled. Its working rules live in
[`KICKOFF.md`](KICKOFF.md). No license yet!
