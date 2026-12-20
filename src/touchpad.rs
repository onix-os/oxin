//! Touchpad swipes, pinches and holds.
//!
//! Unlike the touchscreen (`touch`), there is no recognizer here: libinput
//! has already decided these fingers are a swipe or a pinch and counted
//! them, and wlr_cursor passes that on. This only adds up one gesture's
//! travel, classifies it once when it ends, and decides whose it was: a
//! gesture no binding wants goes to the focused client (a browser's
//! pinch-to-zoom), through the pointer-gestures global.
//!
//! A sideways swipe bound to switching workspaces doesn't wait for the end:
//! as soon as it is clearly sideways, the workspace it leads to follows the
//! fingers into view, and letting go past half-way switches to it, short of
//! that slides it back (`workspaces::swipe_start`).
//!
//! **Two fingers never arrive as a swipe.** libinput makes two fingers on a
//! touchpad scrolling (axis events), so swipes start at three fingers and
//! pinch is its own event type. That is why the triggers are their own
//! `pad-` family rather than the touchscreen's names.

use crate::cursor::Pointer;
use crate::{wl, wlr};
use std::os::raw::c_void;

// Trigger numbers (`config::GestureTrigger`).
const PAD_THREE_LEFT: u32 = 23;
const PAD_THREE_RIGHT: u32 = 24;
const PAD_THREE_UP: u32 = 25;
const PAD_THREE_DOWN: u32 = 26;
const PAD_PINCH_IN: u32 = 27;
const PAD_PINCH_OUT: u32 = 28;

/// Travel, in accumulated device units, before a swipe counts as deliberate
/// rather than a wobble while lifting the fingers. Generous on purpose: a
/// missed gesture is simply tried again, a spurious workspace switch isn't.
const SWIPE_MIN: f64 = 60.0;
/// How much one axis must dominate for the swipe to be along it. Below this
/// it was diagonal enough that guessing would be worse than ignoring it.
const AXIS_RATIO: f64 = 1.5;
/// Travel before a swipe is known to go sideways, and may start dragging a
/// workspace into view. Short, so it follows the fingers almost at once.
const DRAG_START: f64 = 20.0;
/// Travel that drags a workspace all the way in. Half of it switches.
const DRAG_FULL: f64 = 300.0;
/// Scale change either side of 1 before a pinch is a pinch.
const PINCH_IN: f64 = 0.8;
const PINCH_OUT: f64 = 1.25;

/// Whether the swipe in flight drags a workspace into view.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    /// Not far enough yet to tell which way it goes.
    Undecided,
    /// It does, for this trigger (left or right).
    On(u32),
    /// It doesn't: it runs its binding when it ends, if any.
    Off,
}

pub(crate) struct Touchpad {
    /// The pointer-gestures global unclaimed gestures go out through; null
    /// until `set_global`, and then nothing reaches clients.
    global: *mut wlr::wlr_pointer_gestures_v1,
    /// Whether the gesture in flight is the compositor's. Decided at begin:
    /// a gesture is ours or the client's for its whole life, never handed
    /// over halfway (a client would be left with a begin and no end).
    swipe_claimed: bool,
    pinch_claimed: bool,
    swipe: (f64, f64),
    drag: Drag,
    pinch_scale: f64,
}

impl Default for Touchpad {
    fn default() -> Self {
        Touchpad {
            global: std::ptr::null_mut(),
            swipe_claimed: false,
            pinch_claimed: false,
            swipe: (0.0, 0.0),
            drag: Drag::Undecided,
            pinch_scale: 1.0,
        }
    }
}

pub(crate) unsafe fn listen(cursor: *mut wlr::wlr_cursor, pointer: *mut c_void) {
    let events = &mut (*cursor).events;
    wl::listen(&mut events.swipe_begin, handle_swipe_begin, pointer);
    wl::listen(&mut events.swipe_update, handle_swipe_update, pointer);
    wl::listen(&mut events.swipe_end, handle_swipe_end, pointer);
    wl::listen(&mut events.pinch_begin, handle_pinch_begin, pointer);
    wl::listen(&mut events.pinch_update, handle_pinch_update, pointer);
    wl::listen(&mut events.pinch_end, handle_pinch_end, pointer);
    wl::listen(&mut events.hold_begin, handle_hold_begin, pointer);
    wl::listen(&mut events.hold_end, handle_hold_end, pointer);
}

