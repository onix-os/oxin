//! X11 apps, through Xwayland: an X server that is itself a Wayland
//! client of ours, started by wlroots the first time an X11 app connects
//! (`oxin.xwayland`, on by default). wlroots' window manager for it (the
//! xwm) turns each X11 window into a `wlr_xwayland_surface`; a normal one
//! becomes a window like any other (`crate::window`, `Shell::X11`), tiled,
//! floated, focused and closed by the same code as an xdg-shell window. An
//! override-redirect one (a menu, a tooltip) is drawn where the app puts it
//! (`Unmanaged`).
//!
//! An X11 window's life differs from an xdg one's in two ways that shape
//! this file. Its `wlr_surface` comes and goes: it is only there between
//! `associate` and `dissociate`, so the surface's map, unmap and commit
//! listeners are too. And it asks to map (`map_request`) rather than
//! committing first, so that is where it is told its first size. Its
//! scene tree is made as it maps and destroyed as it unmaps, as dwl does.

use crate::state::*;
use crate::{wl, wlr};
use std::ffi::CStr;
use std::os::raw::c_void;
use std::ptr;

/// Xwayland, and what 0xin listens to on it.
pub(crate) struct Xwayland {
    wlr: *mut wlr::wlr_xwayland,
    ready: *mut wl::Listener,
    new_surface: *mut wl::Listener,
}

/// Make X11 apps possible, if the config wants them: an X display for
/// them, `DISPLAY` naming it for every program 0xin starts. Xwayland
/// itself starts with the first X11 app. With `oxin.xwayland = false`, no
/// display, and `DISPLAY` is cleared: run nested, an X11 app would
/// otherwise open on the host's.
pub(crate) unsafe fn setup(
    server: &mut Server,
    server_ptr: *mut Server,
    display: *mut wlr::wl_display,
    compositor: *mut wlr::wlr_compositor,
) {
    if !server.config.xwayland {
        std::env::remove_var("DISPLAY");
        eprintln!("0xin: X11 apps off (oxin.xwayland = false)");
        return;
    }
    let xwayland = wlr::wlr_xwayland_create(display, compositor, true);
    if xwayland.is_null() {
        std::env::remove_var("DISPLAY");
        eprintln!("0xin: no Xwayland, so X11 apps can't run");
        return;
    }
    let ud = server_ptr as *mut c_void;
    server.xwayland = Box::into_raw(Box::new(Xwayland {
        wlr: xwayland,
        ready: wl::listen(&mut (*xwayland).events.ready, handle_ready, ud),
        new_surface: wl::listen(&mut (*xwayland).events.new_surface, handle_new_surface, ud),
    }));
    // The clipboard and primary selection pass between X11 and Wayland
    // apps through the seat.
    wlr::wlr_xwayland_set_seat(xwayland, server.seat);
    set_cursor(server);
    let name = CStr::from_ptr((*xwayland).display_name).to_string_lossy();
    std::env::set_var("DISPLAY", &*name);
    eprintln!("0xin: X11 apps on DISPLAY={name}; Xwayland starts with the first");
}

/// Stop Xwayland, its windows going as they would on their own. For
/// shutting down.
pub(crate) unsafe fn destroy(x: *mut Xwayland) {
    if x.is_null() {
        return;
    }
    wl::remove((*x).ready);
    wl::remove((*x).new_surface);
    wlr::wlr_xwayland_destroy((*x).wlr);
    drop(Box::from_raw(x));
}

/// Give X11 apps the theme's arrow, for where they set no cursor of their
/// own. Again whenever the theme changes.
pub(crate) unsafe fn set_cursor(server: &Server) {
    if server.xwayland.is_null() {
        return;
    }
    let Some(image) = crate::cursor::arrow_image(server.cursor) else {
        return;
    };
    // wlroots copies it, or holds on to it until Xwayland is up.
    wlr::wlr_xwayland_set_cursor(
        (*server.xwayland).wlr,
        wlr::wlr_xcursor_image_get_buffer(image),
        (*image).hotspot_x as i32,
        (*image).hotspot_y as i32,
    );
}

