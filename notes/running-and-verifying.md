# Running & verifying 0xin (verified 2026-06-20)

## Nested (fast dev loop)
- We run inside a Hyprland Wayland session, so `wlr_backend_autocreate` picks the
  **nested Wayland backend** with no extra config: it opens one output `WL-1` as a
  window (default 1280x720) on the host desktop.
- Command: `cargo nested` (alias for `cargo run`). Ctrl-C to quit.
- Render path confirmed: GLES2 renderer on Intel Iris Xe → GBM buffer (format XR24)
  → GL FBO → DMA-BUF imported into the parent compositor.

## Verifying the server with a client (Stage 1+)
- `main` opens a socket via `wl_display_add_socket_auto` and, if given argv,
  spawns that program with `WAYLAND_DISPLAY` set to our socket.
- One-command check: `cargo nested -- wayland-info` — the client connects and
  lists our globals (wl_shm, zwp_linux_dmabuf_v1, wl_compositor, wl_subcompositor,
  wl_data_device_manager). Its stdout interleaves with the wlroots debug log.
- Note: `wlr_compositor_create` makes only wl_compositor; wl_shm + linux-dmabuf
  come from `wlr_renderer_init_wl_display(renderer, display)`.
- Gotcha: real apps (e.g. `foot`) refuse to start without a `wl_seat` global
  ("no seats available") — we create a minimal one via `oxide_seat_create`.
- Gotcha: wlroots' xdg-shell header #includes `xdg-shell-protocol.h`, which is
  NOT a system header — build.rs generates it with `wayland-scanner` into OUT_DIR.
- Input verification: keys and pointer *can* be injected — see "Scripted
  headless checks" below. Typing into a real app is still best checked by hand:
  focus the nested 0xin window in the host, then type into foot.
- Nested keyboard caveat: the Wayland backend only receives keys when the host
  (Hyprland) gives the 0xin window focus.

## Config file (Lua)

- The config is `$XDG_CONFIG_HOME/0xin/init.lua` (else `~/.config/0xin/init.lua`),
  run by an embedded luna interpreter. `$OXIN_CONFIG` overrides with an exact
  path, for testing a config from the repo without touching `~/.config`.
- No file → built-in defaults. A config that raises → reported with file and line,
  then built-in defaults; 0xin always starts. `0xinctl config-error` repeats it.
- Assignments are staged and only adopted if the chunk reaches its end, so there is
  no half-applied config.
- Bindings are keyed by chord and merge with the built-in keymap; `= nil` removes
  one, including a default. `oxin.modifier` must be set before any `MOD+` chord —
  chords resolve `MOD` as they are written.
- `OXIN_MOD=alt` still overrides the modifier for nested dev (it is applied after
  the config, and the built-in keymap is generated against the final modifier).
- A runaway config (`while true do end`) is stopped by a fuel budget and a
  wall-clock deadline; it costs a stutter and a log line, not the session.
- Verify without a window: see `docs/running.md`. `print()` in a config lands on
  stderr as `0xin: lua: …`.
- Plugins: an ordered runtimepath (`/etc/xdg/0xin`, then the config dir), each with
  `plugin/` (auto-run, alphabetical), `lua/` (require only) and `after/plugin/`
  (last). `OXIN_NOPLUGIN=1` or `--noplugin` starts without them — the first thing to
  try when something misbehaves.
- See `init.lua.example` in the repo root for the full annotated example.

## Multi-output (Stage 6a)
- Each output (monitor) is tracked in Rust (`Server.outputs: Vec<Output>` with its
  layout box x/y/w/h + the workspace it shows). Tiling is per-output: `refresh()`
  hides windows whose workspace isn't displayed anywhere, then tiles each output's
  workspace within that output's box. New outputs grab the lowest free workspace.
- `switch_workspace` acts on `focused_output`; if the target is already on another
  monitor the two outputs *swap* workspaces (so no workspace shows on two monitors).
- Each output's background rect is positioned at its layout origin (the shim's
  `oxide_scene_add_output_background` now takes x,y) — without this a second
  output's background sits at 0,0 and its window renders black.
- Verify nested with two outputs: the Wayland backend honors `WLR_WL_OUTPUTS=2`,
  opening two host windows.
  `WLR_WL_OUTPUTS=2 OXIN_MOD=alt target/debug/0xin foot` →
  output 0 shows the foot tiled (ws1), output 1 shows the bare background (ws2).
  Log: two `output online @ X,Y WxH — workspace N` lines.
