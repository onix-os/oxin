# Architecture: the two-plane split

0xin is really *two* systems layered on top of each other, with a hard rule
about who owns what — the same discipline the [Introduction](introduction.md)
described one level up, between 0xin and wlroots, repeats itself inside
0xin's own source tree.

## The ownership contract

- **0xin is Rust, and wlroots does the mechanism.** Everything in `src/`:
  the window list, the tiling layout, workspaces, keybindings, config, input
  handling, and the program flow (building the display, backend, renderer
  and allocator, wiring the scene graph, running the event loop). There is
  no C of 0xin's own: wlroots is used straight from Rust.

Until 2026-12 there was a C shim (`shim/`) between the two. bindgen, run
with a narrow allowlist, emitted most wlroots structs as opaque byte blobs,
and wlroots signals you through intrusive C lists (`wl_signal` +
`wl_listener`, walked with `wl_container_of`) that have no direct Rust form.
So listener wiring and struct field reads went through small C functions
that handed Rust a plain `(userdata, data)` callback or a plain value.

Neither holds any more:

1. **bindgen generates everything, with real layouts.** `build.rs`
   allowlists by pattern (`wlr_.*`, `wl_.*`, `xkb_.*`, plus the few libc
   pieces: signals, inotify, the clock), so Rust reads an output's `width`,
   a lock surface's `output` or a decoration's toplevel directly. The libc
   pieces come from the system headers rather than a crate, so the glibc
   desktop build and the musl phone build each get their own layout.
2. **Listeners are Rust** (`src/wl.rs`): a boxed `#[repr(C)]` struct with the
   `wl_listener` first, then a plain function and its userdata, as in
   `wl::listen(&mut (*seat).events.focus_change, handler, userdata)`.
   `wl::listen_once` is for destroy signals (the listener is gone before the
   handler runs), `wl::items` walks a `wl_list` the way C's
   `wl_list_for_each` does, and `wl::add_readable` / `wl::add_timer` cover
   event-loop sources.

Everything else (creating a `wlr_scene`, adding an output to a
`wlr_output_layout`) was always a plain function call, straight from Rust.

## bindgen, concretely

`build.rs` runs `bindgen` over `wrapper.h`, which includes each wlroots
header 0xin uses. The same `build.rs` generates the protocol headers that
wlroots' own headers `#include` (xdg-shell, wlr-output-power,
ext-image-copy-capture) with `wayland-scanner`.

Most handlers get the `Server` as their userdata and rebuild `&mut Server`
from it, as the C callbacks did. Input is the exception: the cursor is made
before the `Server` exists, so its state (`cursor::Pointer`, with the touch
and touchpad state inside) hangs off `wlr_cursor.data` and is handed the
`Server` once there is one (`cursor::connect`). That state is only ever used
through its raw pointer: a grab or a gesture runs policy code that can come
straight back into the cursor (a re-tile rebases it), and a `&mut` held
across that would be two at once.

Where things are: `src/xdg_shell.rs` has what 0xin reads from wlroots'
toplevels and how popups get scene nodes and stay on screen;
`src/layer_shell.rs` places bars and lifts their menus above windows;
`src/scene.rs` has the solid rects and a `wlr_buffer` for pixels made on the
CPU (the wallpaper, and the border corners `src/border.rs` draws);
`src/seat.rs` the keyboards and the clipboard; `src/cursor.rs`,
`src/touchpad.rs` and `src/touch.rs` pointer, touchpad and touchscreen
input, gestures included.

## Where this shows up in the tree

| Path                    | What it is                                                         |
| ------------------------ | ------------------------------------------------------------------ |
| `src/main.rs`            | Orchestration: builds the compositor, runs the event loop          |
| `src/state.rs`           | `Server`, `Output`, `Toplevel`, `Workspace` — the Rust-owned state  |
| `src/config/`            | Config vocabulary, built-in keymap, modifier/key name resolution    |
| `src/lua/`               | The embedded Lua layer: VM, `oxin` module, registrars, events, plugins |
| `src/layout.rs`          | The split tree (`Node`) and its pure operations — insert/remove/resize |
| `src/tiling.rs`          | Tiling orchestration: syncs the tree to live state, directional focus/move, layer arrangement |
| `src/output.rs`, `input.rs`, `toplevel.rs`, `layer_shell.rs`, `keybindings.rs`, … | Per-concern policy modules, and one per protocol (`session_lock.rs`, `text_input.rs`, `decoration.rs`, …) |
| `src/seat.rs`, `cursor.rs`, `touchpad.rs`, `touch.rs` | Keyboards, pointer, touchpad and touchscreen input, gestures included |
| `src/wl.rs`              | Listening to wlroots signals; event-loop fd and timer sources       |
| `build.rs`, `wrapper.h`  | The FFI pipeline: pkg-config, wayland-scanner, bindgen              |

This division isn't fixed in stone — it's a rule of thumb refined while
building each stage, not a spec written up front. See the [build
phases](phases/README.md) for how it was actually arrived at.
