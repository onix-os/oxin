//! Secure ext-session-lock-v1 lifecycle and scene/input isolation.

use crate::ffi::{
    oxide_cursor_set_locked, oxide_output_schedule_frame, oxide_scene_add_rect,
    oxide_scene_rect_destroy, oxide_scene_tree_set_enabled, oxide_scene_tree_set_position,
};
use crate::keybindings::focus_index;
use crate::state::{LockSurface, Server};
use crate::tiling::active_workspace;
use crate::{wl, wlr};
use std::os::raw::c_void;
use std::ptr;

pub(crate) unsafe fn setup(display: *mut wlr::wl_display, userdata: *mut c_void) {
    let manager = wlr::wlr_session_lock_manager_v1_create(display);
    assert!(!manager.is_null(), "failed to create session-lock manager");
    wl::listen(&mut (*manager).events.new_lock, handle_new_lock, userdata);
}

pub(crate) unsafe fn ensure_output_fallback(server: &mut Server, index: usize) {
    let output = &mut server.outputs[index];
    if output.lock_fallback.is_null() {
        output.lock_fallback = oxide_scene_add_rect(
            server.tree_session_lock,
            output.x,
            output.y,
            output.w,
            output.h,
            0.0,
            0.0,
            0.0,
            1.0,
        );
    }
}

unsafe fn cover_all_outputs(server: &mut Server) {
    oxide_scene_tree_set_enabled(server.tree_session_lock, true);
    for index in 0..server.outputs.len() {
        ensure_output_fallback(server, index);
    }
    for output in &server.outputs {
        oxide_output_schedule_frame(output.wlr_output);
    }
}

/// Force every output to its normal (unrotated) transform while locked — the
/// lock surface should always render right-side-up regardless of whatever
/// the phone's auto-rotate watcher last set. Uses the minimal
/// `output::set_transform_for_lock` (not the full `output::rotate`): while
/// locked the desktop is fully hidden behind the opaque fallback, so there's
/// no need to reload the wallpaper, resize the background, or re-tile
/// anything — none of that is visible. Idempotent, so this is free when
/// nothing needs to change (e.g. on desktop profiles, which never rotate at
/// all). Called before `cover_all_outputs` so the fallback rect it creates
/// is already sized against the correctly-rotated box.
unsafe fn force_portrait(server: &mut Server) {
    for idx in 0..server.outputs.len() {
        crate::output::set_transform_for_lock(server, idx, 0);
    }
}

unsafe fn clear_fallbacks(server: &mut Server) {
    for output in &mut server.outputs {
        if !output.lock_fallback.is_null() {
            oxide_scene_rect_destroy(output.lock_fallback);
            output.lock_fallback = ptr::null_mut();
        }
        oxide_output_schedule_frame(output.wlr_output);
    }
}

unsafe extern "C" fn handle_new_lock(userdata: *mut c_void, data: *mut c_void) {
    let server = &mut *(userdata as *mut Server);
    let lock = data as *mut wlr::wlr_session_lock_v1;
    if !server.active_lock.is_null() {
        eprintln!("0xin: rejecting a second concurrent session lock");
        wlr::wlr_session_lock_v1_destroy(lock);
        return;
    }

    server.active_lock = lock;
    server.locked = true;
    // A drag in progress would never see its release: grab handling stops
    // while locked.
    crate::input::end_grab(server);
    force_portrait(server);
    cover_all_outputs(server);
    wlr::wlr_seat_keyboard_clear_focus(server.seat);
    oxide_cursor_set_locked(server.cursor, true);

    let events = &mut (*lock).events;
    server.lock_new_surface_listener =
        wl::listen(&mut events.new_surface, handle_new_surface, userdata);
    server.lock_unlock_listener = wl::listen(&mut events.unlock, handle_unlock, userdata);
    server.lock_destroy_listener = wl::listen(&mut events.destroy, handle_lock_destroy, userdata);

    // The opaque fallback already secures every current output, so it is safe
    // to acknowledge the lock before the client maps its prettier surfaces.
    wlr::wlr_session_lock_v1_send_locked(lock);
    eprintln!("0xin: session locked");
    crate::events::emit(server, "lock", "");
}

