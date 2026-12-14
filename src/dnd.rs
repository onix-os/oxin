//! Drag-and-drop between and within apps (`wl_data_device`): a browser tab
//! dragged along its tab bar or out into a window of its own, a file dropped
//! on another app, selected text. An app asks to start a drag from a button
//! press or a touch it was given; 0xin checks that it was, and wlroots runs
//! the drag from there: which surface it is over, the offers, the drop.
//! 0xin draws the icon the app gives under the pointer or the finger, above
//! everything but the lock screen.
//!
//! The pointer goes through `cursor` as ever: with wlroots' drag grab on,
//! entering a surface offers it the drag rather than the pointer, and the
//! release drops (see `cursor::process_motion`). A drag also holds the
//! keyboard, so keys go nowhere until it ends; focus still moves
//! (`seat::keyboard_enter`), to a workspace switched to on the way, say.

use crate::cursor::{self, Pointer};
use crate::{touch, wl, wlr};
use std::os::raw::c_void;
use std::ptr;

/// Drag-and-drop's part of the pointer state.
pub(crate) struct Dnd {
    /// Where drag icons go: over everything but the lock screen.
    icons: *mut wlr::wlr_scene_tree,
    /// The icon of the drag under way, if it has one. wlroots destroys it
    /// with the drag.
    icon: *mut wlr::wlr_scene_tree,
    /// A touch drag's finger is over no surface: lifted there, the drag
    /// drops nothing.
    over_nothing: bool,
}

impl Dnd {
    pub(crate) const fn new() -> Self {
        Dnd {
            icons: ptr::null_mut(),
            icon: ptr::null_mut(),
            over_nothing: false,
        }
    }
}

/// Take drags on `cursor`'s seat, their icons drawn in `icons`.
pub(crate) unsafe fn setup(cursor: *mut wlr::wlr_cursor, icons: *mut wlr::wlr_scene_tree) {
    let p = cursor::pointer(cursor);
    (*p).dnd.icons = icons;
    let seat = (*p).seat;
    let ud = p as *mut c_void;
    wl::listen(
        &mut (*seat).events.request_start_drag,
        handle_request_start_drag,
        ud,
    );
    wl::listen(&mut (*seat).events.start_drag, handle_start_drag, ud);
}

/// The drag under way on `seat`, if any.
unsafe fn drag(seat: *mut wlr::wlr_seat) -> Option<*mut wlr::wlr_drag> {
    let drag = (*seat).drag;
    (!drag.is_null()).then_some(drag)
}

/// Whether `drag` is carried by a finger rather than the pointer.
unsafe fn by_touch(drag: *mut wlr::wlr_drag) -> bool {
    (*drag).grab_type == wlr::wlr_drag_grab_type_WLR_DRAG_GRAB_KEYBOARD_TOUCH
}

/// An app asks to start a drag. Only from the button press or touch it was
/// given: the one button down, or the one finger, on the surface it drags
/// from (as the protocol asks). Anything else is refused, and the app told
/// so (`wl_data_source.cancelled`).
unsafe extern "C" fn handle_request_start_drag(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_seat_request_start_drag_event);
    let seat = (*p).seat;
    if wlr::wlr_seat_validate_pointer_grab_serial(seat, e.origin, e.serial) {
        wlr::wlr_seat_start_pointer_drag(seat, e.drag, e.serial);
        // Over whatever is under the pointer from the start, not only once
        // it moves: the app dragged from, usually.
        cursor::drag_enter(p);
        return;
    }
    let mut point = ptr::null_mut();
    if wlr::wlr_seat_validate_touch_grab_serial(seat, e.origin, e.serial, &mut point) {
        wlr::wlr_seat_start_touch_drag(seat, e.drag, e.serial, point);
        return;
    }
    eprintln!("0xin: drag refused: not from a press or touch the app was given");
    wlr::wlr_data_source_destroy((*e.drag).source);
}

