# Architecture: the two-plane split

0xin is really *two* systems layered on top of each other, with a hard rule
about who owns what — the same discipline the [Introduction](introduction.md)
described one level up, between 0xin and wlroots, repeats itself inside
0xin's own source tree.

## The ownership contract

- **Rust owns policy and flow.** Everything in `src/`: the window list, the
  tiling layout, workspaces, keybindings, config parsing, and the overall
  program flow — building the display/backend/renderer/allocator, wiring the
  scene graph, running the event loop. `Server` (the top-level state struct)
  lives in Rust and gets passed to C as an opaque `userdata` pointer.
- **What C is left is a shrinking shim.** `shim/` once held all the FFI
  awkwardness: wlroots' `wl_listener`/`wl_signal` glue, and anything that had
  to reach into a wlroots struct's fields. It is being moved to Rust a few
  files at a time; what remains (keyboard, pointer, touch) is declared in
  `shim/oxide_shim.h` and mirrored by `src/ffi.rs`.

Why there was a shim at all: bindgen, run with a narrow allowlist, emitted
most wlroots structs as opaque byte blobs, and wlroots signals you through
intrusive C lists (`wl_signal` + `wl_listener`, walked with
`wl_container_of`) that have no direct Rust form. So listener wiring and
struct field reads went through small C functions that handed Rust a plain
`(userdata, data)` callback or a plain value.

Neither holds any more:

1. **bindgen generates everything, with real layouts.** `build.rs`
   allowlists by pattern (`wlr_.*`, `wl_.*`, `xkb_.*`, plus the few libc
   pieces: signals, inotify), so Rust reads an output's `width`, a lock
   surface's `output` or a decoration's toplevel directly. The libc pieces
   come from the system headers rather than a crate, so the glibc desktop
   build and the musl phone build each get their own layout.
2. **Listeners are Rust** (`src/wl.rs`): a boxed `#[repr(C)]` struct with the
   `wl_listener` first, then a plain function and its userdata, as in
   `wl::listen(&mut (*seat).events.focus_change, handler, userdata)`.
   `wl::listen_once` is for destroy signals (the listener is gone before the
   handler runs), `wl::items` walks a `wl_list` the way C's
   `wl_list_for_each` does, and `wl::add_readable` / `wl::add_timer` cover
   event-loop sources.

Everything else (creating a `wlr_scene`, adding an output to a
`wlr_output_layout`) was always a plain function call, straight from Rust.

## bindgen and the shim, concretely

`build.rs` runs `bindgen` over `wrapper.h`, which includes each wlroots
header 0xin uses. The same `build.rs` generates the protocol headers that
wlroots' own headers `#include` (xdg-shell, wlr-output-power,
ext-image-copy-capture) with `wayland-scanner`, and compiles what is left of
`shim/*.c` with the `cc` crate.

The shim files left are one per concern (`shim/keyboard_seat.c`,
`shim/pointer.c`, `shim/pointer_gestures.c` and the touch files) plus
`shim/core.c`, the listener glue they share. Touch stays in C until it can
be tested on the phone.

xdg-shell and layer-shell are Rust: `src/xdg_shell.rs` has what 0xin reads
from wlroots' toplevels and how popups get scene nodes and stay on screen,
and `src/layer_shell.rs` places bars and lifts their menus above windows.

What 0xin draws into the scene itself is Rust too: `src/scene.rs` has the
solid rects and a `wlr_buffer` implementation for pixels made on the CPU
(the wallpaper, and the border corners `src/border.rs` draws).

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
| `src/wl.rs`              | Listening to wlroots signals; event-loop fd and timer sources       |
| `src/ffi.rs`             | `extern "C"` declarations for what is still in `shim/`              |
| `shim/*.c`, `shim/oxide_shim.h` | What is left of the C shim (being moved to Rust)            |
| `build.rs`, `wrapper.h`  | The FFI pipeline: pkg-config, wayland-scanner, cc, bindgen          |

This division isn't fixed in stone — it's a rule of thumb refined while
building each stage, not a spec written up front. See the [build
phases](phases/README.md) for how it was actually arrived at.