unsafe extern "C" fn handle_new_surface(userdata: *mut c_void, data: *mut c_void) {
    let server = &mut *(userdata as *mut Server);
    let lock_surface = data as *mut wlr::wlr_session_lock_surface_v1;
    let output = (*lock_surface).output;
    let Some(output_state) = server.outputs.iter().find(|item| item.wlr_output == output) else {
        eprintln!("0xin: lock surface targeted an unknown output");
        return;
    };

    let scene_tree =
        wlr::wlr_scene_subsurface_tree_create(server.tree_session_lock, (*lock_surface).surface);
    oxide_scene_tree_set_position(scene_tree, output_state.x, output_state.y);
    wlr::wlr_session_lock_surface_v1_configure(
        lock_surface,
        output_state.w as u32,
        output_state.h as u32,
    );

    let tracked = Box::into_raw(Box::new(LockSurface {
        server: userdata as *mut Server,
        lock_surface,
        map_listener: ptr::null_mut(),
        destroy_listener: ptr::null_mut(),
    }));
    let surface_userdata = tracked as *mut c_void;
    (*tracked).map_listener = wl::listen(
        &mut (*(*lock_surface).surface).events.map,
        handle_surface_map,
        surface_userdata,
    );
    (*tracked).destroy_listener = wl::listen(
        &mut (*lock_surface).events.destroy,
        handle_surface_destroy,
        surface_userdata,
    );
    server.lock_surfaces.push(tracked);
}

unsafe extern "C" fn handle_surface_map(userdata: *mut c_void, _data: *mut c_void) {
    let surface = &*(userdata as *mut LockSurface);
    let server = &mut *surface.server;
    if server.locked && !server.active_lock.is_null() {
        focus_lock_surface(server.seat, (*surface.lock_surface).surface);
    }
}

/// Give the lock surface keyboard focus, with the keys and modifiers already
/// held (so a held Shift still counts in the password field).
unsafe fn focus_lock_surface(seat: *mut wlr::wlr_seat, surface: *mut wlr::wlr_surface) {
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

unsafe extern "C" fn handle_surface_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let surface = userdata as *mut LockSurface;
    wl::remove((*surface).map_listener);
    wl::remove((*surface).destroy_listener);
    let server = &mut *(*surface).server;
    server.lock_surfaces.retain(|&item| item != surface);
    // wlroots' scene-subsurface helper follows surface destruction itself.
    drop(Box::from_raw(surface));
}

unsafe extern "C" fn handle_unlock(userdata: *mut c_void, _data: *mut c_void) {
    let server = &mut *(userdata as *mut Server);
    server.locked = false;
    oxide_scene_tree_set_enabled(server.tree_session_lock, false);
    clear_fallbacks(server);
    oxide_cursor_set_locked(server.cursor, false);

    if !server.outputs.is_empty() {
        let workspace = active_workspace(server);
        let focused = server.workspaces[workspace].focused;
        focus_index(server, focused);
    }
    eprintln!("0xin: session unlocked");
    crate::events::emit(server, "unlock", "");
}

unsafe extern "C" fn handle_lock_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let server = &mut *(userdata as *mut Server);
    wl::remove(server.lock_new_surface_listener);
    wl::remove(server.lock_unlock_listener);
    wl::remove(server.lock_destroy_listener);
    server.lock_new_surface_listener = ptr::null_mut();
    server.lock_unlock_listener = ptr::null_mut();
    server.lock_destroy_listener = ptr::null_mut();
    server.active_lock = ptr::null_mut();

    if server.locked {
        // The client vanished without an unlock request. Never fail open:
        // retain the opaque covers and accept a replacement locker.
        cover_all_outputs(server);
        wlr::wlr_seat_keyboard_clear_focus(server.seat);
        eprintln!("0xin: lock client disappeared; retaining secure fallback");
    }
}
