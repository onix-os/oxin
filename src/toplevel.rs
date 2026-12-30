//! xdg-shell application windows: creation, map/unmap/destroy, removal.

use crate::config::ScratchpadPosition;
use crate::keybindings::focus_index;
use crate::state::*;
use crate::tiling::{
    active_output, active_workspace, inset_for_border, predict_tile_rect, refresh, tree_track,
    tree_untrack, workspace_of,
};
use crate::{wl, wlr, xdg_shell};
use std::ffi::CStr;
use std::os::raw::c_void;
use std::ptr;

/// Start tracking a window, on no workspace yet and listening to nothing:
/// its shell's code does that. Freed by `destroyed`.
pub(crate) fn new_toplevel(
    server: *mut Server,
    shell: Shell,
    scene_tree: *mut wlr::wlr_scene_tree,
) -> *mut Toplevel {
    let tl = Box::into_raw(Box::new(Toplevel {
        server,
        shell,
        scene_tree,
        x: 0,
        y: 0,
        w: 0,
        h: 0,
        fullscreen: false,
        floating: false,
        scratchpad: None,
        pass_keys: false,
        committed_size: (0, 0),
        commit_listener: ptr::null_mut(),
        map_listener: ptr::null_mut(),
        unmap_listener: ptr::null_mut(),
        destroy_listener: ptr::null_mut(),
        fullscreen_listener: ptr::null_mut(),
        subsurface_listener: ptr::null_mut(),
        subsurface_watches: Vec::new(),
        shell_listeners: Vec::new(),
        border: ptr::null_mut(),
        anim: Default::default(),
        capture: Default::default(),
    }));
    // SAFETY: just made, and its shell's object exists.
    unsafe { crate::window_capture::created(tl) };
    tl
}

/// A client created an application window (toplevel).
pub(crate) unsafe extern "C" fn handle_new_toplevel(userdata: *mut c_void, data: *mut c_void) {
    let server = userdata as *mut Server;
    let toplevel = data as *mut wlr::wlr_xdg_toplevel;

    // Give it a scene node, then track it in Rust. We don't add it to the
    // layout yet — that happens on map, when it actually has content.
    let scene_tree = xdg_shell::add_toplevel_tree((*server).tree_normal, toplevel);
    let tl = new_toplevel(server, Shell::Xdg(toplevel), scene_tree);

    // Listen for its lifecycle so Rust can keep the window list current. We keep
    // the listener handles to unregister them on destroy.
    let ud = tl as *mut c_void;
    let root = xdg_shell::surface(toplevel);
    watch_surface(tl);
    (*tl).map_listener = wl::listen(&mut (*root).events.map, handle_map, ud);
    (*tl).unmap_listener = wl::listen(&mut (*root).events.unmap, handle_unmap, ud);
    (*tl).destroy_listener = wl::listen(&mut (*toplevel).events.destroy, handle_destroy, ud);
    // Entering *or* leaving fullscreen; every request must be answered with
    // a configure.
    (*tl).fullscreen_listener = wl::listen(
        &mut (*toplevel).events.request_fullscreen,
        handle_request_fullscreen,
        ud,
    );
}

/// Start listening to the window's surfaces, after its scene tree exists:
/// every commit of the root (`handle_commit`: an xdg window's first is
/// answered with a configure of its predicted tile size, so its first frame
/// is already right), and of each subsurface. Window opacity has to be
/// reapplied on a subsurface's own commit, not just the root's: wlroots
/// resets a surface's scene opacity whenever it commits, and a
/// desynchronized subsurface commits on its own. These go after the scene
/// tree's own listeners on the same signals — see
/// reorder_listeners_after_scene_rebuild. A client may also have added
/// subsurfaces before giving the surface this role; those are picked up by
/// walking what's already there.
pub(crate) unsafe fn watch_surface(tl: *mut Toplevel) {
    let ud = tl as *mut c_void;
    let root = crate::window::surface(tl);
    (*tl).commit_listener = wl::listen(&mut (*root).events.commit, handle_commit, ud);
    (*tl).subsurface_listener = wl::listen(
        &mut (*root).events.new_subsurface,
        handle_new_subsurface,
        ud,
    );
    for subsurface in xdg_shell::subsurfaces(root) {
        handle_new_subsurface(ud, subsurface as *mut c_void);
    }
}

