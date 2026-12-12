# Stage 35 — One Borrow of the Server

**What it is.** No handler borrows the `Server` while another one already
holds it. Debug builds check this on every borrow and abort with both places
if it happens, and the headless suite runs a debug build.

**Gate:** *every headless scenario passes on a debug build, where a second
borrow aborts. The first run with that check, on the code before this stage,
failed 30 of the 31 scenarios.*

## Why

Every handler wlroots calls reaches the `Server` through a raw pointer, its
listener's userdata, and turns it into a `&mut Server`. That is fine while
handlers run one at a time, straight from the event loop. But some wlroots
calls emit a signal into 0xin before they return, so a handler can run in the
middle of 0xin's own code. That code still holds its `&mut Server`, and the
handler makes a second one.

Rust promises the compiler that a `&mut` is the only way to its value. With
two, the compiler may keep a field in a register across the wlroots call, or
move a store past it, and never see what the handler did. Nothing had visibly
broken yet. Animations would change that: their state changes every frame
and is read from many places, which is exactly where a stale value would
show.

## How it went

1. **A tripwire first.** Every place that turned a pointer into a `&mut
   Server` now goes through `Server::enter` (or `Server::with`, when the
   borrow should end with one call). About 40 of them. In debug builds it
   records where the borrow was taken and aborts if a second one starts while
   it's live. The suite's first run with it found what reading the code had
   only guessed at.
2. **Focus.** Moving keyboard focus emits the seat's `focus_change` from
   inside `wlr_seat_keyboard_notify_enter`, and two handlers listen: the one
   repainting borders, and text input's. Both now queue their work on a new
   `crate::later`, which runs it when the event loop is idle, after the
   current event. Mapping a window tripped this in every scenario. What has
   to know the focused window *now*, such as whether keys pass through,
   reads it from the seat (`toplevel::focused_window`) instead of the
   border's bookkeeping, which catches up a moment later.
3. **Warps.** Warping the cursor (a workspace switch, a window moving under
   it) re-checks what is under it, and that path went through the pointer
   grab's motion, which borrows the `Server`. The code that warped still held
   it. The cursor now keeps its own copy of whether a grab is on
   (`input::set_grab` keeps it right). Only a hand movement moves a grabbed
   window; a warp during a grab leaves it alone.
4. **Outputs from the control socket.** `0xinctl headless-output add` and
   `remove` made wlroots emit `new_output` or the output's `destroy` while the
   control handler held the `Server`. The request is now checked with the
   `Server` borrowed and carried out after (`control::respond`). An unplugged
   output's layer surfaces get the same treatment: they're closed before the
   output's destroy handler takes its borrow, because closing one runs its
   own unmap and destroy handlers. That one came from a crash fix a day
   earlier (layer surfaces dangling on an unplugged output).
5. **The texture cache.** The renderer's textures for 0xin's own buffers are
   dropped when a buffer is destroyed, which happens inside whatever code let
   go of it. The cache was part of the `Server`, so its handler made a second
   `&mut` to part of it. The tripwire can't see this one, because the handler
   reached the cache through a pointer of its own. The cache is now an
   allocation of its own.

The rule this leaves is in [Architecture](../architecture.md#one-borrow-of-the-server-at-a-time).

## Tradeoffs

- **Border colours follow focus a moment later.** The repaint waits for the
  event that moved focus to end, so it's done before the next frame is drawn
  but not the instant `wlr_seat_keyboard_notify_enter` returns. Nothing reads
  `Server::focused_tl` in between, except the destroy path, which clears it
  itself as before.
- **Only what the suite runs is checked.** The tripwire catches a second
  borrow when it happens, not when it could. The touch paths (no virtual
  touch device), a real VT switch and a real monitor unplug only run on
  hardware, as before.
- **Release builds check nothing.** The check is a thread-local and two
  branches per borrow, kept out of release builds on principle rather than
  for its cost.
