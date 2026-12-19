//! Layer-shell surfaces: bars, panels, wallpaper (e.g. quickshell).

use crate::state::*;
use crate::tiling::{active_output, arrange_layers, refresh};
use crate::{wl, wlr};
use std::os::raw::c_void;
use std::ptr;

/// A client created a layer-shell surface (a bar,
/// panel, or wallpaper — e.g. quickshell). Assigns an output if the client
/// didn't request one, places it in the scene tree matching its layer, and
/// registers its lifecycle listeners.
pub(crate) unsafe extern "C" fn handle_new_layer_surface(userdata: *mut c_void, data: *mut c_void) {
    let (_held, server) = Server::enter(userdata as *mut Server);
    let ls = data as *mut wlr::wlr_layer_surface_v1;

    // Null if the client didn't ask for an output; one is given here.
    let mut wlr_output = (*ls).output;
    if wlr_output.is_null() {
        if server.outputs.is_empty() {
            // No output to assign yet (e.g. right after a VT-switch tore one
            // down). Track it with a null output — handle_new_output attaches
            // it once an output actually appears, instead of it hanging
            // forever waiting for a configure that never comes.
            eprintln!("0xin: layer surface arrived with no output yet, deferring");
        } else {
            wlr_output = server.outputs[active_output(server)].wlr_output;
            (*ls).output = wlr_output;
        }
    }

    // Set by get_layer_surface itself, so already valid here.
    let layer = (*ls).pending.layer;
    let scene_ls = wlr::wlr_scene_layer_surface_v1_create(tree_for(server, layer, wlr_output), ls);
    // Its popups (a bar's menus) need scene nodes of their own. A menu from a
    // background/bottom surface drops over the windows, so it is lifted into
    // the top layer; top and overlay menus already paint above them.
    let popup_tree = match layer {
        0 | 1 => server.tree_layer_top,
        _ => ptr::null_mut(),
    };
    setup_popups(scene_ls, popup_tree);

    let lsurf = Box::into_raw(Box::new(LayerSurface {
        server: userdata as *mut Server,
        wlr_layer_surface: ls,
        scene_ls,
        wlr_output,
        commit_listener: ptr::null_mut(),
        map_listener: ptr::null_mut(),
        unmap_listener: ptr::null_mut(),
        destroy_listener: ptr::null_mut(),
    }));
    let ud = lsurf as *mut c_void;
    let events = &mut (*(*ls).surface).events;
    (*lsurf).commit_listener = wl::listen(&mut events.commit, handle_layer_commit, ud);
    (*lsurf).map_listener = wl::listen(&mut events.map, handle_layer_map, ud);
    (*lsurf).unmap_listener = wl::listen(&mut events.unmap, handle_layer_unmap, ud);
    (*lsurf).destroy_listener = wl::listen(&mut (*ls).events.destroy, handle_layer_destroy, ud);

    server.layers.push(lsurf);
}

/// The scene tree a layer surface on `layer` and `output` paints in. A bar
/// (the top layer) goes over its output's special workspace while that is
/// open, so it can still be used there, but under the special's fullscreen
/// windows; otherwise under every fullscreen window
/// (`Server::tree_special_top`). `tiling::refresh` keeps each surface in its
/// tree as that changes.
pub(crate) unsafe fn tree_for(
    server: &Server,
    layer: u32,
    output: *mut wlr::wlr_output,
) -> *mut wlr::wlr_scene_tree {
    match layer {
        0 => server.tree_layer_bg,
        1 => server.tree_layer_bottom,
        3 => server.tree_layer_overlay,
        // 2 (top), and any unknown value.
        _ if server
            .outputs
            .iter()
            .any(|o| o.wlr_output == output && o.special_shown) =>
        {
            server.tree_special_top
        }
        _ => server.tree_layer_top,
    }
}

/// Re-arrange the layer surface's output whenever one of its lifecycle events
/// fires. The initial commit's configure is what lets the client map.
unsafe fn rearrange_layer_output(l: &LayerSurface) {
    let (_held, server) = Server::enter(l.server);
    if let Some(idx) = server
        .outputs
        .iter()
        .position(|o| o.wlr_output == l.wlr_output)
    {
        arrange_layers(server, idx);
    }
    refresh(server);
}

