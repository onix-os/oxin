//! xdg-shell, as far as wlroots' types go: what 0xin reads from a toplevel,
//! the scene node each toplevel and popup gets, and keeping popups on
//! screen. Window policy is `toplevel.rs`'s.

use crate::{wl, wlr};
use std::os::raw::{c_char, c_void};
use std::ptr;

/// Give a toplevel its scene node: one that follows the surface and its
/// sub-surfaces, mapped or not. Popups are separate xdg_surfaces and get
/// their own (`handle_new_popup`), which finds this tree through the
/// surface's `data`, set here.
pub(crate) unsafe fn add_toplevel_tree(
    tree: *mut wlr::wlr_scene_tree,
    toplevel: *mut wlr::wlr_xdg_toplevel,
) -> *mut wlr::wlr_scene_tree {
    let surface_tree = wlr::wlr_scene_xdg_surface_create(tree, (*toplevel).base);
    (*(*toplevel).base).data = surface_tree as *mut c_void;
    surface_tree
}

/// Close every popup of `base`, submenus first, and forget their scene
/// trees. For before a window's tree is destroyed and remade: the popups'
/// trees live inside it and go with it, but each popup's `data` would still
/// point at its own, and a submenu opened later builds on its parent's.
/// The app is told (`popup_done`), as when a menu is dismissed.
pub(crate) unsafe fn close_popups(base: *mut wlr::wlr_xdg_surface) {
    let link = std::mem::offset_of!(wlr::wlr_xdg_popup, link);
    for popup in wl::items::<wlr::wlr_xdg_popup>(&mut (*base).popups, link) {
        let popup_base = (*popup).base;
        close_popups(popup_base);
        (*popup_base).data = ptr::null_mut();
        wlr::wlr_xdg_popup_destroy(popup);
    }
}

/// The toplevel's root surface: what scene hit-testing resolves a click to.
pub(crate) unsafe fn surface(toplevel: *mut wlr::wlr_xdg_toplevel) -> *mut wlr::wlr_surface {
    (*(*toplevel).base).surface
}

/// The window it belongs to (`set_parent`), if any: a dialog's main window.
pub(crate) unsafe fn parent(toplevel: *mut wlr::wlr_xdg_toplevel) -> *mut wlr::wlr_xdg_toplevel {
    (*toplevel).parent
}

/// The client's app id (e.g. "foot"); null if it never set one.
pub(crate) unsafe fn app_id(toplevel: *mut wlr::wlr_xdg_toplevel) -> *const c_char {
    (*toplevel).app_id
}

/// The window title; null if the client never set one.
pub(crate) unsafe fn title(toplevel: *mut wlr::wlr_xdg_toplevel) -> *const c_char {
    (*toplevel).title
}

/// Whether the client said it can't be resized: equal, nonzero minimum and
/// maximum sizes on both axes. Tiling it would only stretch or letterbox it.
pub(crate) unsafe fn fixed_size(toplevel: *mut wlr::wlr_xdg_toplevel) -> bool {
    let s = &(*toplevel).current;
    s.min_width > 0
        && s.min_width == s.max_width
        && s.min_height > 0
        && s.min_height == s.max_height
}

/// The window geometry's size: the part of the surface that is the window,
/// without client-side shadows.
pub(crate) unsafe fn geometry(toplevel: *mut wlr::wlr_xdg_toplevel) -> (i32, i32) {
    let g = (*(*toplevel).base).geometry;
    (g.width, g.height)
}

/// The window's box size: its geometry, or the surface's size for a client
/// that set none. None before it has a size at all.
pub(crate) unsafe fn window_box(toplevel: *mut wlr::wlr_xdg_toplevel) -> Option<(i32, i32)> {
    let base = (*toplevel).base;
    let (mut w, mut h) = ((*base).geometry.width, (*base).geometry.height);
    if w <= 0 || h <= 0 {
        let current = &(*(*base).surface).current;
        (w, h) = (current.width, current.height);
    }
    (w > 0 && h > 0).then_some((w, h))
}

/// True only for the client's very first commit, which must be answered
/// with a configure (or the client never maps).
pub(crate) unsafe fn initial_commit(toplevel: *mut wlr::wlr_xdg_toplevel) -> bool {
    (*(*toplevel).base).initial_commit
}