- Known gaps (full Stage 6, deferred): `focused_output` is always 0 (no
  focus-follows-monitor yet, so keyboard spawns land on the first monitor);
  no output *removal*/hotplug-unplug handling (don't unplug a monitor mid-session);
  no session/VT-switch handling (that's Stage 6b).

## Real hardware (TTY / DRM-KMS) — works as of 2026-06-20
- `wlr_backend_autocreate` picks the DRM/KMS backend on a bare TTY (no WAYLAND_DISPLAY).
- Recipe: log into a free VT, then
  `LIBSEAT_BACKEND=logind ~/proj/0xin/target/debug/0xin foot 2>~/0xin-tty.log`
  - `LIBSEAT_BACKEND=logind` because user isn't in the `seat` group (logind grants the
    active VT its devices). Two GPUs here: Intel `card1` (panel), discrete `card0`;
    prepend `WLR_DRM_DEVICES=/dev/dri/card1` if it picks the wrong one.
- **Single display works** (tile/focus/close/quit). Multi-output now tiles
  per-monitor (Stage 6a).
- **VT switching (Stage 6b):** `wlr_backend_autocreate` now hands us the
  `wlr_session`; `Ctrl+Alt+F1..F12` calls `wlr_session_change_vt` (handled in
  `handle_keybinding` before config binds; the shim no-ops it when nested). Test
  on a TTY: launch 0xin on VT5, press `Ctrl+Alt+F1` to jump back to Hyprland on
  tty1, then `Ctrl+Alt+F5` to return. Watch for a clean repaint on return — if it
  comes back black/frozen, we need session active-event handling (re-render outputs
  on resume), which is the planned follow-up.

## Headless verification recipe (for automated/agent checks)
Because a nested run opens a window on the host and then blocks in `wl_display_run`,
verify it like this:
```sh
target/debug/0xin >/tmp/0xin.log 2>&1 &   # launch, capture wlroots debug log
PID=$!; sleep 3
grim /tmp/0xin.png                            # screenshot the host screen (incl. our window)
kill $PID
```
Then read the PNG (our window is a solid-color rect) and grep the log for our
`println!` markers + `Allocated ... GBM buffer` / `DMA-BUF imported` lines.

- wlroots debug logging is on via `oxide_log_init()` → very verbose (the first
  ~450 lines are EGL/DMA-BUF format enumeration; the interesting events are at the end).
- A true headless backend run (`WLR_BACKENDS=headless`) creates **zero** outputs by
  default — needs `WLR_HEADLESS_OUTPUTS=N`. 0xin speaks screencopy now, so `grim`
  screenshots it directly: see the next section.

## Scripted headless checks (verified 2026-12-01)
The checks below are kept as scenarios: `tests/headless/run.sh [scenario ...]` runs
them all (or the named ones) and prints ok/FAIL per scenario; `GPU=1` adds the
renderer A/B, `OXIN_BIN=<build>` tests another build. Results and screenshots land in
`target/headless/<scenario>/`. The recipe they're built on:

0xin speaks screencopy and the virtual keyboard/pointer protocols, so a run can be
driven and checked with no screen at all:

- Start it headless with a *driver script* as argv; 0xin spawns it with
  `WAYLAND_DISPLAY` set, so everything the script runs talks to this 0xin:
  ```sh
  WAYLAND_DISPLAY= WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=2 WLR_RENDERER=pixman \
    OXIN_CONFIG=/tmp/test.lua timeout 90 target/debug/0xin ./drive.sh
  ```
  End the script with `0xinctl quit`. Outputs are 1280x720, placed left to right.
- Tools aren't installed on the host; take them from nixpkgs onto `PATH`:
  `nix build --no-link --print-out-paths nixpkgs#{foot,grim,wlrctl,wtype}`.
- **Keys:** set `oxin.virtual_keyboard_binds = true`, then `wtype -M logo -k h -m logo`.
  Hold the modifier with `-M logo`. `-P Super_L` presses a key that wtype's own
  minimal keymap doesn't map to Mod4, so 0xin never sees Super held (this is why an
  early Mod+drag test "failed").
- **Pointer:** `wlrctl pointer move DX DY` (relative; `move -5000 -5000` resets to
  the top-left). wlrctl can't hold a button. To press, drag and release, use
  `tools/vptr` (build line at the top of `tools/vptr.c`), for example
  `vptr p s 150 m 100 0 s 80 r` (`P`/`R` for the right button). Keep a press, its drag and its release in **one**
  vptr run. When the client exits, its device is destroyed and wlroots releases any
  held button.
- **What to check:**
  - Focus: give the test config pure, distinct border colours (`border_width = 6`,
    focused `{1,0,0}`, unfocused `{0,0,1}`). Screenshot with `grim -t ppm` and
    count red pixels per region of the screen.
  - The cursor image: `grim -c -g "X,Y 60x60"` includes it.
  - What a client was told: run it as `WAYLAND_DEBUG=1 foot 2> a.wl` and read its
    `wl_pointer` / `wl_keyboard` enter, leave, motion and button events.
- **Gotchas:**
  - `wait` in a driver also waits for the foot windows it spawned, and so blocks
    until the timeout.
  - Don't let two `wtype -M logo … -m logo` holds overlap. wlroots takes
    modifiers from whichever keyboard spoke last, so the first wtype's late
    release clears Super under the second one, and the Mod+click goes to the app.
  - A window that appears under a resting pointer has not been *entered*. A
    focus-follows-mouse test has to move the pointer into it.
- For a fix, also run the scenario with the fix switched off and see it fail.
  Otherwise a test that can't detect the bug looks the same as one that passes.