/// A client added a wl_subsurface to a surface this toplevel already watches
/// (the root the first time, or recursively a subsurface of a subsurface).
/// Tracks it so its own commits reapply the window's opacity, and its own
/// destroy drops the listeners.
unsafe extern "C" fn handle_new_subsurface(userdata: *mut c_void, data: *mut c_void) {
    let tl = userdata as *mut Toplevel;
    let subsurface = data as *mut wlr::wlr_subsurface;
    let surface = (*subsurface).surface;
    // Reachable twice — through new_subsurface and through the walk of
    // already-present subsurfaces — so make the second arrival a no-op.
    if (*tl)
        .subsurface_watches
        .iter()
        .any(|&w| (*w).surface == surface)
    {
        return;
    }
    let watch = Box::into_raw(Box::new(SubsurfaceWatch {
        tl,
        surface,
        commit_listener: ptr::null_mut(),
        destroy_listener: ptr::null_mut(),
        new_subsurface_listener: ptr::null_mut(),
    }));
    let wd = watch as *mut c_void;
    let events = &mut (*surface).events;
    (*watch).commit_listener = wl::listen(&mut events.commit, handle_subsurface_commit, wd);
    (*watch).destroy_listener = wl::listen(
        &mut (*subsurface).events.destroy,
        handle_subsurface_destroy,
        wd,
    );
    (*watch).new_subsurface_listener =
        wl::listen(&mut events.new_subsurface, handle_new_subsurface, userdata);
    (*tl).subsurface_watches.push(watch);
    // Its own children that were added before the listener above existed
    // (wlroots emits new_subsurface once per subsurface, on its parent's
    // first commit after creation — a whole hierarchy built before one root
    // commit announces the deeper levels before this one).
    for child in xdg_shell::subsurfaces(surface) {
        handle_new_subsurface(userdata, child as *mut c_void);
    }
}

/// A tracked subsurface committed — on its own, if the client desynchronized
/// it, so the root's commit can't be relied on to cover it. On every commit
/// wlroots also resets that surface's scene buffer to full opacity; reapply
/// the window's.
unsafe extern "C" fn handle_subsurface_commit(userdata: *mut c_void, _data: *mut c_void) {
    let watch = userdata as *mut SubsurfaceWatch;
    let tl = (*watch).tl;
    Server::with((*tl).server, |server| apply_decorations(server, tl));
}

/// Our commit and new_subsurface listeners must run *after* wlroots' own scene
/// listeners on the same signals: wlroots' commit handler is what resets a
/// surface's scene buffer, and our opacity has to be set afterwards — run
/// first, it would just be overwritten (a wl_signal runs
/// its listeners in the order they were added). A new window gets that order
/// for free, since handle_new_toplevel creates the scene tree before adding
/// any listener. Rebuilding the scene tree (`handle_session_active`) adds
/// wlroots' listeners again, behind ours — so call this right after, to move
/// ours back to the end.
pub(crate) unsafe fn reorder_listeners_after_scene_rebuild(tl: *mut Toplevel) {
    let ud = tl as *mut c_void;
    let root = crate::window::surface(tl);
    wl::remove((*tl).commit_listener);
    (*tl).commit_listener = wl::listen(&mut (*root).events.commit, handle_commit, ud);
    wl::remove((*tl).subsurface_listener);
    (*tl).subsurface_listener = wl::listen(
        &mut (*root).events.new_subsurface,
        handle_new_subsurface,
        ud,
    );
    for &watch in &(*tl).subsurface_watches {
        let wd = watch as *mut c_void;
        let events = &mut (*(*watch).surface).events;
        wl::remove((*watch).commit_listener);
        (*watch).commit_listener = wl::listen(&mut events.commit, handle_subsurface_commit, wd);
        wl::remove((*watch).new_subsurface_listener);
        (*watch).new_subsurface_listener =
            wl::listen(&mut events.new_subsurface, handle_new_subsurface, ud);
    }
}

/// A tracked subsurface was destroyed: drop its listeners.
unsafe extern "C" fn handle_subsurface_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let watch = userdata as *mut SubsurfaceWatch;
    let tl = (*watch).tl;
    wl::remove((*watch).commit_listener);
    wl::remove((*watch).destroy_listener);
    wl::remove((*watch).new_subsurface_listener);
    (*tl).subsurface_watches.retain(|&w| w != watch);
    drop(Box::from_raw(watch));
}

/// The scene layer `tl` paints in, for its state and its workspace: a
/// special workspace's windows paint above everything of their output's
/// own (`Server::tree_special_dim` and on).
pub(crate) unsafe fn layer(server: &Server, tl: *mut Toplevel) -> *mut wlr::wlr_scene_tree {
    let special = workspace_of(server, tl).is_some_and(|id| server.workspaces[id].special);
    layer_for(server, tl, special)
}

