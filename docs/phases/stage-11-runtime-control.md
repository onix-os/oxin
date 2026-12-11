# Stage 11 — Runtime Control

**What it is.** A control socket (IPC): query the compositor's state and
drive it from outside — scripts, status bars, one-off shell commands —
without everything having to be a keybinding.

**Why it matters.** Keybindings cover interactive use; a socket covers
everything else: a bar showing the active workspace, scripted window
arrangements, toggling settings without editing the config and restarting.
It's also the natural place for a `0xinctl`-style command tool.

**Deliverable** (from `KICKOFF.md`): *a shell script lists windows and
switches workspaces without touching a keybinding.*

**Gate:** *`tests/headless/scenarios/runtime-control.sh` opens windows on
two workspaces, lists them with `0xinctl windows`, switches workspaces with
`0xinctl dispatch`, finds a window's workspace by its app_id in that list and
goes there, makes a window fullscreen, and moves one away without following
it. All of it is checked against the list and `0xinctl workspaces`, and an
action that doesn't exist is refused with exit status 1. The same script
fails on the build before this stage.*

## How it grew

The socket came long before the stage was finished. Each piece arrived when
something needed it:

- [Stage 20](stage-20-internal-wallpaper.md): the socket itself and
  `0xinctl wallpaper`.
- Later: `quit`, `scratchpad NAME`, `rotate`, and `headless-output` for
  testing monitor hotplug.
- [Stage 31](stage-31-live-reload.md): `reload` and `config-error`.
- [Stage 32](stage-32-hyprland-workspaces.md): `workspaces`, for bars, and
  a second socket that pushes events (`0xinctl events`).

What was still missing was the deliverable: there was no way to list windows,
and no way to switch workspaces or do anything else a key does.

## The two commands

**`0xinctl windows`** prints one line per window, in the style of
`workspaces`:

```
ok
window 1 tiled unfocused firefox Mozilla Firefox
window 2 floating focused pavucontrol Volume Control
```

- **Workspace:** 1-based, or `-` for a hidden scratchpad, which is on no
  workspace.
- **State:** `tiled`, `floating`, `fullscreen` or `hidden`.
- **Focus:** whether it has keyboard focus.
- **app_id:** `-` if the app set none, with any whitespace turned into `_` so
  it stays one word.
- **Title:** the rest of the line, with line breaks turned into spaces.

So `awk '$5 == "firefox"'` finds a window, and fields never shift.

**`0xinctl dispatch ACTION [ARGUMENT...]`** runs any built-in action. It uses
the name and argument that `oxin.action` uses, and reaches the same
`keybindings::dispatch_action` that keys, gestures and holds already go
through, so a script does exactly what a key would:

```sh
0xinctl dispatch workspace 3
0xinctl dispatch move_to_workspace 2 follow=false
```

## One vocabulary

The action names lived in `src/lua/action.rs`, as a table only Lua could read.
`src/config/` is where design.md puts "the vocabulary … the name resolution
the two share", so the table now lives in `src/config/names.rs`, together with:

- the direction names;
- the 1-based workspace number check;
- `parse_action`, which reads `workspace 3` or `focus left` from a line.

`oxin.action` reads the same table, so an action added there exists in both
places, with the same name and the same limits. `0xinctl` itself doesn't know
any action names: it sends everything after `dispatch` and prints the
compositor's answer. So the tool can never disagree with the compositor about
what exists.

## Tradeoffs

- **The wire is still one line per connection, answered once.** That is
  enough for a shell script, and `events` covers watching. Length-prefixed
  framing (design.md's idea) waits until a client needs more.
- **Windows have no IDs.** A script finds a window by app_id or title, and
  `dispatch` acts on the focused one, as a key does. A stable ID would also
  have to appear in the `openwindow`/`closewindow` events, and changing their
  format can wait for a reason.
- **Read-only while locked, by design.** `workspaces` and `windows` still
  answer, as `workspaces` always did. `dispatch`, like every command that
  changes something, is refused.