/// Whether the client currently wants to be fullscreen.
pub(crate) unsafe fn requested_fullscreen(toplevel: *mut wlr::wlr_xdg_toplevel) -> bool {
    (*toplevel).requested.fullscreen
}

/// Mark the window tiled on all four edges, or on none. Tiled, the size in
/// a configure is binding; otherwise clients (Firefox, GTK apps) may prefer
/// a size they remember.
pub(crate) unsafe fn set_tiled(toplevel: *mut wlr::wlr_xdg_toplevel, tiled: bool) {
    let edges = if tiled {
        wlr::wlr_edges_WLR_EDGE_TOP
            | wlr::wlr_edges_WLR_EDGE_BOTTOM
            | wlr::wlr_edges_WLR_EDGE_LEFT
            | wlr::wlr_edges_WLR_EDGE_RIGHT
    } else {
        wlr::wlr_edges_WLR_EDGE_NONE
    };
    wlr::wlr_xdg_toplevel_set_tiled(toplevel, edges);
}

/// The sub-surfaces `surface` has now, below and then above it: the same
/// lists, in the same order, wlroots' own scene walks. Ones added before a
/// `new_subsurface` listener existed are only found this way.
pub(crate) unsafe fn subsurfaces(surface: *mut wlr::wlr_surface) -> Vec<*mut wlr::wlr_subsurface> {
    let link = std::mem::offset_of!(wlr::wlr_subsurface, current.link);
    let current = &mut (*surface).current;
    let mut all = wl::items(&mut current.subsurfaces_below, link);
    all.extend(wl::items::<wlr::wlr_subsurface>(
        &mut current.subsurfaces_above,
        link,
    ));
    all
}

/// Give every popup a scene node, and keep it on its output, from now on.
pub(crate) unsafe fn setup_popups(
    shell: *mut wlr::wlr_xdg_shell,
    layout: *mut wlr::wlr_output_layout,
) {
    wl::listen(
        &mut (*shell).events.new_popup,
        handle_new_popup,
        layout as *mut c_void,
    );
}

/// A popup for its whole life: the one-time initial configure, and a fresh
/// unconstrain whenever the client repositions it (xdg_popup v3
/// `reposition`, which moves a menu without tearing it down).
struct Popup {
    popup: *mut wlr::wlr_xdg_popup,
    layout: *mut wlr::wlr_output_layout,
    /// Null once the initial commit is handled.
    commit: *mut wl::Listener,
    reposition: *mut wl::Listener,
}

unsafe extern "C" fn handle_new_popup(userdata: *mut c_void, data: *mut c_void) {
    let popup = data as *mut wlr::wlr_xdg_popup;
    // **A popup needs its own scene node.** The toplevel's covers that
    // surface and its sub-surfaces, and a popup is not a sub-surface but a
    // separate xdg_surface: without this every menu maps, the client thinks
    // it is open, and nothing is drawn.
    //
    // The parent is a toplevel for a menu and another popup for a submenu,
    // so the scene tree is carried on the xdg_surface's `data` (set here and
    // in `add_toplevel_tree`) rather than looked up by type.
    //
    // **The parent can be null.** A layer surface's popup gets its parent
    // only from zwlr_layer_surface_v1.get_popup, after this signal; its node
    // is made by `layer_shell`, from the layer surface's own new_popup.
    let parent_surface = (*popup).parent;
    let parent = if parent_surface.is_null() {
        ptr::null_mut()
    } else {
        wlr::wlr_xdg_surface_try_from_wlr_surface(parent_surface)
    };
    let parent_tree = if parent.is_null() {
        ptr::null_mut()
    } else {
        (*parent).data as *mut wlr::wlr_scene_tree
    };
    if !parent_tree.is_null() {
        (*(*popup).base).data =
            wlr::wlr_scene_xdg_surface_create(parent_tree, (*popup).base) as *mut c_void;
    } else if !parent_surface.is_null() {
        // Parented to something with no scene tree of ours: better an
        // unplaced menu than one attached to the wrong part of the scene.
        eprintln!("0xin: xdg popup with no parent scene tree; not adding to the scene");
    }
    let state = Box::into_raw(Box::new(Popup {
        popup,
        layout: userdata as *mut wlr::wlr_output_layout,
        commit: ptr::null_mut(),
        reposition: ptr::null_mut(),
    }));
    let ud = state as *mut c_void;
    (*state).commit = wl::listen(
        &mut (*(*(*popup).base).surface).events.commit,
        handle_popup_initial_commit,
        ud,
    );
    (*state).reposition = wl::listen(&mut (*popup).events.reposition, handle_popup_reposition, ud);
    wl::listen_once(&mut (*popup).events.destroy, handle_popup_destroy, ud);
}