/// `layer`, for a window known to be on a special workspace or not.
pub(crate) unsafe fn layer_for(
    server: &Server,
    tl: *mut Toplevel,
    special: bool,
) -> *mut wlr::wlr_scene_tree {
    match (special, (*tl).fullscreen, (*tl).floating) {
        (false, true, _) => server.tree_fullscreen,
        (false, false, true) => server.tree_floating,
        (false, false, false) => server.tree_normal,
        (true, true, _) => server.tree_special_fullscreen,
        (true, false, true) => server.tree_special_floating,
        (true, false, false) => server.tree_special_normal,
    }
}

/// Put a window into or out of fullscreen: full output box, painted above
/// layer-shell bars (the `tree_fullscreen` scene layer). Also answers the
/// client — the protocol requires every state request to get a configure,
/// which `window::set_fullscreen` sends.
pub(crate) unsafe fn set_fullscreen(server: &mut Server, tl: *mut Toplevel, on: bool) {
    if (*tl).fullscreen == on {
        // Still answer the request (a configure is mandatory either way).
        crate::window::set_fullscreen(tl, on);
        return;
    }
    // Untrack/track around the flag flip: tiled_position (which both read)
    // needs to see the state from the side it's being called on.
    let ws_idx = workspace_of(server, tl);
    if on && !(*tl).floating {
        if let Some(a) = ws_idx {
            tree_untrack(&mut server.workspaces[a], tl);
        }
    }
    (*tl).fullscreen = on;
    crate::window::set_fullscreen(tl, on);
    crate::scene::reparent_tree((*tl).scene_tree, layer(server, tl));
    if !on && !(*tl).floating {
        if let Some(a) = ws_idx {
            tree_track(&mut server.workspaces[a], tl);
        }
    }
    refresh(server);
    // A floating window keeps no protocol-side size when fullscreen ends
    // (refresh skips it), so restore its remembered floating rect itself.
    if !on && (*tl).floating {
        place_floating(server, tl, (*tl).w, (*tl).h);
    }
    println!("0xin: fullscreen {}", if on { "on" } else { "off" });
}

/// Toggle `tl` as the sole visible window on its workspace. Unlike
/// `set_fullscreen`, this never touches the split tree, never reparents the
/// scene node, and never tells the client it's protocol-fullscreen (an
/// ordinary resize configure only) — it just hides every sibling's scene
/// node and sizes `tl` to the usable area (respecting layer-shell bars). A
/// no-op for floating/fullscreen windows (solo only applies to tiled ones)
/// and for a redundant on/off flip.
pub(crate) unsafe fn set_solo(server: &mut Server, tl: *mut Toplevel, on: bool) {
    if (*tl).fullscreen || (*tl).floating {
        return;
    }
    let Some(a) = workspace_of(server, tl) else {
        return;
    };
    let current = server.workspaces[a].solo;
    if on == (current == Some(tl)) {
        return;
    }
    server.workspaces[a].solo = if on { Some(tl) } else { None };
    refresh(server);
    println!("0xin: solo {}", if on { "on" } else { "off" });
}

/// Float or re-tile a window. Floating windows keep their own size (no tiled
/// states, configures are hints), paint above tiled ones (the `tree_floating`
/// scene layer), and hold no leaf in the split tree; re-tiling restores the
/// tiled states so `refresh()`'s sizes bind again. Re-tiling a scratchpad
/// also makes it an ordinary window: its toggle starts a fresh one.
pub(crate) unsafe fn set_floating(server: &mut Server, tl: *mut Toplevel, on: bool) {
    if (*tl).floating == on {
        return;
    }
    // Same untrack-before/track-after split as set_fullscreen, and for the
    // same reason: tiled_position needs to see the pre-flip state to find
    // the leaf, and the post-flip state to know where it belongs again.
    let ws_idx = workspace_of(server, tl);
    if on && !(*tl).fullscreen {
        if let Some(a) = ws_idx {
            tree_untrack(&mut server.workspaces[a], tl);
            // Floating a solo'd window would otherwise leave solo's forced
            // full-usable-rect placement fighting place_floating's centered
            // sizing on every refresh — end solo instead.
            if server.workspaces[a].solo == Some(tl) {
                server.workspaces[a].solo = None;
            }
        }
    }
    (*tl).floating = on;
    if !(*tl).fullscreen {
        crate::scene::reparent_tree((*tl).scene_tree, layer(server, tl));
    }
    if on {
        // The configured default floating size, centered — not the size it
        // happened to have as a tile.
        crate::window::set_tiled(tl, false);
        let (w, h) = float_default_size(server);
        place_floating(server, tl, w, h);
    } else {
        if let Some(name) = (*tl).scratchpad.take() {
            println!("0xin: scratchpad {name}: tiled, now an ordinary window");
        }
        crate::window::set_tiled(tl, true);
        if !(*tl).fullscreen {
            if let Some(a) = ws_idx {
                tree_track(&mut server.workspaces[a], tl);
            }
        }
    }
    refresh(server);
    println!("0xin: floating {}", if on { "on" } else { "off" });
}

