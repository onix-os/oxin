//! Secure ext-session-lock-v1 lifecycle and scene/input isolation.

use crate::keybindings::focus_index;
use crate::scene;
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
        output.lock_fallback = scene::add_rect(
            server.tree_session_lock,
            output.x,
            output.y,
            output.w,
            output.h,
            [0.0, 0.0, 0.0, 1.0],
        );
    }
}

unsafe fn cover_all_outputs(server: &mut Server) {
    crate::scene::set_tree_enabled(server.tree_session_lock, true);
    for index in 0..server.outputs.len() {
        ensure_output_fallback(server, index);
    }
    for output in &server.outputs {
        wlr::wlr_output_schedule_frame(output.wlr_output);
    }
}

/// Force every output to its normal (unrotated) transform while locked — the
/// lock surface should always render right-side-up regardless of whatever
/// the phone's auto-rotate watcher last set. Free when nothing needs to
/// change (desktop profiles never rotate at all). Called before
/// `cover_all_outputs` so the fallback rect it creates is already sized
/// against the correctly-rotated box.
unsafe fn force_portrait(server: &mut Server) {
    let mut turned = false;
    for idx in 0..server.outputs.len() {
        turned |= crate::output::set_transform_for_lock(server, idx, 0);
    }
    if turned && crate::monitors::arrange(server) {
        crate::tiling::refresh(server);
    }
}

/// Every lock surface at its output's place, after outputs moved
/// (`monitors::arrange`).
pub(crate) unsafe fn place_surfaces(server: &Server) {
    for &s in &server.lock_surfaces {
        let output = (*(*s).lock_surface).output;
        if let Some(o) = server.outputs.iter().find(|o| o.wlr_output == output) {
            scene::set_tree_position((*s).scene_tree, o.x, o.y);
        }
    }
}

unsafe fn clear_fallbacks(server: &mut Server) {
    for output in &mut server.outputs {
        if !output.lock_fallback.is_null() {
            scene::destroy_rect(output.lock_fallback);
            output.lock_fallback = ptr::null_mut();
        }
        wlr::wlr_output_schedule_frame(output.wlr_output);
    }
}

unsafe extern "C" fn handle_new_lock(userdata: *mut c_void, data: *mut c_void) {
    let (_held, server) = Server::enter(userdata as *mut Server);
    let lock = data as *mut wlr::wlr_session_lock_v1;
    if !server.active_lock.is_null() {
        eprintln!("0xin: rejecting a second concurrent session lock");
        wlr::wlr_session_lock_v1_destroy(lock);
        return;
    }

    server.active_lock = lock;
    server.locked = true;
    // A drag in progress would never see its release: grab handling stops
    // while locked. An app's drag ends too, dropping nothing.
    crate::input::end_grab(server);
    crate::dnd::cancel(server.seat);
    // An open menu would keep the keyboard from the lock surface, and a
    // pending long press would run its action behind the lock: its release
    // goes to the locker.
    crate::seat::end_grabs(server.seat);
    crate::keybindings::cancel_hold(server);
    force_portrait(server);
    cover_all_outputs(server);
    wlr::wlr_seat_keyboard_clear_focus(server.seat);
    crate::cursor::set_locked(server.cursor, true);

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
    let (_held, server) = Server::enter(userdata as *mut Server);
    let lock_surface = data as *mut wlr::wlr_session_lock_surface_v1;
    let output = (*lock_surface).output;
    let Some(output_state) = server.outputs.iter().find(|item| item.wlr_output == output) else {
        eprintln!("0xin: lock surface targeted an unknown output");
        return;
    };

    let scene_tree =
        wlr::wlr_scene_subsurface_tree_create(server.tree_session_lock, (*lock_surface).surface);
    crate::scene::set_tree_position(scene_tree, output_state.x, output_state.y);
    wlr::wlr_session_lock_surface_v1_configure(
        lock_surface,
        output_state.w as u32,
        output_state.h as u32,
    );

    let tracked = Box::into_raw(Box::new(LockSurface {
        server: userdata as *mut Server,
        lock_surface,
        scene_tree,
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
    let (_held, server) = Server::enter(surface.server);
    if server.locked && !server.active_lock.is_null() {
        // An app may have opened a menu since the lock began.
        crate::seat::end_grabs(server.seat);
        crate::seat::keyboard_enter(server.seat, (*surface.lock_surface).surface);
    }
}

unsafe extern "C" fn handle_surface_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let surface = userdata as *mut LockSurface;
    wl::remove((*surface).map_listener);
    wl::remove((*surface).destroy_listener);
    let (_held, server) = Server::enter((*surface).server);
    server.lock_surfaces.retain(|&item| item != surface);
    // Its monitor was unplugged, say. If it had the keyboard, another
    // monitor's lock surface gets it, or the password would go nowhere.
    let focused = (*server.seat).keyboard_state.focused_surface;
    if server.locked
        && !server.active_lock.is_null()
        && (focused.is_null() || focused == (*(*surface).lock_surface).surface)
    {
        let next = server
            .lock_surfaces
            .iter()
            .map(|&item| (*(*item).lock_surface).surface)
            .find(|&other| (*other).mapped);
        if let Some(next) = next {
            crate::seat::keyboard_enter(server.seat, next);
        }
    }
    // wlroots' scene-subsurface helper follows surface destruction itself.
    drop(Box::from_raw(surface));
}

unsafe extern "C" fn handle_unlock(userdata: *mut c_void, _data: *mut c_void) {
    let (_held, server) = Server::enter(userdata as *mut Server);
    server.locked = false;
    crate::scene::set_tree_enabled(server.tree_session_lock, false);
    clear_fallbacks(server);
    crate::cursor::set_locked(server.cursor, false);

    if !server.outputs.is_empty() {
        let workspace = active_workspace(server);
        let focused = server.workspaces[workspace].focused;
        focus_index(server, focused);
    }
    eprintln!("0xin: session unlocked");
    crate::events::emit(server, "unlock", "");
}

unsafe extern "C" fn handle_lock_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let (_held, server) = Server::enter(userdata as *mut Server);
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