/// Where gestures no binding claims go to clients.
pub(crate) unsafe fn set_global(
    cursor: *mut wlr::wlr_cursor,
    global: *mut wlr::wlr_pointer_gestures_v1,
) {
    (*crate::cursor::pointer(cursor)).touchpad.global = global;
}

/// The trigger a finished three-finger swipe of (dx, dy) is: left, right,
/// up or down, or none when it was too short or too diagonal to call.
fn swipe_trigger(dx: f64, dy: f64) -> Option<u32> {
    let (adx, ady) = (dx.abs(), dy.abs());
    if adx < SWIPE_MIN && ady < SWIPE_MIN {
        None
    } else if adx >= ady * AXIS_RATIO {
        Some(if dx < 0.0 {
            PAD_THREE_LEFT
        } else {
            PAD_THREE_RIGHT
        })
    } else if ady >= adx * AXIS_RATIO {
        Some(if dy < 0.0 {
            PAD_THREE_UP
        } else {
            PAD_THREE_DOWN
        })
    } else {
        None
    }
}

/// Which way a swipe that has travelled (dx, dy) so far goes, for dragging:
/// `Some(trigger)` once it is clearly left or right, `Some(None)` once it is
/// clearly something else, None while it can't be told yet.
fn sideways(dx: f64, dy: f64) -> Option<Option<u32>> {
    let (adx, ady) = (dx.abs(), dy.abs());
    if adx < DRAG_START && ady < DRAG_START {
        None
    } else if adx >= ady * AXIS_RATIO {
        Some(Some(if dx < 0.0 {
            PAD_THREE_LEFT
        } else {
            PAD_THREE_RIGHT
        }))
    } else if ady >= adx * AXIS_RATIO {
        Some(None)
    } else {
        None
    }
}

/// How far, 0 to 1, a sideways swipe for `trigger` that has travelled `dx`
/// has dragged its workspace in. Back past where it started is 0.
fn drag_progress(dx: f64, trigger: u32) -> f64 {
    let along = if trigger == PAD_THREE_LEFT { -dx } else { dx };
    (along / DRAG_FULL).clamp(0.0, 1.0)
}

/// The trigger a finished pinch at `scale` (relative to its start) is.
fn pinch_trigger(scale: f64) -> Option<u32> {
    if scale <= PINCH_IN {
        Some(PAD_PINCH_IN)
    } else if scale >= PINCH_OUT {
        Some(PAD_PINCH_OUT)
    } else {
        None
    }
}

unsafe fn bound(p: *mut Pointer, trigger: u32) -> bool {
    (*p).gesture_mask & (1 << trigger) != 0
}

unsafe fn fire(p: *mut Pointer, trigger: u32) {
    if bound(p, trigger) && !(*p).server.is_null() {
        crate::state::Server::with((*p).server, |server| crate::input::gesture(server, trigger));
    }
}

unsafe extern "C" fn handle_swipe_begin(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_pointer_swipe_begin_event);
    // A hand on the touchpad, as moving it is. Not a hold: a resting
    // finger or palm while typing would show the cursor.
    crate::cursor::used(p);
    // Claimed when anything it could turn out to be is bound.
    let claimed = e.fingers == 3
        && [
            PAD_THREE_LEFT,
            PAD_THREE_RIGHT,
            PAD_THREE_UP,
            PAD_THREE_DOWN,
        ]
        .iter()
        .any(|&t| bound(p, t));
    let pad = &mut (*p).touchpad;
    pad.swipe = (0.0, 0.0);
    pad.drag = Drag::Undecided;
    pad.swipe_claimed = claimed;
    if !claimed && !pad.global.is_null() {
        wlr::wlr_pointer_gestures_v1_send_swipe_begin(
            pad.global,
            (*p).seat,
            e.time_msec,
            e.fingers,
        );
    }
}