/// Center a floating window (at `w`×`h`) in the active output's usable area
/// and record the rect. Floating sizes are the client's own, but a window
/// with a remembered size larger than the output (file pickers, browsers)
/// would center with its header pushed off-screen — so cap the size hint to
/// the usable area and clamp the position into it. The hint is non-binding
/// (no tiled states); the position clamp is what guarantees the top-left
/// corner stays reachable either way.
unsafe fn place_floating(server: &Server, tl: *mut Toplevel, w: i32, h: i32) {
    place_floating_at(server, tl, w, h, ScratchpadPosition::Center);
}

/// The box a floating window placed `at` fits in on output `o`: the usable
/// area; or for a drop-down (`Top`), the box a lone tile gets of it, less
/// the outer gap, so the drop-down lines up with the tiles under a bar.
pub(crate) fn placement_area(
    server: &Server,
    o: &Output,
    at: ScratchpadPosition,
) -> (i32, i32, i32, i32) {
    match at {
        ScratchpadPosition::Center => (o.ux, o.uy, o.uw, o.uh),
        ScratchpadPosition::Top => crate::layout::tree_rects(
            &crate::layout::Node::Leaf,
            o.ux,
            o.uy,
            o.uw,
            o.uh,
            server.config.gap,
        )[0],
    }
}

/// `place_floating`, or with `ScratchpadPosition::Top` against the top of
/// the tiles' area instead of the middle of the usable one (a drop-down).
pub(crate) unsafe fn place_floating_at(
    server: &Server,
    tl: *mut Toplevel,
    w: i32,
    h: i32,
    at: ScratchpadPosition,
) {
    if server.outputs.is_empty() {
        return;
    }
    let o = &server.outputs[active_output(server)];
    let (ax, ay, aw, ah) = placement_area(server, o, at);
    // The border goes outside the window, and it has to fit as well.
    let bw = server.config.border_width;
    let (w, h) = (w.min(aw - 2 * bw).max(1), h.min(ah - 2 * bw).max(1));
    let x = (ax + (aw - w) / 2).max(ax + bw);
    let y = match at {
        ScratchpadPosition::Center => (ay + (ah - h) / 2).max(ay + bw),
        ScratchpadPosition::Top => ay + bw,
    };
    crate::anim::place(server, tl, crate::anim::Rect { x, y, w, h });
    crate::window::set_size(tl, w, h);
    crate::scene::set_tree_clip((*tl).scene_tree, 0, 0);
}

/// Clamp a floating window's position into the usable area of the output
/// currently showing its workspace (so it can't be pushed under a bar or off
/// the screen). Position passes through unchanged when the workspace isn't
/// on any output. Shared by keyboard nudges and pointer-grab moves.
pub(crate) unsafe fn clamp_floating(
    server: &Server,
    tl: *mut Toplevel,
    x: i32,
    y: i32,
) -> (i32, i32) {
    let Some(ws_idx) = workspace_of(server, tl) else {
        return (x, y);
    };
    let Some(o) = crate::workspaces::showing(server, ws_idx).map(|out| &server.outputs[out]) else {
        return (x, y);
    };
    // Border included: it sits outside the window's own rect.
    let bw = server.config.border_width;
    let (left, top) = (o.ux + bw, o.uy + bw);
    (
        x.clamp(left, (o.ux + o.uw - bw - (*tl).w).max(left)),
        y.clamp(top, (o.uy + o.uh - bw - (*tl).h).max(top)),
    )
}

/// Does this window float *at its own natural size*? True for dialogs (a
/// parent toplevel is set — file pickers, "Save as…") and windows declaring
/// a fixed size: their size is exactly what floating exists to preserve.
/// Checked on the initial commit (the first configure already differs) and
/// re-checked on map for a late-set parent.
unsafe fn floats_naturally(tl: *mut Toplevel) -> bool {
    crate::window::is_dialog(tl) || crate::window::fixed_size(tl)
}