/// A drag has started: draw its icon, if it has one, where it is.
unsafe extern "C" fn handle_start_drag(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let drag = data as *mut wlr::wlr_drag;
    // wlroots asserts nothing still listens once the drag is destroyed:
    // this goes before it runs.
    wl::listen_once(&mut (*drag).events.destroy, handle_drag_destroy, userdata);
    let icon = (*drag).icon;
    if icon.is_null() || (*p).dnd.icons.is_null() {
        return;
    }
    let tree = wlr::wlr_scene_drag_icon_create((*p).dnd.icons, icon);
    if tree.is_null() {
        return;
    }
    (*p).dnd.icon = tree;
    wl::listen_once(
        &mut (*tree).node.events.destroy,
        handle_icon_destroy,
        userdata,
    );
    let at = if by_touch(drag) {
        touch::layout_position(p, (*drag).touch_id)
    } else {
        Some(((*(*p).cursor).x, (*(*p).cursor).y))
    };
    if let Some((x, y)) = at {
        place_icon(p, x, y);
    }
}

unsafe extern "C" fn handle_icon_destroy(userdata: *mut c_void, _data: *mut c_void) {
    (*(userdata as *mut Pointer)).dnd.icon = ptr::null_mut();
}

unsafe extern "C" fn handle_drag_destroy(userdata: *mut c_void, _data: *mut c_void) {
    (*(userdata as *mut Pointer)).dnd.over_nothing = false;
}

/// The icon's top left at layout (x, y); the app's own offset (a tab held
/// by its middle) is on top of that.
unsafe fn place_icon(p: *mut Pointer, x: f64, y: f64) {
    if !(*p).dnd.icon.is_null() {
        wlr::wlr_scene_node_set_position(
            &mut (*(*p).dnd.icon).node,
            x.round() as i32,
            y.round() as i32,
        );
    }
}

/// The pointer moved: a drag it carries brings its icon along.
pub(crate) unsafe fn pointer_moved(p: *mut Pointer) {
    if drag((*p).seat).is_some_and(|d| !by_touch(d)) {
        place_icon(p, (*(*p).cursor).x, (*(*p).cursor).y);
    }
}

/// Finger `touch_id` moved to layout (`lx`, `ly`). When it carries the drag,
/// the drag goes to the surface under it now, as the pointer's does (a touch
/// point otherwise stays with the surface it went down on), and true: that
/// is all the motion is for.
pub(crate) unsafe fn touch_moved(
    p: *mut Pointer,
    touch_id: i32,
    time: u32,
    lx: f64,
    ly: f64,
) -> bool {
    let seat = (*p).seat;
    if !drag(seat).is_some_and(|d| by_touch(d) && (*d).touch_id == touch_id) {
        return false;
    }
    place_icon(p, lx, ly);
    match cursor::surface_at(p, lx, ly) {
        Some((surface, sx, sy)) => {
            (*p).dnd.over_nothing = false;
            wlr::wlr_seat_touch_point_focus(seat, surface, time, touch_id, sx, sy);
            wlr::wlr_seat_touch_notify_motion(seat, time, touch_id, sx, sy);
        }
        // wlroots can't take a touch drag off a surface: note it, so the
        // drop doesn't land on the last one (`touch_lifting`).
        None => (*p).dnd.over_nothing = true,
    }
    true
}

/// Finger `touch_id` is lifting. A drag it carries over no surface ends
/// without a drop.
pub(crate) unsafe fn touch_lifting(p: *mut Pointer, touch_id: i32) {
    let seat = (*p).seat;
    if (*p).dnd.over_nothing && drag(seat).is_some_and(|d| by_touch(d) && (*d).touch_id == touch_id)
    {
        cancel(seat);
    }
}

/// End the drag under way on `seat`, if any, without a drop: the app it
/// came from is told it was cancelled.
pub(crate) unsafe fn cancel(seat: *mut wlr::wlr_seat) {
    let Some(drag) = drag(seat) else {
        return;
    };
    if (*drag).source.is_null() {
        // A drag inside one app, with no data to offer: ending the grab
        // ends it.
        wlr::wlr_seat_keyboard_end_grab(seat);
    } else {
        wlr::wlr_data_source_destroy((*drag).source);
    }
}