/// Whether `ls` claims the keyboard: mapped, on the top or overlay layer,
/// asking for it exclusively. The protocol says the compositor must then
/// give it the keyboard; a click is not needed (for the bottom and
/// background layers, normal focus rules may apply, and do: a click).
unsafe fn claims_keyboard(ls: *mut wlr::wlr_layer_surface_v1) -> bool {
    (*(*ls).surface).mapped
        && (*ls).current.layer >= wlr::zwlr_layer_shell_v1_layer_ZWLR_LAYER_SHELL_V1_LAYER_TOP
        && (*ls).current.keyboard_interactive
            == wlr::zwlr_layer_surface_v1_keyboard_interactivity_ZWLR_LAYER_SURFACE_V1_KEYBOARD_INTERACTIVITY_EXCLUSIVE
}

/// Whether `surface` is a layer surface that claims the keyboard.
unsafe fn claimant(surface: *mut wlr::wlr_surface) -> bool {
    if surface.is_null() {
        return false;
    }
    let ls = wlr::wlr_layer_surface_v1_try_from_wlr_surface(surface);
    !ls.is_null() && claims_keyboard(ls)
}

/// After `l` mapped, committed, unmapped or is going: give it the keyboard
/// if it claims it now, or, if it had it and no longer does, hand it on: to
/// another surface that claims it (an overlay closing over another), or
/// back to the windows. A claimant leaves the keyboard with another that
/// has it already: slurp maps one per output, and they must not take it
/// from each other on every redraw.
unsafe fn sync_keyboard(l: &LayerSurface, going: bool) {
    let (_held, server) = Server::enter(l.server);
    if server.locked {
        return;
    }
    let ls = l.wlr_layer_surface;
    let surface = (*ls).surface;
    let focused = (*server.seat).keyboard_state.focused_surface;
    if !going && claims_keyboard(ls) {
        if focused != surface && !claimant(focused) {
            crate::seat::keyboard_enter(server.seat, surface);
        }
    } else if focused == surface {
        let next = server.layers.iter().find(|&&other| {
            let other = (*other).wlr_layer_surface;
            other != ls && claims_keyboard(other)
        });
        match next {
            Some(&other) => {
                crate::seat::keyboard_enter(server.seat, (*(*other).wlr_layer_surface).surface)
            }
            None => {
                crate::workspaces::focus_windows_of(server, crate::tiling::active_workspace(server))
            }
        }
    }
}

unsafe extern "C" fn handle_layer_commit(userdata: *mut c_void, _data: *mut c_void) {
    let l = &*(userdata as *mut LayerSurface);
    // Asking for the keyboard, or no longer, is a commit too.
    sync_keyboard(l, false);
    // Most commits are just a redraw (a new buffer, nothing else) — no
    // layout-relevant property changed, so there's nothing for a rearrange
    // to do. Rearranging anyway sends *every* layer surface on the output a
    // fresh, redundant configure on every single redraw (e.g. a bar redrawn
    // on a poll timer), and a burst of those can race a client's ack against
    // an already-superseded serial, producing a fatal protocol error. Only
    // rearrange when this commit actually changed something that affects
    // placement, or is the surface's first (which must configure to map).
    if commit_needs_rearrange(l.wlr_layer_surface) {
        rearrange_layer_output(l);
    }
}

unsafe extern "C" fn handle_layer_map(userdata: *mut c_void, _data: *mut c_void) {
    rearrange_layer_output(&*(userdata as *mut LayerSurface));
    sync_keyboard(&*(userdata as *mut LayerSurface), false);
}

// Deliberately not rearranging here (unlike commit/map): at the moment unmap
// fires, initialized/configured are still true — wlroots hasn't finished
// tearing the surface down yet, that happens a beat later once the generic
// commit signal fires. A configure sent from here reaches the client, gets
// legitimately ack'd, but by the time the ack arrives wlroots has already
// invalidated it as part of finishing the unmap — a fatal "wrong configure
// serial" protocol error that kills the client's connection outright.
// Confirmed via a live traced repro (initialized/configured were true at
// unmap, false three events later at the next commit). A surface that's
// disappearing doesn't need a fresh configure anyway — the next real state
// change (a future commit/map on reshow) already triggers one.
//
// Keyboard focus is handed on here, though: that sends no configure.
unsafe extern "C" fn handle_layer_unmap(userdata: *mut c_void, _data: *mut c_void) {
    sync_keyboard(&*(userdata as *mut LayerSurface), true);
}