/// The configured default floating size (`float_size`, percentages) applied
/// to the active output's usable area. (0, 0) — "client decides" — when no
/// output exists yet.
unsafe fn float_default_size(server: &Server) -> (i32, i32) {
    if server.outputs.is_empty() {
        return (0, 0);
    }
    let o = &server.outputs[active_output(server)];
    let (pw, ph) = server.config.float_size;
    (o.uw * pw / 100, o.uh * ph / 100)
}

/// The client asked to enter or leave fullscreen (e.g. F11). Apply whatever
/// it requested; the answer-configure happens inside set_fullscreen.
///
/// **Not before the first commit.** A client launched fullscreen may ask
/// before its surface is initialized (the `fullscreen-early` scenario's does;
/// foot waits for its first commit), and the configure set_fullscreen
/// schedules would then abort the compositor. Its request stays in
/// `requested` and `handle_map` applies it.
pub(crate) unsafe extern "C" fn handle_request_fullscreen(
    userdata: *mut c_void,
    _data: *mut c_void,
) {
    let tl = userdata as *mut Toplevel;
    if !crate::window::configurable(tl) {
        return;
    }
    let (_held, server) = Server::enter((*tl).server);
    let want = crate::window::requested_fullscreen(tl);
    set_fullscreen(server, tl, want);
}

/// Apply the configured opacity and border to `tl`. (Corners are rounded
/// while each frame is drawn — `crate::render` — so there is nothing to do
/// for them here.)
///
/// Run on every commit of the window's root surface or any of its
/// subsurfaces, because wlroots resets a committed surface's opacity, and a
/// new size moves the border; for every window when a config reload changes
/// either; and as a window is shown (`refresh`). Cheap when nothing changed:
/// the border only redraws its corners when their size or color changes.
pub(crate) unsafe fn apply_decorations(server: &Server, tl: *mut Toplevel) {
    crate::scene::set_tree_opacity((*tl).scene_tree, server.config.window_opacity);
    apply_border(server, tl);
}

/// Show `tl`'s border at its current size, in the focused or unfocused
/// color — or hide it: no border configured, fullscreen, or unmapped.
pub(crate) unsafe fn apply_border(server: &Server, tl: *mut Toplevel) {
    let cfg = &server.config;
    let width = if (*tl).fullscreen {
        0
    } else {
        cfg.border_width
    };
    if width == 0 && (*tl).border.is_null() {
        return; // never had one, so nothing to hide either
    }
    // Rounded only when the window's own corners are: only our renderer
    // rounds them, and a round border around square corners leaves gaps.
    let radius = if server.own_render.active() {
        cfg.corner_radius
    } else {
        0
    };
    let (r, g, b) = if server.focused_tl == tl {
        cfg.border_color_focused
    } else {
        cfg.border_color_unfocused
    };
    // Gliding, it goes round the box the window is drawn in, which only our
    // renderer stretches the window's content to.
    let size = if server.own_render.active() {
        crate::anim::drawn_size(tl)
    } else {
        None
    };
    crate::border::update(
        &mut (*tl).border,
        (*tl).scene_tree,
        tl,
        size,
        width,
        radius,
        (r, g, b),
    );
}

/// The seat's keyboard focus moved — by a keybinding, a click, a tap, a
/// workspace switch, a lock screen, a layer surface taking the keyboard;
/// this signal sees all of them. wlroots emits it from inside the call that
/// moved focus, made by code that holds the `Server`, so the rest waits
/// until that is done (`crate::later`).
pub(crate) unsafe extern "C" fn handle_keyboard_focus_change(
    userdata: *mut c_void,
    _data: *mut c_void,
) {
    crate::later::run(userdata as *mut crate::later::Later, |server| {
        focus_changed(server)
    });
}

/// Catch up with where keyboard focus is now: repaint the borders of the
/// window that lost it and the one that has it, and report whether keys
/// pass through.
unsafe fn focus_changed(server: &mut Server) {
    let now = focused_window(server).unwrap_or(ptr::null_mut());
    let before = std::mem::replace(&mut server.focused_tl, now);
    // Whether keys pass through follows the focused surface.
    crate::keybindings::report_pass_keys(server);
    if before == now {
        return;
    }
    // An X11 app takes keys only once told it is the active window.
    if !before.is_null() {
        crate::window::activate(before, false);
    }
    if !now.is_null() {
        crate::window::activate(now, true);
    }
    for tl in [before, now] {
        if !tl.is_null() {
            apply_border(server, tl);
        }
    }
}