/// Xwayland has started, for the first X11 app.
unsafe extern "C" fn handle_ready(_userdata: *mut c_void, _data: *mut c_void) {
    eprintln!("0xin: Xwayland ready");
}

/// An X11 app made a window. Menus, tooltips and other override-redirect
/// windows aren't windows of ours: they show where they ask (`Unmanaged`).
unsafe extern "C" fn handle_new_surface(userdata: *mut c_void, data: *mut c_void) {
    let server = userdata as *mut Server;
    let xsurface = data as *mut wlr::wlr_xwayland_surface;
    if (*xsurface).override_redirect {
        new_unmanaged(server, xsurface);
        return;
    }
    let tl = crate::toplevel::new_toplevel(server, Shell::X11(xsurface), ptr::null_mut());
    let ud = tl as *mut c_void;
    let events = &mut (*xsurface).events;
    (*tl).destroy_listener = wl::listen(&mut events.destroy, handle_destroy, ud);
    // Applied once it maps, as for an xdg window that asks early.
    (*tl).fullscreen_listener = wl::listen(
        &mut events.request_fullscreen,
        crate::toplevel::handle_request_fullscreen,
        ud,
    );
    (*tl).shell_listeners = vec![
        wl::listen(&mut events.associate, handle_associate, ud),
        wl::listen(&mut events.dissociate, handle_dissociate, ud),
        wl::listen(&mut events.map_request, handle_map_request, ud),
        wl::listen(&mut events.request_configure, handle_request_configure, ud),
        wl::listen(&mut events.request_activate, handle_request_activate, ud),
    ];
    if !(*xsurface).surface.is_null() {
        handle_associate(ud, ptr::null_mut());
    }
}

/// The window has its `wlr_surface` now: listen for it to map and unmap.
unsafe extern "C" fn handle_associate(userdata: *mut c_void, _data: *mut c_void) {
    let tl = userdata as *mut Toplevel;
    let surface = crate::window::surface(tl);
    (*tl).map_listener = wl::listen(&mut (*surface).events.map, handle_map, userdata);
    (*tl).unmap_listener = wl::listen(&mut (*surface).events.unmap, handle_unmap, userdata);
}

/// Its `wlr_surface` is going (after unmapping, if it was mapped).
unsafe extern "C" fn handle_dissociate(userdata: *mut c_void, _data: *mut c_void) {
    let tl = userdata as *mut Toplevel;
    wl::remove((*tl).map_listener);
    wl::remove((*tl).unmap_listener);
    (*tl).map_listener = ptr::null_mut();
    (*tl).unmap_listener = ptr::null_mut();
}

/// The app asks to show the window: tell it the size it will get first, as
/// an xdg window is told in answer to its first commit, so its first frame
/// already fits.
unsafe extern "C" fn handle_map_request(userdata: *mut c_void, _data: *mut c_void) {
    let tl = userdata as *mut Toplevel;
    let (_held, server) = Server::enter((*tl).server);
    crate::toplevel::first_configure(server, tl);
}

/// The window has content to show: give it a scene tree, then place it as
/// any window. Its commit listeners go after the tree's own (see
/// `toplevel::watch_surface`).
unsafe extern "C" fn handle_map(userdata: *mut c_void, _data: *mut c_void) {
    let tl = userdata as *mut Toplevel;
    let (_held, server) = Server::enter((*tl).server);
    (*tl).scene_tree = crate::window::add_tree(server.tree_normal, tl);
    crate::toplevel::watch_surface(tl);
    crate::toplevel::mapped(server, tl);
}

/// The window is hidden (closed, or withdrawn to a tray): out of the
/// layout, and its tree gone until it maps again. Its surface may go next.
unsafe extern "C" fn handle_unmap(userdata: *mut c_void, _data: *mut c_void) {
    let tl = userdata as *mut Toplevel;
    let (_held, server) = Server::enter((*tl).server);
    crate::toplevel::unmapped(server, tl);
    crate::toplevel::forget_surface(tl);
    drop_tree(tl);
}