/// The layer surface was destroyed: unregister its listeners, drop it from
/// tracking, and re-arrange the output it was on.
unsafe extern "C" fn handle_layer_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let l = userdata as *mut LayerSurface;
    sync_keyboard(&*l, true);
    wl::remove((*l).commit_listener);
    wl::remove((*l).map_listener);
    wl::remove((*l).unmap_listener);
    wl::remove((*l).destroy_listener);

    let (_held, server) = Server::enter((*l).server);
    let wlr_output = (*l).wlr_output;
    server.layers.retain(|&x| x != l);
    if let Some(idx) = server
        .outputs
        .iter()
        .position(|o| o.wlr_output == wlr_output)
    {
        arrange_layers(server, idx);
    }
    refresh(server);
    drop(Box::from_raw(l));
}

/// Whether the surface's last commit needs a rearrange: its first (which
/// must get a configure to map at all), or one that changed something about
/// its placement. A commit that is only a redraw changes none of these, and
/// rearranging for it sends every layer surface on the output a redundant
/// configure; a burst of those racing a client's ack against a superseded
/// serial is a fatal "wrong configure serial" protocol error.
unsafe fn commit_needs_rearrange(ls: *mut wlr::wlr_layer_surface_v1) -> bool {
    let placement = wlr::wlr_layer_surface_v1_state_field_WLR_LAYER_SURFACE_V1_STATE_DESIRED_SIZE
        | wlr::wlr_layer_surface_v1_state_field_WLR_LAYER_SURFACE_V1_STATE_ANCHOR
        | wlr::wlr_layer_surface_v1_state_field_WLR_LAYER_SURFACE_V1_STATE_EXCLUSIVE_ZONE
        | wlr::wlr_layer_surface_v1_state_field_WLR_LAYER_SURFACE_V1_STATE_MARGIN
        | wlr::wlr_layer_surface_v1_state_field_WLR_LAYER_SURFACE_V1_STATE_LAYER
        | wlr::wlr_layer_surface_v1_state_field_WLR_LAYER_SURFACE_V1_STATE_EXCLUSIVE_EDGE;
    (*ls).initial_commit || (*ls).current.committed & placement != 0
}

/// Place a layer surface by its anchors and margins within the output box
/// `full`, and shrink `usable` by its exclusive zone. This also sends the
/// configure that lets the client map.
pub(crate) unsafe fn configure(
    scene_ls: *mut wlr::wlr_scene_layer_surface_v1,
    full: wlr::wlr_box,
    usable: &mut wlr::wlr_box,
) {
    wlr::wlr_scene_layer_surface_v1_configure(scene_ls, &full, usable);
    // The surface may just have moved; lifted popups don't follow by
    // themselves.
    let popups = (*(*scene_ls).layer_surface).data as *mut LayerPopups;
    if !popups.is_null() {
        sync_popups(&*popups);
    }
}

// --- popups (a bar's tray menu, a panel's dropdown) --------------------------
//
// The scene helper covers the layer surface and its sub-surfaces only. A
// popup is a separate xdg_surface, so without this it maps, the client thinks
// its menu is open, and nothing is drawn. xdg_shell's new_popup can't place
// it either: a layer surface's popup has no parent then, and only gets one
// from get_popup, which raises the layer surface's own new_popup instead.

/// A layer surface's popups, reachable from `wlr_layer_surface_v1.data`
/// (which wlroots leaves to the compositor) for as long as it lives.
struct LayerPopups {
    /// Held directly rather than read through `scene_ls`: the scene helper
    /// frees itself on the same destroy signal, and its listener runs first.
    ls: *mut wlr::wlr_layer_surface_v1,
    scene_ls: *mut wlr::wlr_scene_layer_surface_v1,
    /// Null: popups go under the layer surface's own tree and move with it.
    /// Otherwise each popup gets a holder node in this tree, kept where the
    /// layer surface is, so a bottom-layer bar's menu paints over the windows
    /// it drops across instead of under them.
    popup_tree: *mut wlr::wlr_scene_tree,
    new_popup: *mut wl::Listener,
}