/// The window that has keyboard focus right now, as the seat has it.
/// `Server::focused_tl` catches up with it only once the current event is
/// done (`handle_keyboard_focus_change`).
pub(crate) unsafe fn focused_window(server: &Server) -> Option<*mut Toplevel> {
    let surface = (*server.seat).keyboard_state.focused_surface;
    if surface.is_null() {
        return None;
    }
    toplevel_from_surface(server, surface)
}

/// The toplevel whose root surface is `surface`, if we track one.
pub(crate) unsafe fn toplevel_from_surface(
    server: &Server,
    surface: *mut wlr::wlr_surface,
) -> Option<*mut Toplevel> {
    server
        .workspaces
        .values()
        .flat_map(|ws| ws.windows.iter().copied())
        .find(|&tl| crate::window::surface(tl) == surface)
}

/// Every commit of a window's root surface: its opacity and border catch
/// up, and the pointer looks again once it has a new size. An xdg window's
/// very first commit must be answered with a configure (or the client never
/// maps), and the size in it is the client's first real size hint
/// (`first_configure`).
pub(crate) unsafe extern "C" fn handle_commit(userdata: *mut c_void, _data: *mut c_void) {
    let tl = userdata as *mut Toplevel;
    let (_held, server) = Server::enter((*tl).server);
    // Surface buffers do not necessarily exist when the scene tree is first
    // created. Reapply on every commit so new buffers and subsurfaces inherit
    // the configured application opacity.
    apply_decorations(server, tl);

    // The layout pass rechecked the pointer before clients redrew at their new
    // size; a cursor near a tile edge could have hit the old one. Look again
    // once this window really has. A Mod+drag owns the cursor until it ends.
    let size = crate::window::window_box(tl);
    if let Some(size) = size.filter(|&size| size != (*tl).committed_size) {
        (*tl).committed_size = size;
        if server.grab == GrabMode::None {
            crate::cursor::rebase(server.cursor);
        }
    }

    if crate::window::initial_commit(tl) {
        first_configure(server, tl);
    }
}

/// Tell a window that hasn't mapped yet the size it will get, so its first
/// frame already fits: answering `0,0` ("pick your own size") lets clients
/// map at their remembered size, often larger than their tile, and some
/// (browsers) then mishandle the resize that follows on map. A tile is
/// predicted by appending it to the active workspace's split tree
/// (`predict_tile_rect`).
pub(crate) unsafe fn first_configure(server: &mut Server, tl: *mut Toplevel) {
    // Floating windows get the opposite treatment: no tiled states, and
    // either a 0,0 configure ("pick your own size" — dialogs and fixed-size
    // windows, whose natural size is the point) or the configured default
    // floating size (`float =` rule windows: ordinary apps told to float).
    // This is why detection happens here and not on map: the very first
    // configure already differs. A scratchpad floats at its own configured
    // size.
    if let Some(spec) = crate::scratchpad::claim(server, tl) {
        (*tl).floating = true;
        let (w, h) = crate::scratchpad::size(server, &spec);
        crate::window::set_size(tl, w, h);
        println!(
            "0xin: new window — scratchpad {}, initial configure {w}x{h}",
            spec.name
        );
        return;
    }
    if floats_naturally(tl) {
        (*tl).floating = true;
        crate::window::set_size(tl, 0, 0);
        println!("0xin: new window — floating, initial configure 0x0");
        return;
    }

    let (mut w, mut h) = (0, 0); // 0,0 = client decides (no output to predict from)
    if !server.outputs.is_empty() {
        let o = &server.outputs[active_output(server)];
        let ws = &server.workspaces[active_workspace(server)];
        let tile = predict_tile_rect(ws, o.ux, o.uy, o.uw, o.uh, server.config.gap);
        (_, _, w, h) = inset_for_border(tile, server.config.border_width);
    }
    // Tiled state makes the size binding: without it this configure has
    // floating semantics, and clients with a remembered size (Firefox) may
    // use that instead of what we send.
    crate::window::set_tiled(tl, true);
    crate::window::set_size(tl, w, h);
    println!("0xin: new window — initial configure {w}x{h}");
}

/// A window's surface became mapped.
unsafe extern "C" fn handle_map(userdata: *mut c_void, _data: *mut c_void) {
    let tl = userdata as *mut Toplevel;
    let (_held, server) = Server::enter((*tl).server);
    mapped(server, tl);
}

