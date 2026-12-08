# Stage 34 — All Rust

**What it is.** 0xin has no C of its own any more. The C shim between Rust
and wlroots (`shim/`, about 4,900 lines in 18 files) moved to Rust in six
steps, each one commit that left 0xin working, and is gone with its
`extern "C"` declarations (`src/ffi.rs`) and the `cc` build step. wlroots is
used straight from Rust.

**Gate:** *Every headless scenario passes before and after each step, and
0xin's frames on the GPU are the same pixel for pixel, rounded border corners
at scale 1 and 1.5 included. Touchpad swipes and pinches work on the laptop.
Touch is ported but only checked on the phone later.*

## Why

The shim existed because of how bindgen was first used: with a short
allowlist it saw most wlroots structs as opaque bytes, and wlroots signals
you through intrusive C lists (`wl_signal`, `wl_listener`,
`wl_container_of`) with no direct Rust form. So every field read and every
listener went through a small C function. Two languages meant every feature
was written twice, half of it as glue, and the animations to come would have
had to reach into both.

Neither reason holds: bindgen can generate all of wlroots with real struct
layouts, and a Rust listener is a few lines.

## How it went

0. **A test suite first** (`tests/headless/`): scenarios that drive a headless
   0xin with injected keys and pointer and check screenshots and client logs.
   Run on the old code, it was the baseline every step had to match.
1. **Listener glue and core helpers** (`src/wl.rs`): `wl::listen`,
   `listen_once` for destroy signals, `items` for walking a `wl_list`, fd and
   timer sources. bindgen switched to pattern allowlists (`wlr_.*`, `wl_.*`,
   `xkb_.*`), and the few libc pieces (signals, inotify, the clock) come from
   the system headers, so glibc and the phone's musl each get their own
   layout. No new crates.
2. **Small protocols:** config watching (the inotify record parsing is
   unit-tested), output power, decorations, remote access, shortcuts inhibit,
   the lock screen, text input.
3. **Outputs and borders:** `src/scene.rs` holds the solid rects and a
   `wlr_buffer` implementation for pixels made on the CPU; the border corner
   drawing in `src/border.rs` was checked byte for byte against the C.
4. **xdg-shell and layer-shell:** `src/xdg_shell.rs` (toplevels, popups and
   keeping them on screen), `src/layer_shell.rs` (bars, and lifting their
   menus above windows).
5. **Keyboard, pointer, touchpad and touch:** `src/seat.rs`,
   `src/cursor.rs`, `src/touchpad.rs`, `src/touch.rs`. The gesture maths
   (swipe directions, steps, hit zones, pinch and swipe classification) are
   pure functions with unit tests.

Each step added scenarios for what it touched that the suite didn't cover
yet, and each new scenario was also run on the old binary, so it tests the
behaviour rather than the new code: `protocols` (the on-screen keyboard, the
clipboard without focus, screen capture, output power, reload on save, a
window asking for all keys), `layer-popup` (bar menus), `signals`, `popup`.

## How it's wired

- Most handlers get the `Server` as their userdata, as the C callbacks did.
- Input is the exception: the cursor exists before the `Server`, so its state
  (`cursor::Pointer`, with the touch and touchpad state inside) hangs off
  `wlr_cursor.data` and gets the `Server` from `cursor::connect`. It is only
  used through its raw pointer: a grab or a gesture runs policy code that can
  come straight back into the cursor (a re-tile rebases it), and a `&mut` held
  across that would be two at once.
- Gesture triggers keep their numbers (`config::GestureTrigger`), so the bit
  mask the config builds is unchanged.

## Tradeoffs

- **Touch is untested.** wlroots has no virtual touch device, so the
  touchscreen code could only be ported carefully and unit-tested; it gets
  tried on the phone.
- **The musl build** is only built in CI (Alpine on arm64).
- Fixed on the way: locking the screen during an undecided two-finger touch
  left the pair pointing at freed touch points in the C.
