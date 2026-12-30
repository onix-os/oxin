//! What a sandboxed app (a Flatpak) may use. A sandbox says which clients
//! are its apps through security-context-v1: it hands 0xin a socket of its
//! own, and whoever connects there is one. wlroots keeps track of them;
//! 0xin decides which protocols they are shown.
//!
//! Everything else that connects is a program run as you, with your files
//! and your shell to hand anyway, and sees every protocol. For a sandboxed
//! app the powerful ones would be the way out: type into a terminal (virtual
//! keyboard), read the screen (screencopy) or the clipboard (data-control),
//! cover the screen or lock it. What it needs of that goes through the
//! portals, which ask you first.

use crate::wlr;
use std::ffi::CStr;
use std::os::raw::c_void;

/// The protocols a sandboxed app is offered: what it takes to show windows,
/// take input while one has focus, and copy, paste and drag. A list of what
/// is allowed, so that a protocol added to 0xin later stays hidden from them
/// until it is put here. security-context itself isn't: a sandboxed app
/// can't vouch for others.
const ALLOWED: [&CStr; 18] = [
    c"wl_compositor",
    c"wl_subcompositor",
    c"wl_shm",
    c"zwp_linux_dmabuf_v1",
    c"wl_drm",
    c"wl_output",
    c"zxdg_output_manager_v1",
    c"wl_seat",
    c"zwp_pointer_gestures_v1",
    c"zwp_text_input_manager_v3",
    // Only while its window has focus, and `pass_keys` takes them back.
    c"zwp_keyboard_shortcuts_inhibit_manager_v1",
    // Unlike data-control, these need focus to read what was copied.
    c"wl_data_device_manager",
    c"zwp_primary_selection_device_manager_v1",
    c"xdg_wm_base",
    c"zxdg_decoration_manager_v1",
    c"wp_viewporter",
    c"wp_fractional_scale_manager_v1",
    c"wp_cursor_shape_manager_v1",
];

/// Offer security-context-v1, and hide from its clients what they may not
/// use. Before the Wayland socket opens, so no client gets in ahead of it.
pub(crate) unsafe fn setup(display: *mut wlr::wl_display) {
    let manager = wlr::wlr_security_context_manager_v1_create(display);
    assert!(
        !manager.is_null(),
        "failed to create security-context manager"
    );
    wlr::wl_display_set_global_filter(display, Some(may_see), manager as *mut c_void);
}

/// Whether `client` is shown `global`. libwayland asks when listing them,
/// and again when a client binds one, so guessing a hidden one's number
/// doesn't help.
unsafe extern "C" fn may_see(
    client: *const wlr::wl_client,
    global: *const wlr::wl_global,
    manager: *mut c_void,
) -> bool {
    let manager = manager as *mut wlr::wlr_security_context_manager_v1;
    if wlr::wlr_security_context_manager_v1_lookup_client(manager, client).is_null() {
        return true;
    }
    let interface = wlr::wl_global_get_interface(global);
    allowed(CStr::from_ptr((*interface).name))
}

fn allowed(interface: &CStr) -> bool {
    ALLOWED.contains(&interface)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sandboxed_app_gets_windows_but_nothing_unlisted() {
        assert!(allowed(c"xdg_wm_base"));
        assert!(!allowed(c"zwp_virtual_keyboard_manager_v1"));
        assert!(!allowed(c"wp_security_context_manager_v1"));
        assert!(!allowed(c"a_protocol_from_the_future_v1"));
    }
}