/// A window has content to show: add it to the focused output's workspace
/// (or the one a rule picks), re-tile and focus it.
pub(crate) unsafe fn mapped(server: &mut Server, tl: *mut Toplevel) {
    // Mapping is a final backstop after the client has attached its initial
    // buffer. Commits keep this updated for later buffer/subsurface changes.
    crate::scene::set_tree_opacity((*tl).scene_tree, server.config.window_opacity);
    crate::window_capture::mapped(server, tl);
    if server.outputs.is_empty() {
        return; // no monitor to place it on yet
    }
    // Claimed again for clients that set their app_id after the initial
    // commit. A scratchpad opens per its spec, and window rules don't apply
    // to it: it is already configured.
    let scratchpad = crate::scratchpad::claim(server, tl);
    if let Some(spec) = &scratchpad {
        server
            .scratchpad_spawning
            .retain(|(name, _)| *name != spec.name);
        (*tl).floating = true;
        crate::scene::reparent_tree((*tl).scene_tree, server.tree_floating);
        crate::scratchpad::place(server, tl, spec);
    }
    // Backstop for clients that set their dialog parent (or committed their
    // fixed size) after the initial commit — complete by map time.
    if !(*tl).floating && floats_naturally(tl) {
        (*tl).floating = true;
    }
    if (*tl).floating && scratchpad.is_none() {
        // Center it at the natural size the client just committed, above
        // the tiled windows.
        crate::scene::reparent_tree((*tl).scene_tree, server.tree_floating);
        let (w, h) = crate::window::geometry(tl);
        place_floating(server, tl, w, h);
    }
    let mut a = active_workspace(server);

    // Ask the config what to do with this window, before it is placed. Ahead
    // of `refresh` on purpose: a rule that sends it to another workspace would
    // otherwise show up as a visible tile-then-move.
    let rule = match scratchpad {
        Some(_) => None,
        None => crate::lua::run_window(server, &window_record(server, tl, a)),
    };
    if let Some(rule) = rule {
        if let Some(float) = rule.float {
            (*tl).floating = float;
            if float {
                crate::scene::reparent_tree((*tl).scene_tree, server.tree_floating);
                let (w, h) = crate::window::geometry(tl);
                place_floating(server, tl, w, h);
            }
        }
        if let Some(ws) = rule.workspace {
            // 1-based in a config, 0-based here. Any number will do: one
            // that does not exist yet is made on the focused output.
            a = (ws - 1).clamp(0, MAX_WORKSPACE as i64 - 1) as usize;
        }
    }

    let here = active_output(server);
    if !server.workspaces.contains(a) || !server.workspaces[a].special {
        crate::workspaces::ensure(server, a, here);
    }
    if (*tl).floating {
        // Centred on the focused output above; a rule may have sent it to a
        // workspace that belongs to another one.
        crate::workspaces::carry_floating_to(server, tl, here, a);
    }
    server.workspaces[a].windows.push(tl);
    if !(*tl).floating {
        tree_track(&mut server.workspaces[a], tl);
    }
    refresh(server);
    // Fade and grow in, if it is on screen; a rule may have sent it to a
    // workspace that isn't.
    if (*(*tl).scene_tree).node.enabled {
        crate::anim::open(server, tl);
    }
    // Only focus it if it actually landed on the workspace we are looking at;
    // a rule may have sent it elsewhere.
    if a == active_workspace(server) {
        focus_index(server, server.workspaces[a].windows.len() - 1);
    }
    println!(
        "0xin: window mapped — ws {} now {} ({})",
        crate::workspaces::label(server, a),
        server.workspaces[a].windows.len(),
        if (*tl).floating { "floating" } else { "tiled" }
    );
    let record = window_record(server, tl, a);
    crate::events::emit(
        server,
        "openwindow",
        &format!(
            "{} {} {} {}",
            crate::workspaces::label(server, a),
            if record.floating { "floating" } else { "tiled" },
            record.app_id.as_deref().unwrap_or(""),
            record.title.as_deref().unwrap_or(""),
        ),
    );
    // A client may request fullscreen before it maps (e.g. launched with
    // --fullscreen); the request struct is meant to be checked on map.
    if crate::window::requested_fullscreen(tl) {
        set_fullscreen(server, tl, true);
    }
}

/// A window's surface was unmapped (hidden).
unsafe extern "C" fn handle_unmap(userdata: *mut c_void, _data: *mut c_void) {
    let tl = userdata as *mut Toplevel;
    let (_held, server) = Server::enter((*tl).server);
    unmapped(server, tl);
}