unsafe fn setup_popups(
    scene_ls: *mut wlr::wlr_scene_layer_surface_v1,
    popup_tree: *mut wlr::wlr_scene_tree,
) {
    let ls = (*scene_ls).layer_surface;
    let popups = Box::into_raw(Box::new(LayerPopups {
        ls,
        scene_ls,
        popup_tree,
        new_popup: ptr::null_mut(),
    }));
    let ud = popups as *mut c_void;
    (*popups).new_popup = wl::listen(&mut (*ls).events.new_popup, handle_new_popup, ud);
    wl::listen_once(&mut (*ls).events.destroy, handle_popups_destroy, ud);
    (*ls).data = ud;
}

unsafe extern "C" fn handle_popups_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let popups = Box::from_raw(userdata as *mut LayerPopups);
    (*popups.ls).data = ptr::null_mut();
    wl::remove(popups.new_popup);
}

unsafe extern "C" fn handle_new_popup(userdata: *mut c_void, data: *mut c_void) {
    let popups = &*(userdata as *mut LayerPopups);
    let popup = data as *mut wlr::wlr_xdg_popup;
    let mut parent = (*popups.scene_ls).tree;
    if !popups.popup_tree.is_null() {
        // The holder belongs to the popup, not the layer surface: wlroots
        // doesn't promise which of the two is destroyed first.
        let holder = wlr::wlr_scene_tree_create(popups.popup_tree);
        wl::listen_once(
            &mut (*popup).events.destroy,
            handle_holder_destroy,
            holder as *mut c_void,
        );
        parent = holder;
    }
    // Carried on `data` like every other popup's tree, so its submenus find
    // their parent the same way (xdg_shell.rs).
    (*(*popup).base).data = wlr::wlr_scene_xdg_surface_create(parent, (*popup).base) as *mut c_void;
    sync_popups(popups);
}

unsafe extern "C" fn handle_holder_destroy(userdata: *mut c_void, _data: *mut c_void) {
    // Takes the popup's scene tree with it, if wlroots hasn't already.
    let holder = userdata as *mut wlr::wlr_scene_tree;
    wlr::wlr_scene_node_destroy(&mut (*holder).node);
}

/// Move every lifted popup's holder to where the layer surface is now. A
/// popup's scene tree is a child of its holder (submenus nest inside that
/// tree and follow it), so the holder is that tree's parent.
unsafe fn sync_popups(popups: &LayerPopups) {
    if popups.popup_tree.is_null() {
        return;
    }
    let (mut lx, mut ly) = (0, 0);
    if !wlr::wlr_scene_node_coords(&mut (*(*popups.scene_ls).tree).node, &mut lx, &mut ly) {
        return;
    }
    let link = std::mem::offset_of!(wlr::wlr_xdg_popup, link);
    for popup in wl::items::<wlr::wlr_xdg_popup>(&mut (*popups.ls).popups, link) {
        let tree = (*(*popup).base).data as *mut wlr::wlr_scene_tree;
        if !tree.is_null() && !(*tree).node.parent.is_null() {
            wlr::wlr_scene_node_set_position(&mut (*(*tree).node.parent).node, lx, ly);
        }
    }
}

/// Where a popup on the layer surface `surface` is anchored: the layout
/// position of the surface's origin, and its output. None when `surface`
/// isn't a layer surface of ours on an output.
pub(crate) unsafe fn popup_anchor(
    surface: *mut wlr::wlr_surface,
) -> Option<(i32, i32, *mut wlr::wlr_output)> {
    let ls = wlr::wlr_layer_surface_v1_try_from_wlr_surface(surface);
    if ls.is_null() || (*ls).data.is_null() || (*ls).output.is_null() {
        return None;
    }
    let popups = &*((*ls).data as *mut LayerPopups);
    // A layer surface has no window geometry: its tree's origin, which
    // `configure` places, is the surface origin.
    let (mut lx, mut ly) = (0, 0);
    if !wlr::wlr_scene_node_coords(&mut (*(*popups.scene_ls).tree).node, &mut lx, &mut ly) {
        return None;
    }
    Some((lx, ly, (*ls).output))
}
