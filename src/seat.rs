//! The seat: which surface has the keyboard.

use crate::wlr;
use std::ptr;

/// Give `surface` keyboard focus, telling it which keys and modifiers are
/// already held (so a Shift held while focus moves still counts).
pub(crate) unsafe fn keyboard_enter(seat: *mut wlr::wlr_seat, surface: *mut wlr::wlr_surface) {
    let keyboard = wlr::wlr_seat_get_keyboard(seat);
    if keyboard.is_null() {
        wlr::wlr_seat_keyboard_notify_enter(seat, surface, ptr::null(), 0, ptr::null());
    } else {
        wlr::wlr_seat_keyboard_notify_enter(
            seat,
            surface,
            (*keyboard).keycodes.as_ptr(),
            (*keyboard).num_keycodes,
            &(*keyboard).modifiers,
        );
    }
}

/// Give a window keyboard focus.
pub(crate) unsafe fn focus_toplevel(
    seat: *mut wlr::wlr_seat,
    toplevel: *mut wlr::wlr_xdg_toplevel,
) {
    keyboard_enter(seat, (*(*toplevel).base).surface);
}
