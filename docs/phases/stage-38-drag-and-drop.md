# Stage 38 — Drag and Drop

**What it is.** Apps can drag things to each other and within themselves:
a browser tab along its tab bar, or out into a window of its own; a file
onto another app; selected text. 0xin already offered the protocol for this,
`wl_data_device`, because the clipboard uses it. But it never took a drag:
an app's request to start one went unanswered, so nothing ever lifted.

**Gate:** *the `dnd` scenario passes on wlroots' drawing and on our
renderer. It uses a test client, `tools/dnd.c`, that drags its own name and
accepts drops, and checks that:*

- *the app's icon follows the pointer mid-drag;*
- *a drop on another window brings the text across, and the source hears
  that it finished;*
- *a workspace switched to mid-drag gets the keyboard, and the drop lands
  there;*
- *a drag asked for without a press is refused;*
- *locking the screen ends a drag at once.*

*On the last stage's build, all but the two keyboard checks fail. Without
the focus change in `seat::keyboard_enter`, the key goes to the window left
behind. Without the lock's cancel, the drag is still going under the lock.*

## How it works

The code is in `src/dnd.rs`. wlroots runs the drag itself. While a drag
holds the pointer, entering a surface offers it the drag
(`wl_data_device.enter`) instead of the pointer, and motion goes with it.
Letting go of the button drops it there, or cancels it when nothing there
accepts. What the compositor has to do is the rest:

- **Take the request.** An app asks with the serial of the press or touch
  it drags from. `request_start_drag` checks that against the seat: one
  button down, on the surface the drag comes from
  (`wlr_seat_validate_pointer_grab_serial`), or one finger. The drag then
  starts on the pointer or on that finger. Anything else is refused. The
  app's data source is destroyed, which tells the app the drag was
  cancelled.
- **The pointer.** A held button keeps the pointer on the surface it was
  pressed on, as an implicit grab. `cursor::process_motion` already let
  wlroots' own grabs through that, and a drag is one. So every motion
  enters what is under the cursor, as when no button is held, and the drag
  goes there. Over the bare background the drag leaves the window it was
  over. As soon as the drag starts, it is offered to what is under the
  pointer (`cursor::drag_enter`), rather than on the next motion.
- **A finger.** A touch point stays with the surface it went down on. While
  a finger carries a drag, `touch` hands its motion to `dnd::touch_moved`,
  which moves the point onto the surface under the finger. wlroots can't
  take a touch drag off a surface, so over the bare background `dnd` notes
  that, and lifting there ends the drag without a drop.
- **The icon.** The app may give a surface to show under the pointer:
  Firefox's is the tab. It is drawn in a scene tree of its own, over
  everything but the lock screen (`wlr_scene_drag_icon_create`, which
  follows the app's own offset). It moves with every pointer or finger
  motion, and wlroots destroys it with the drag. Its input region is empty,
  so it never hides what is under it from the drag.
- **The keyboard.** wlroots' drag holds the keyboard too. Keys go nowhere
  until the drop (bindings still run, as they come first), and it drops
  focus changes. A workspace switched to on the way, to drop there, would
  then not get the keyboard once the drag is over. Focus would stay with
  the window left behind on the other workspace. So while a drag is under
  way, `seat::keyboard_enter` moves focus past its hold
  (`wlr_seat_keyboard_enter`, which ignores grabs, as
  `wlr_seat_keyboard_clear_focus` already does).
- **The lock.** Locking the screen ends any drag (`dnd::cancel`) and drops
  nothing, as it ends 0xin's own grabs.

## Tradeoffs

- **The arrow while dragging.** The cursor stays the arrow throughout. An
  app can't set it during a drag, because the drag has taken the pointer,
  and 0xin shows no copy, move or no-drop cursors. The app's icon shows
  what is being dragged.
- **No keys during a drag**, as in wlroots, so Escape doesn't cancel one.
  Letting go over something that doesn't accept the drag, or over the
  background, cancels it.
- **Touch drags are untested on a touchscreen.** The headless backend has
  no touch device. The request check and the drag's motion are shared with
  the pointer, which is tested. The finger's part follows wlroots'
  touch-drag API, and like the rest of touch, waits for the phone.
- **No drag-and-drop with X11 apps.** There is no Xwayland yet.