unsafe extern "C" fn handle_swipe_update(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_pointer_swipe_update_event);
    let pad = &mut (*p).touchpad;
    if pad.swipe_claimed {
        pad.swipe.0 += e.dx;
        pad.swipe.1 += e.dy;
        drag(p);
    } else if !pad.global.is_null() {
        wlr::wlr_pointer_gestures_v1_send_swipe_update(
            pad.global,
            (*p).seat,
            e.time_msec,
            e.dx,
            e.dy,
        );
    }
}

/// Drag a workspace along with a claimed swipe, once it is clearly a
/// sideways one bound to switching workspaces (`Drag`).
unsafe fn drag(p: *mut Pointer) {
    let server = (*p).server;
    if server.is_null() {
        return;
    }
    let pad = &mut (*p).touchpad;
    let (dx, dy) = pad.swipe;
    match pad.drag {
        Drag::Undecided => match sideways(dx, dy) {
            None => {}
            Some(None) => pad.drag = Drag::Off,
            Some(Some(trigger)) => {
                let started = bound(p, trigger)
                    && crate::state::Server::with(server, |server| {
                        match crate::input::gesture_action(server, trigger) {
                            Some(action) => crate::workspaces::swipe_start(server, &action),
                            None => false,
                        }
                    });
                (*p).touchpad.drag = if started {
                    Drag::On(trigger)
                } else {
                    Drag::Off
                };
                if started {
                    crate::state::Server::with(server, |server| {
                        crate::workspaces::swipe_move(server, drag_progress(dx, trigger))
                    });
                }
            }
        },
        Drag::On(trigger) => crate::state::Server::with(server, |server| {
            crate::workspaces::swipe_move(server, drag_progress(dx, trigger))
        }),
        Drag::Off => {}
    }
}

unsafe extern "C" fn handle_swipe_end(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_pointer_swipe_end_event);
    let pad = &mut (*p).touchpad;
    if !pad.swipe_claimed {
        if !pad.global.is_null() {
            wlr::wlr_pointer_gestures_v1_send_swipe_end(
                pad.global,
                (*p).seat,
                e.time_msec,
                e.cancelled,
            );
        }
        return;
    }
    pad.swipe_claimed = false;
    let (dx, dy) = pad.swipe;
    if let Drag::On(trigger) = std::mem::replace(&mut pad.drag, Drag::Undecided) {
        // Past half-way switches; short of it, or cancelled (a finger added
        // or lifted early), it goes back.
        let switch = !e.cancelled && drag_progress(dx, trigger) >= 0.5;
        if !(*p).server.is_null() {
            crate::state::Server::with((*p).server, |server| {
                crate::workspaces::swipe_end(server, switch)
            });
        }
        return;
    }
    if !e.cancelled {
        if let Some(trigger) = swipe_trigger(dx, dy) {
            fire(p, trigger);
        }
    }
}

unsafe extern "C" fn handle_pinch_begin(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_pointer_pinch_begin_event);
    crate::cursor::used(p);
    let claimed = bound(p, PAD_PINCH_IN) || bound(p, PAD_PINCH_OUT);
    let pad = &mut (*p).touchpad;
    pad.pinch_scale = 1.0;
    pad.pinch_claimed = claimed;
    if !claimed && !pad.global.is_null() {
        wlr::wlr_pointer_gestures_v1_send_pinch_begin(
            pad.global,
            (*p).seat,
            e.time_msec,
            e.fingers,
        );
    }
}

unsafe extern "C" fn handle_pinch_update(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_pointer_pinch_update_event);
    let pad = &mut (*p).touchpad;
    if pad.pinch_claimed {
        // The scale is relative to the begin, so the last one is the answer.
        pad.pinch_scale = e.scale;
    } else if !pad.global.is_null() {
        wlr::wlr_pointer_gestures_v1_send_pinch_update(
            pad.global,
            (*p).seat,
            e.time_msec,
            e.dx,
            e.dy,
            e.scale,
            e.rotation,
        );
    }
}