unsafe fn drop_tree(tl: *mut Toplevel) {
    if (*tl).scene_tree.is_null() {
        return;
    }
    crate::scene::destroy_tree((*tl).scene_tree);
    (*tl).scene_tree = ptr::null_mut();
    // Mapped again, it appears in its place rather than gliding there from
    // where a fresh tree starts.
    crate::anim::forget(tl);
}

/// The X11 window is gone: stop listening, and stop tracking it.
unsafe extern "C" fn handle_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let tl = userdata as *mut Toplevel;
    let (_held, server) = Server::enter((*tl).server);
    // wlroots asserts nothing listens to a surface it destroys.
    wl::remove((*tl).map_listener);
    wl::remove((*tl).unmap_listener);
    wl::remove((*tl).destroy_listener);
    wl::remove((*tl).fullscreen_listener);
    for listener in (*tl).shell_listeners.drain(..) {
        wl::remove(listener);
    }
    crate::toplevel::forget_surface(tl);
    drop_tree(tl);
    crate::toplevel::destroyed(server, tl);
}

/// The app asks for another position or size. A floating window gets the
/// size it asks for, where it is; a tiled or fullscreen window's rect is
/// ours, and it is told that rect again. Before it maps, anything goes.
unsafe extern "C" fn handle_request_configure(userdata: *mut c_void, data: *mut c_void) {
    let tl = userdata as *mut Toplevel;
    let e = &*(data as *mut wlr::wlr_xwayland_surface_configure_event);
    if (*tl).scene_tree.is_null() {
        wlr::wlr_xwayland_surface_configure(e.surface, e.x, e.y, e.width, e.height);
        return;
    }
    let (_held, server) = Server::enter((*tl).server);
    if !(*tl).floating || (*tl).fullscreen {
        crate::window::configure_again(tl);
        return;
    }
    let to = crate::anim::Rect {
        x: (*tl).x,
        y: (*tl).y,
        w: i32::from(e.width).max(1),
        h: i32::from(e.height).max(1),
    };
    crate::anim::place(server, tl, to);
}

/// The app asks for its window to be focused: granted when it is on the
/// workspace in front of you.
unsafe extern "C" fn handle_request_activate(userdata: *mut c_void, _data: *mut c_void) {
    let tl = userdata as *mut Toplevel;
    if (*tl).scene_tree.is_null() {
        return;
    }
    let (_held, server) = Server::enter((*tl).server);
    if server.outputs.is_empty() || server.locked {
        return;
    }
    let a = crate::tiling::active_workspace(server);
    if let Some(i) = server.workspaces[a].windows.iter().position(|&w| w == tl) {
        crate::keybindings::focus_index(server, i);
    }
}

/// An override-redirect X11 window: a menu, a tooltip, a dropdown, a drag
/// icon. The app places it itself, in layout coordinates, and it is drawn
/// there in `tree_x11_popups`, over the window it opened from (fullscreen
/// or not), in no workspace and no layout.
struct Unmanaged {
    server: *mut Server,
    xsurface: *mut wlr::wlr_xwayland_surface,
    /// Its scene tree while it is mapped, else null.
    tree: *mut wlr::wlr_scene_tree,
    /// On the X11 window, for as long as it exists.
    listeners: Vec<*mut wl::Listener>,
    /// On its `wlr_surface`, between `associate` and `dissociate`.
    map: *mut wl::Listener,
    unmap: *mut wl::Listener,
}

unsafe fn new_unmanaged(server: *mut Server, xsurface: *mut wlr::wlr_xwayland_surface) {
    let u = Box::into_raw(Box::new(Unmanaged {
        server,
        xsurface,
        tree: ptr::null_mut(),
        listeners: Vec::new(),
        map: ptr::null_mut(),
        unmap: ptr::null_mut(),
    }));
    let ud = u as *mut c_void;
    let events = &mut (*xsurface).events;
    (*u).listeners = vec![
        wl::listen(&mut events.destroy, unmanaged_destroy, ud),
        wl::listen(&mut events.associate, unmanaged_associate, ud),
        wl::listen(&mut events.dissociate, unmanaged_dissociate, ud),
        wl::listen(
            &mut events.request_configure,
            unmanaged_request_configure,
            ud,
        ),
        wl::listen(&mut events.set_geometry, unmanaged_moved, ud),
    ];
    if !(*xsurface).surface.is_null() {
        unmanaged_associate(ud, ptr::null_mut());
    }
}

