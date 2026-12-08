//! xdg-decoration: force server-side window decoration (no client title bars).
//!
//! Every toplevel's decoration is set to server-side mode, and 0xin draws
//! nothing in its place (bare windows, with 0xin's border), so there is
//! nothing to track once the mode is set.

use crate::{wl, wlr};
use std::os::raw::c_void;
use std::ptr;

pub(crate) unsafe fn setup(display: *mut wlr::wl_display) {
    let manager = wlr::wlr_xdg_decoration_manager_v1_create(display);
    assert!(
        !manager.is_null(),
        "failed to create xdg-decoration manager"
    );
    wl::listen(
        &mut (*manager).events.new_toplevel_decoration,
        handle_new_decoration,
        ptr::null_mut(),
    );
}

/// A decoration still waiting for its toplevel's first commit.
struct Pending {
    decoration: *mut wlr::wlr_xdg_toplevel_decoration_v1,
    commit: *mut wl::Listener,
    destroy: *mut wl::Listener,
}

unsafe fn set_server_side(decoration: *mut wlr::wlr_xdg_toplevel_decoration_v1) {
    wlr::wlr_xdg_toplevel_decoration_v1_set_mode(
        decoration,
        wlr::wlr_xdg_toplevel_decoration_v1_mode_WLR_XDG_TOPLEVEL_DECORATION_V1_MODE_SERVER_SIDE,
    );
}

unsafe extern "C" fn handle_new_decoration(_userdata: *mut c_void, data: *mut c_void) {
    let decoration = data as *mut wlr::wlr_xdg_toplevel_decoration_v1;
    let base = (*(*decoration).toplevel).base;
    if (*base).initialized {
        set_server_side(decoration);
        return;
    }
    // Most clients create the decoration before their surface's first
    // commit, and setting the mode then would assert (it schedules a
    // configure, which needs an initialized surface): wait for that commit,
    // unless the toplevel goes away first.
    let pending = Box::into_raw(Box::new(Pending {
        decoration,
        commit: ptr::null_mut(),
        destroy: ptr::null_mut(),
    }));
    (*pending).commit = wl::listen(
        &mut (*(*base).surface).events.commit,
        handle_initial_commit,
        pending as *mut c_void,
    );
    (*pending).destroy = wl::listen(
        &mut (*decoration).events.destroy,
        handle_destroy_before_commit,
        pending as *mut c_void,
    );
}

unsafe fn free(pending: *mut Pending) {
    wl::remove((*pending).commit);
    wl::remove((*pending).destroy);
    drop(Box::from_raw(pending));
}

unsafe extern "C" fn handle_initial_commit(userdata: *mut c_void, _data: *mut c_void) {
    let pending = userdata as *mut Pending;
    let decoration = (*pending).decoration;
    if (*(*(*decoration).toplevel).base).initial_commit {
        set_server_side(decoration);
        free(pending);
    }
}

unsafe extern "C" fn handle_destroy_before_commit(userdata: *mut c_void, _data: *mut c_void) {
    free(userdata as *mut Pending);
}
