//! Touchpad swipes, pinches and holds.
//!
//! Unlike the touchscreen (`touch`), there is no recognizer here: libinput
//! has already decided these fingers are a swipe or a pinch and counted
//! them, and wlr_cursor passes that on. This only adds up one gesture's
//! travel, classifies it once when it ends, and decides whose it was: a
//! gesture no binding wants goes to the focused client (a browser's
//! pinch-to-zoom), through the pointer-gestures global.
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
/// Scale change either side of 1 before a pinch is a pinch.
const PINCH_IN: f64 = 0.8;
const PINCH_OUT: f64 = 1.25;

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
    pinch_scale: f64,
}

impl Default for Touchpad {
    fn default() -> Self {
        Touchpad {
            global: std::ptr::null_mut(),
            swipe_claimed: false,
            pinch_claimed: false,
            swipe: (0.0, 0.0),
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
    if !e.cancelled {
        if let Some(trigger) = swipe_trigger(dx, dy) {
            fire(p, trigger);
        }
    }
}

unsafe extern "C" fn handle_pinch_begin(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_pointer_pinch_begin_event);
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
    fn pinches_past_the_thresholds() {
        assert_eq!(pinch_trigger(0.5), Some(PAD_PINCH_IN));
        assert_eq!(pinch_trigger(0.8), Some(PAD_PINCH_IN));
        assert_eq!(pinch_trigger(1.0), None);
        assert_eq!(pinch_trigger(1.24), None);
        assert_eq!(pinch_trigger(1.25), Some(PAD_PINCH_OUT));
    }
}