unsafe extern "C" fn unmanaged_associate(userdata: *mut c_void, _data: *mut c_void) {
    let u = userdata as *mut Unmanaged;
    let surface = (*(*u).xsurface).surface;
    (*u).map = wl::listen(&mut (*surface).events.map, unmanaged_map, userdata);
    (*u).unmap = wl::listen(&mut (*surface).events.unmap, unmanaged_unmap, userdata);
}

unsafe extern "C" fn unmanaged_dissociate(userdata: *mut c_void, _data: *mut c_void) {
    let u = userdata as *mut Unmanaged;
    wl::remove((*u).map);
    wl::remove((*u).unmap);
    (*u).map = ptr::null_mut();
    (*u).unmap = ptr::null_mut();
}

/// It shows: where it asks. It takes the keyboard only when it says it
/// wants it (a dropdown you type into); a menu or tooltip leaves it with
/// the app's window, which X hands the keys on from.
unsafe extern "C" fn unmanaged_map(userdata: *mut c_void, _data: *mut c_void) {
    let u = userdata as *mut Unmanaged;
    let x = (*u).xsurface;
    let (_held, server) = Server::enter((*u).server);
    (*u).tree = wlr::wlr_scene_tree_create(server.tree_x11_popups);
    wlr::wlr_scene_subsurface_tree_create((*u).tree, (*x).surface);
    unmanaged_moved(userdata, ptr::null_mut());
    if !server.locked && wlr::wlr_xwayland_surface_override_redirect_wants_focus(x) {
        crate::seat::keyboard_enter(server.seat, (*x).surface);
    }
}

/// It is hidden. If it had the keyboard, the window it opened from gets it
/// back: the focused window of the workspace in front.
unsafe extern "C" fn unmanaged_unmap(userdata: *mut c_void, _data: *mut c_void) {
    let u = userdata as *mut Unmanaged;
    let (_held, server) = Server::enter((*u).server);
    if !(*u).tree.is_null() {
        crate::scene::destroy_tree((*u).tree);
        (*u).tree = ptr::null_mut();
    }
    let surface = (*(*u).xsurface).surface;
    if !surface.is_null()
        && (*server.seat).keyboard_state.focused_surface == surface
        && !server.outputs.is_empty()
    {
        let a = crate::tiling::active_workspace(server);
        crate::workspaces::focus_windows_of(server, a);
    }
}

/// It moved or changed size, on its own: follow it.
unsafe extern "C" fn unmanaged_moved(userdata: *mut c_void, _data: *mut c_void) {
    let u = userdata as *mut Unmanaged;
    let x = (*u).xsurface;
    if !(*u).tree.is_null() {
        wlr::wlr_scene_node_set_position(&mut (*(*u).tree).node, (*x).x.into(), (*x).y.into());
    }
}

/// Nothing of ours to keep it to: it gets what it asks for.
unsafe extern "C" fn unmanaged_request_configure(_userdata: *mut c_void, data: *mut c_void) {
    let e = &*(data as *mut wlr::wlr_xwayland_surface_configure_event);
    wlr::wlr_xwayland_surface_configure(e.surface, e.x, e.y, e.width, e.height);
}

unsafe extern "C" fn unmanaged_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let u = userdata as *mut Unmanaged;
    unmanaged_dissociate(userdata, ptr::null_mut());
    for listener in (*u).listeners.drain(..) {
        wl::remove(listener);
    }
    if !(*u).tree.is_null() {
        crate::scene::destroy_tree((*u).tree);
    }
    drop(Box::from_raw(u));
}

/// Whether `root` is an X11 menu or dropdown that asked for the keyboard:
/// a click on it may give it focus, though it is no window.
pub(crate) unsafe fn wants_keys(root: *mut wlr::wlr_surface) -> bool {
    let x = wlr::wlr_xwayland_surface_try_from_wlr_surface(root);
    !x.is_null()
        && (*x).override_redirect
        && wlr::wlr_xwayland_surface_override_redirect_wants_focus(x)
}