unsafe extern "C" fn handle_pinch_end(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_pointer_pinch_end_event);
    let pad = &mut (*p).touchpad;
    if !pad.pinch_claimed {
        if !pad.global.is_null() {
            wlr::wlr_pointer_gestures_v1_send_pinch_end(
                pad.global,
                (*p).seat,
                e.time_msec,
                e.cancelled,
            );
        }
        return;
    }
    pad.pinch_claimed = false;
    let scale = pad.pinch_scale;
    if !e.cancelled {
        if let Some(trigger) = pinch_trigger(scale) {
            fire(p, trigger);
        }
    }
}

// A hold has no trigger of its own, but clients that asked for gestures
// expect the pair libinput emits for a resting finger: always forwarded.

unsafe extern "C" fn handle_hold_begin(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_pointer_hold_begin_event);
    let global = (*p).touchpad.global;
    if !global.is_null() {
        wlr::wlr_pointer_gestures_v1_send_hold_begin(global, (*p).seat, e.time_msec, e.fingers);
    }
}

unsafe extern "C" fn handle_hold_end(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_pointer_hold_end_event);
    let global = (*p).touchpad.global;
    if !global.is_null() {
        wlr::wlr_pointer_gestures_v1_send_hold_end(global, (*p).seat, e.time_msec, e.cancelled);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swipes_along_one_axis() {
        assert_eq!(swipe_trigger(-200.0, 10.0), Some(PAD_THREE_LEFT));
        assert_eq!(swipe_trigger(200.0, -30.0), Some(PAD_THREE_RIGHT));
        assert_eq!(swipe_trigger(5.0, -150.0), Some(PAD_THREE_UP));
        assert_eq!(swipe_trigger(0.0, 61.0), Some(PAD_THREE_DOWN));
    }

    #[test]
    fn short_or_diagonal_swipes_are_nothing() {
        assert_eq!(swipe_trigger(59.0, 59.0), None);
        assert_eq!(swipe_trigger(-100.0, 100.0), None);
        // Just under the 1.5 ratio either way.
        assert_eq!(swipe_trigger(149.0, 100.0), None);
        assert_eq!(swipe_trigger(150.0, 100.0), Some(PAD_THREE_RIGHT));
    }

    #[test]
    fn a_swipe_drags_once_it_is_clearly_sideways() {
        assert_eq!(sideways(-10.0, 5.0), None);
        assert_eq!(sideways(-25.0, 5.0), Some(Some(PAD_THREE_LEFT)));
        assert_eq!(sideways(30.0, -10.0), Some(Some(PAD_THREE_RIGHT)));
        assert_eq!(sideways(5.0, 30.0), Some(None));
        // Diagonal: wait and see.
        assert_eq!(sideways(25.0, 25.0), None);
    }

    #[test]
    fn a_drag_goes_from_nothing_to_all_the_way_in() {
        assert_eq!(drag_progress(-150.0, PAD_THREE_LEFT), 0.5);
        assert_eq!(drag_progress(150.0, PAD_THREE_RIGHT), 0.5);
        assert_eq!(drag_progress(400.0, PAD_THREE_RIGHT), 1.0);
        // Back past where it started.
        assert_eq!(drag_progress(40.0, PAD_THREE_LEFT), 0.0);
    }

    #[test]
    fn pinches_past_the_thresholds() {
        assert_eq!(pinch_trigger(0.5), Some(PAD_PINCH_IN));
        assert_eq!(pinch_trigger(0.8), Some(PAD_PINCH_IN));
        assert_eq!(pinch_trigger(1.0), None);
        assert_eq!(pinch_trigger(1.24), None);
        assert_eq!(pinch_trigger(1.25), Some(PAD_PINCH_OUT));
    }
}
