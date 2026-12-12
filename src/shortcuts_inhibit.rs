//! keyboard-shortcuts-inhibit-v1: a client (a remote-desktop viewer, a VM
//! window) asks that the compositor's own shortcuts stand down while its
//! surface has keyboard focus, so Super and every 0xin chord reach the remote
//! machine instead. Remmina's keyboard grab and SDL's keyboard grab (FreeRDP's
//! SDL client) both come in through this.
//!
//! wlroots keeps the requests; this answers "is the focused surface
//! inhibiting?" and grants or withdraws. What an inhibited key does is
//! `keybindings`' call: only the `pass_keys` toggle gets through, which is
//! the way back out.

use crate::keybindings::report_pass_keys;
use crate::state::Server;
use crate::{wl, wlr};
use std::os::raw::c_void;
use std::ptr;

pub(crate) unsafe fn setup(
    display: *mut wlr::wl_display,
    userdata: *mut c_void,
) -> *mut wlr::wlr_keyboard_shortcuts_inhibit_manager_v1 {
    let manager = wlr::wlr_keyboard_shortcuts_inhibit_v1_create(display);
    assert!(
        !manager.is_null(),
        "failed to create shortcuts-inhibit manager"
    );
    wl::listen(
        &mut (*manager).events.new_inhibitor,
        handle_new_inhibitor,
        userdata,
    );
    manager
}

unsafe extern "C" fn handle_new_inhibitor(userdata: *mut c_void, data: *mut c_void) {
    let (_held, server) = Server::enter(userdata as *mut Server);
    let inhibitor = data as *mut wlr::wlr_keyboard_shortcuts_inhibitor_v1;
    wl::listen_once(
        &mut (*inhibitor).events.destroy,
        handle_inhibitor_destroy,
        userdata,
    );
    // `oxin.shortcuts_inhibit` decides for each new request; one already
    // granted or refused stays as it is when the config changes. A refused
    // request is still kept, so `pass_keys` can grant it.
    let grant = server.config.shortcuts_inhibit;
    if grant {
        wlr::wlr_keyboard_shortcuts_inhibitor_v1_activate(inhibitor);
    }
    eprintln!(
        "0xin: a client asked for all keys (shortcuts inhibit); {}",
        if grant {
            "granted"
        } else {
            "not granted (oxin.shortcuts_inhibit = false)"
        }
    );
    report_pass_keys(server);
}

unsafe extern "C" fn handle_inhibitor_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let (_held, server) = Server::enter(userdata as *mut Server);
    // The inhibitor is still on the manager's list (and maybe still active)
    // while its destroy signal runs; look again once it is really gone.
    wlr::wl_event_loop_add_idle(server.event_loop, Some(report_when_idle), userdata);
}

unsafe extern "C" fn report_when_idle(userdata: *mut c_void) {
    Server::with(userdata as *mut Server, |server| report_pass_keys(server));
}

/// The request made for the surface that has keyboard focus, if any.
unsafe fn focused_inhibitor(server: &Server) -> *mut wlr::wlr_keyboard_shortcuts_inhibitor_v1 {
    let focused = (*server.seat).keyboard_state.focused_surface;
    if server.shortcuts_inhibit.is_null() || focused.is_null() {
        return ptr::null_mut();
    }
    let link = std::mem::offset_of!(wlr::wlr_keyboard_shortcuts_inhibitor_v1, link);
    wl::items::<wlr::wlr_keyboard_shortcuts_inhibitor_v1>(
        &mut (*server.shortcuts_inhibit).inhibitors,
        link,
    )
    .into_iter()
    .find(|&inhibitor| (*inhibitor).surface == focused && (*inhibitor).seat == server.seat)
    .unwrap_or(ptr::null_mut())
}

/// Whether the surface with keyboard focus has a granted request.
pub(crate) unsafe fn inhibited(server: &Server) -> bool {
    let inhibitor = focused_inhibitor(server);
    !inhibitor.is_null() && (*inhibitor).active
}

/// Grant or withdraw the focused surface's request; false when it made none.
pub(crate) unsafe fn set(server: &Server, active: bool) -> bool {
    let inhibitor = focused_inhibitor(server);
    if inhibitor.is_null() {
        return false;
    }
    // Both send the client an event, so a viewer that shows "keyboard
    // grabbed" stays truthful.
    if active && !(*inhibitor).active {
        wlr::wlr_keyboard_shortcuts_inhibitor_v1_activate(inhibitor);
    } else if !active && (*inhibitor).active {
        wlr::wlr_keyboard_shortcuts_inhibitor_v1_deactivate(inhibitor);
    }
    true
}