unsafe extern "C" fn handle_popup_initial_commit(userdata: *mut c_void, _data: *mut c_void) {
    let state = &mut *(userdata as *mut Popup);
    let base = (*state.popup).base;
    if !(*base).initial_commit {
        return;
    }
    // Unconstraining schedules the configure itself; this one is for when
    // there was nothing to measure against, since a popup that is never
    // configured never maps.
    unconstrain(state.popup, state.layout);
    wlr::wlr_xdg_surface_schedule_configure(base);
    wl::remove(state.commit);
    state.commit = ptr::null_mut();
}

unsafe extern "C" fn handle_popup_reposition(userdata: *mut c_void, _data: *mut c_void) {
    let state = &*(userdata as *mut Popup);
    // wlroots has recomputed the geometry from the new positioner; the
    // constraint adjustments still only happen when asked for.
    if (*(*state.popup).base).initialized {
        unconstrain(state.popup, state.layout);
    }
}

unsafe extern "C" fn handle_popup_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let state = Box::from_raw(userdata as *mut Popup);
    wl::remove(state.commit);
    wl::remove(state.reposition);
}

/// Keep a popup on screen: wlroots applies the client's own positioner
/// rules (flip, slide, resize) against the output's box. Without this a menu
/// opened near an edge runs off it.
///
/// **Never from the new_popup handler.** It ends in a configure, which
/// asserts the surface is initialized, and that only happens at its first
/// commit: called earlier it aborts the compositor.
unsafe fn unconstrain(popup: *mut wlr::wlr_xdg_popup, layout: *mut wlr::wlr_output_layout) {
    let Some((lx, ly, output)) = root_anchor(popup, layout) else {
        return;
    };
    let mut b = std::mem::MaybeUninit::<wlr::wlr_box>::zeroed();
    wlr::wlr_output_layout_get_box(layout, output, b.as_mut_ptr());
    let mut b = b.assume_init();
    // Wanted in the root surface's coordinates (wlroots walks the popup
    // chain up itself); (lx, ly) is where that surface's origin is.
    b.x -= lx;
    b.y -= ly;
    wlr::wlr_xdg_popup_unconstrain_from_box(popup, &b);
}

/// Where a popup chain's root surface is: the layout position of its
/// surface-local origin, and the output to keep the popup on. The root is a
/// toplevel for an application's menu and a layer surface for a bar's; a
/// submenu's parent is another popup, so the chain is walked to the top.
unsafe fn root_anchor(
    popup: *mut wlr::wlr_xdg_popup,
    layout: *mut wlr::wlr_output_layout,
) -> Option<(i32, i32, *mut wlr::wlr_output)> {
    let mut surface = (*popup).parent;
    while !surface.is_null() {
        let xdg = wlr::wlr_xdg_surface_try_from_wlr_surface(surface);
        if xdg.is_null() {
            // Not an xdg surface: a layer surface, or nothing we place.
            return crate::layer_shell::popup_anchor(surface);
        }
        if (*xdg).role == wlr::wlr_xdg_surface_role_WLR_XDG_SURFACE_ROLE_TOPLEVEL {
            let tree = (*xdg).data as *mut wlr::wlr_scene_tree;
            let (mut lx, mut ly) = (0, 0);
            if tree.is_null()
                || layout.is_null()
                || !wlr::wlr_scene_node_coords(&mut (*tree).node, &mut lx, &mut ly)
            {
                return None;
            }
            let output = wlr::wlr_output_layout_output_at(layout, lx as f64, ly as f64);
            if output.is_null() {
                return None;
            }
            // The toplevel's tree is at its *window geometry* origin, the
            // surface offset inside it: nonzero for a client that draws its
            // own shadow.
            return Some((lx - (*xdg).geometry.x, ly - (*xdg).geometry.y, output));
        }
        let parent_popup = (*xdg).__bindgen_anon_1.popup;
        if (*xdg).role != wlr::wlr_xdg_surface_role_WLR_XDG_SURFACE_ROLE_POPUP
            || parent_popup.is_null()
        {
            return None;
        }
        surface = (*parent_popup).parent;
    }
    None
}
