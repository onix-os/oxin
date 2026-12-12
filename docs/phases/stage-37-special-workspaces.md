# Stage 37 — A Special Workspace per Monitor

**What it is.** Every monitor has a special workspace, like Hyprland's
`special` but one per monitor:

- `Mod + A` opens it over whatever the monitor shows, which stays in view
  behind it, dimmed. The same key closes it.
- `Mod + Shift + A` moves the focused window into it, or out of it, back to
  the workspace underneath.
- Switching the monitor to another workspace closes it.

**Gate:** *the `special` scenario passes on two monitors, on wlroots'
drawing and on our renderer. It checks that:*

- *opening the special dims what is behind it on that monitor only;*
- *a window opened while it is open goes into it, undimmed;*
- *closing it gives the window behind back its focus;*
- *moving a window in and out follows the window;*
- *`follow = false` leaves the special closed;*
- *a workspace switch closes it;*
- *`0xinctl workspaces` and `0xinctl windows` report it.*

*Unit tests cover the special's lifetime, and what happens to it when its
monitor is unplugged and plugged back in.*

## Settings

```lua
oxin.keys["MOD+a"]       = oxin.action.special                               -- built in
oxin.keys["MOD+SHIFT+a"] = oxin.action.move_to_special                       -- built in: follows
oxin.keys["MOD+CTRL+a"]  = oxin.action.move_to_special({ follow = false })   -- stays put
```

**Follow by default.** `move_to_special` follows the window by default, as
`move_to_workspace` does: the special opens when a window goes in and
closes when one comes out, so the window stays in view. With
`{ follow = false }`, the special stays as it is, and focus stays behind.
From a script, the same actions are `0xinctl dispatch special`,
`move_to_special` and `move_to_special follow=false`.

**A callable action.** `oxin.action.move_to_special` is a plain action that
can also be called with options. Every other action that takes options is a
function, but a function bound to a key would be a Lua binding that does
nothing. So `move_to_special` is the action itself, and calling it returns
the one that stays put.

## How it works

A special workspace is an ordinary `Workspace` with `special` set:

- **Number.** It is numbered from `SPECIAL_BASE` (just past the largest
  number a user can type), so no `workspace N` reaches it.
- **Owner.** Like any workspace, it belongs to one monitor by connector name;
  `workspaces::special_of` finds a monitor's.
- **Lifetime.** It is made when first opened or moved into
  (`ensure_special`), and dropped when empty and closed, like the others.
  An open one is never dropped.

So splitting, solo, floating, fullscreen, the window list, the animations
and `refresh` all work on it unchanged. What is new:

- **Open or closed is per output** (`Output::special_shown`).
  `workspaces::shown_on` gives what an output has on top: its special
  while open, else its workspace. `tiling::active_workspace` uses it, so
  while the special is open every action acts in it, and new windows open
  in it. `refresh` shows it and lays it out in the output's usable area,
  as the workspace under it.
- **It paints above the output's own windows.** Four scene layers sit above
  fullscreen windows and below overlay:
  - each output's dim rect (`Output::dim`, black at 30%, shown only while the
    special is open);
  - the special's tiled windows;
  - its floating windows;
  - its fullscreen windows.

  `toplevel::layer` picks a window's layer from its state and its
  workspace. `refresh` moves a window to the right layer whenever it changes,
  so a window moved in or out needs nothing more.
- **Switching closes it.** `workspaces::focus` closes the target monitor's
  special first, even when switching to the workspace already under it. So
  does a touchpad swipe as it starts.
- **Unplugging.** A monitor's workspaces go to another monitor
  (`move_to_output`). If that monitor has a special of its own, the
  arriving special's windows join it and the arriving one goes, so each
  monitor keeps one special and no window is out of reach. If it has none,
  the arriving special becomes its special. It goes back with the other
  workspaces when the first monitor is plugged in again.
- **Reporting.**
  - `0xinctl workspaces` adds a `special OUTPUT shown|hidden occupied|empty`
    line per output. Specials stay out of the `workspace N` lines, so a
    script reading numbers there still gets numbers.
  - `0xinctl windows` and the `openwindow` event show `special` where the
    number would be.
  - Lua's window record has `special = true` and no `workspace`.
  - The event stream sends `special>>shown OUTPUT` and `special>>hidden
    OUTPUT`.

## Tradeoffs

- **The dimmed windows can't be clicked.** The dim rect is a scene node
  over them, and wlroots' hit-testing stops at it. Clicking there does
  nothing; `Mod + A` closes the special. Bars dim too and can't be clicked
  while it is open.
- **Fixed dim.** 30% is fixed; a setting can come when someone wants
  another.
- **No animation of its own.** Opening and closing it is instant, though
  windows opening and closing inside it fade as anywhere else.