/// A window has nothing to show any more: drop it from the layout.
pub(crate) unsafe fn unmapped(server: &mut Server, tl: *mut Toplevel) {
    crate::window_capture::unmapped(tl);
    // Captured before `remove_window` frees the tracking that identifies it.
    let owner = server
        .workspaces
        .iter()
        .find(|(_, ws)| ws.windows.contains(&tl))
        .map(|(id, _)| id);
    if let Some(id) = owner {
        let record = window_record(server, tl, id);
        crate::events::emit(
            server,
            "closewindow",
            &format!(
                "{} {}",
                record.app_id.as_deref().unwrap_or(""),
                record.title.as_deref().unwrap_or(""),
            ),
        );
    }
    // Fade it out from where it is, before it leaves the layout.
    crate::anim::close(server, tl);
    remove_window(server, tl);
    // Unmapped now, so this hides it: the window's own surfaces hide
    // themselves, but nothing hides the border's tree for us.
    apply_border(server, tl);
}

/// A window was destroyed: unregister its listeners, drop it from the layout,
/// and free our tracking.
unsafe extern "C" fn handle_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let tl = userdata as *mut Toplevel;
    let (_held, server) = Server::enter((*tl).server);
    // Remove every listener we put on this window before wlroots frees it.
    wl::remove((*tl).map_listener);
    wl::remove((*tl).unmap_listener);
    wl::remove((*tl).destroy_listener);
    wl::remove((*tl).fullscreen_listener);
    forget_surface(tl);
    destroyed(server, tl);
}

/// Stop listening to the window's surfaces: commits, new subsurfaces, and
/// each tracked subsurface's own 3 listeners, freeing its box. Done when
/// the window goes rather than relying on each subsurface's own destroy to
/// fire first (wlroots tears down a surface's subsurfaces along with it, in
/// an order this code should not depend on); an X11 window's surface also
/// goes each time it unmaps.
pub(crate) unsafe fn forget_surface(tl: *mut Toplevel) {
    wl::remove((*tl).commit_listener);
    wl::remove((*tl).subsurface_listener);
    (*tl).commit_listener = ptr::null_mut();
    (*tl).subsurface_listener = ptr::null_mut();
    for watch in (*tl).subsurface_watches.drain(..) {
        wl::remove((*watch).commit_listener);
        wl::remove((*watch).destroy_listener);
        wl::remove((*watch).new_subsurface_listener);
        drop(Box::from_raw(watch));
    }
}

/// The window is gone, its shell's listeners removed: drop it from the
/// layout and free our tracking.
pub(crate) unsafe fn destroyed(server: &mut Server, tl: *mut Toplevel) {
    crate::window_capture::destroyed(tl);
    crate::border::destroy((*tl).border);
    (*tl).border = ptr::null_mut();
    // Before remove_window: the focus it hands on to the next window would
    // otherwise repaint this one's border as it goes. Not done at unmap — a
    // window that unmaps and maps again can keep keyboard focus throughout,
    // and wlroots reports no change for that.
    if server.focused_tl == tl {
        server.focused_tl = ptr::null_mut();
    }
    remove_window(server, tl);
    drop(Box::from_raw(tl));
}

/// Remove a window from whichever workspace holds it, then re-tile and focus.
unsafe fn remove_window(server: &mut Server, tl: *mut Toplevel) {
    // If it's the window being dragged, the grab dies with it — otherwise
    // the next motion event dereferences a freed Toplevel.
    if server.grab_tl == tl {
        crate::input::end_grab(server);
    }
    // Only the window you were in hands focus on; one closing behind it
    // leaves focus where it is.
    let had_focus = focused_window(server) == Some(tl);
    crate::workspaces::detach(server, tl);
    // A hidden scratchpad is on no workspace; it can still go away.
    server.scratchpad_hidden.retain(|&w| w != tl);
    refresh(server);
    if !server.outputs.is_empty() {
        let a = active_workspace(server);
        if had_focus {
            crate::workspaces::refocus(server, a);
        } else if !server.workspaces[a].windows.is_empty() {
            let f = server.workspaces[a].focused;
            focus_index(server, f);
        }
    }
}

/// Describe a freshly-mapped window for `oxin.on.window`.
unsafe fn window_record(
    server: &Server,
    tl: *mut Toplevel,
    workspace: usize,
) -> crate::lua::events::WindowRecord {
    let special = server
        .workspaces
        .get(workspace)
        .is_some_and(|ws| ws.special);
    let text = |p: *const std::os::raw::c_char| {
        (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
    };
    crate::lua::events::WindowRecord {
        app_id: text(crate::window::app_id(tl)),
        title: text(crate::window::title(tl)),
        // 1-based, matching how a config numbers workspaces everywhere else;
        // a special workspace has no number.
        workspace: (!special).then_some(workspace as i64 + 1),
        special,
        floating: (*tl).floating,
    }
}
