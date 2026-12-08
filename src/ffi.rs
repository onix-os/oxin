//! Raw declarations for the functions implemented in `shim/oxide_shim.c`.
//!
//! Every other module reaches wlroots through these — nothing here has logic
//! of its own, it's the FFI boundary.

use crate::wlr;
use std::os::raw::{c_char, c_void};

/// Type of the callbacks our C shim invokes: (userdata, signal-data).
pub(crate) type ShimCallback = unsafe extern "C" fn(*mut c_void, *mut c_void);

/// Keybinding callback: (userdata, keysym, modifiers, pressed, is_virtual)
/// -> consumed?
pub(crate) type KeyCallback = unsafe extern "C" fn(*mut c_void, u32, u32, bool, bool) -> bool;

/// Pointer-grab button callback: (userdata, clicked root wlr_surface — NULL
/// on release, button, modifiers, pressed, cursor x, cursor y) -> did a grab
/// start/end (consume the event)?
pub(crate) type GrabButtonCallback =
    unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32, bool, f64, f64) -> bool;

/// Pointer-grab motion callback: (userdata, cursor x, cursor y) -> is a grab
/// active (it handled the motion)?
pub(crate) type GrabMotionCallback = unsafe extern "C" fn(*mut c_void, f64, f64) -> bool;

/// Named compositor gesture trigger callback.
pub(crate) type GestureCallback = unsafe extern "C" fn(*mut c_void, u32);

/// Opaque handle to a `oxide_listener` living on the C heap.
#[repr(C)]
pub(crate) struct ShimListener {
    _opaque: [u8; 0],
}

// Functions implemented in shim/oxide_shim.c.
extern "C" {
    pub(crate) fn oxide_virtual_keyboard_setup(
        display: *mut wlr::wl_display,
        seat: *mut wlr::wlr_seat,
        key_callback: KeyCallback,
        key_userdata: *mut c_void,
    );
    // Float detection: dialog parent (NULL if none), app id (NULL if unset),
    // client-declared fixed size, and current geometry size (for centering).
    pub(crate) fn oxide_seat_create(
        display: *mut wlr::wl_display,
        name: *const c_char,
    ) -> *mut wlr::wlr_seat;
    pub(crate) fn oxide_backend_add_new_input(
        backend: *mut wlr::wlr_backend,
        callback: ShimCallback,
        userdata: *mut c_void,
    ) -> *mut ShimListener;
    pub(crate) fn oxide_handle_new_input(
        seat: *mut wlr::wlr_seat,
        cursor: *mut wlr::wlr_cursor,
        device: *mut wlr::wlr_input_device,
        key_callback: KeyCallback,
        key_userdata: *mut c_void,
    );
    pub(crate) fn oxide_cursor_setup(
        layout: *mut wlr::wlr_output_layout,
        scene: *mut wlr::wlr_scene,
        seat: *mut wlr::wlr_seat,
    ) -> *mut wlr::wlr_cursor;
    // Click-focus hook: the callback's `data` is the clicked root wlr_surface
    // (matched by pointer identity against `xdg_shell::surface`). Registered
    // separately from cursor setup
    // because the Server userdata doesn't exist yet at that point.
    pub(crate) fn oxide_cursor_set_focus_callback(
        cursor: *mut wlr::wlr_cursor,
        callback: ShimCallback,
        userdata: *mut c_void,
    );
    // Double-tap hook: the callback's `data` is the tapped root wlr_surface
    // (same opaque `*mut c_void` shape as the focus callback above).
    pub(crate) fn oxide_cursor_set_double_tap_callback(
        cursor: *mut wlr::wlr_cursor,
        callback: ShimCallback,
        userdata: *mut c_void,
    );
    // A toplevel's root wlr_surface, for matching clicks back to windows.
    pub(crate) fn oxide_cursor_set_grab_callbacks(
        cursor: *mut wlr::wlr_cursor,
        button_callback: GrabButtonCallback,
        motion_callback: GrabMotionCallback,
        userdata: *mut c_void,
    );
    /// Hands the shim the `zwp_pointer_gestures_v1` global so touchpad
    /// gestures no config binding claims still reach the focused client.
    /// wlroots has no automatic forwarding path — see shim/pointer_gestures.c.
    pub(crate) fn oxide_cursor_set_pointer_gestures(
        cursor: *mut wlr::wlr_cursor,
        gestures: *mut wlr::wlr_pointer_gestures_v1,
    );
    pub(crate) fn oxide_cursor_set_gestures(
        cursor: *mut wlr::wlr_cursor,
        layout: *mut wlr::wlr_output_layout,
        enabled_mask: u32,
        keyboard_height: i32,
        event_loop: *mut wlr::wl_event_loop,
        callback: GestureCallback,
        userdata: *mut c_void,
    );
    pub(crate) fn oxide_cursor_set_keyboard_visible(cursor: *mut wlr::wlr_cursor, visible: bool);
    pub(crate) fn oxide_cursor_set_keyboard_height(cursor: *mut wlr::wlr_cursor, height: i32);
    pub(crate) fn oxide_cursor_warp(cursor: *mut wlr::wlr_cursor, x: f64, y: f64);
    pub(crate) fn oxide_cursor_set_focus_follows_mouse(cursor: *mut wlr::wlr_cursor, on: bool);
    pub(crate) fn oxide_cursor_rebase(cursor: *mut wlr::wlr_cursor);
    pub(crate) fn oxide_cursor_set_locked(cursor: *mut wlr::wlr_cursor, locked: bool);

    // Layer-shell (bars, panels, wallpaper). Layer surfaces and the scene
    // helper wrapping them stay opaque `*mut c_void` in Rust, same as the
    // background rect above — we only ever pass them back into these helpers.

    // Subsurface tracking: a subsurface can commit independently of its
    // parent, and each commit resets its scene opacity, so the window's
    // opacity needs a listener per subsurface, not just the root's commit.
    // Calls `callback(userdata, subsurface)` for each subsurface `surface`
    // already has (direct children only) — those whose new_subsurface fired
    // before a listener was added.
}
