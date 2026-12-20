//! Tiling orchestration: bridges live compositor state (`Server`,
//! `Workspace`, `Toplevel`) to the split tree in `layout.rs` — keeping each
//! workspace's tree in sync as windows come and go, and applying its output
//! to the scene. Also directional focus/move and layer-shell arrangement.

use crate::config::Direction;
use crate::layout::{tree_insert_at, tree_leaf_count, tree_rects, tree_remove, Node};
use crate::scene;
use crate::state::*;
use crate::wlr;

/// Recompute the whole picture: drop workspaces that no longer exist, hide
/// windows whose workspace isn't on any output, then tile each output's
/// workspace from its split tree. Called after any change to windows,
/// workspaces or outputs.
pub(crate) unsafe fn refresh(server: &mut Server) {
    crate::workspaces::prune(server);
    // Each output's dim, over what it shows while its special workspace is
    // open over that.
    for o in &server.outputs {
        if !o.dim.is_null() {
            crate::scene::set_rect_enabled(o.dim, o.special_shown);
        }
    }
    // Each layer surface in the tree its layer paints in: an output's bars
    // over its special workspace while that is open, so they can still be
    // used; a surface that changed layer into its new one.
    for &ls in &server.layers {
        let l = &*ls;
        let tree = (*l.scene_ls).tree;
        let want = crate::layer_shell::tree_for(
            server,
            (*l.wlr_layer_surface).pending.layer,
            l.wlr_output,
        );
        if !tree.is_null() && (*tree).node.parent != want {
            crate::scene::reparent_tree(tree, want);
        }
    }
    // A window is visible iff its workspace is currently shown on some output
    // (an open special workspace too).
    for (wi, ws) in server.workspaces.iter() {
        // Or still sliding out of the output that showed it.
        let shown = crate::workspaces::showing(server, wi).is_some()
            || crate::anim::sliding_out(server, wi);
        for &tl in &ws.windows {
            let visible = shown
                && match ws.solo {
                    Some(solo_tl) => tl == solo_tl || (*tl).fullscreen,
                    None => true,
                };
            crate::scene::set_tree_enabled((*tl).scene_tree, visible);
            // In the layer its workspace paints in: a window that moved to or
            // from a special workspace changes layer here.
            let layer = crate::toplevel::layer_for(server, tl, ws.special);
            if !layer.is_null() && (*(*tl).scene_tree).node.parent != layer {
                crate::scene::reparent_tree((*tl).scene_tree, layer);
            }
            // Commits made while hidden left the client's own, unmasked
            // buffers in the scene (masking skips hidden trees), and a
            // rebuilt scene tree starts without opacity or masks — catch up
            // as it's shown. Cheap when there's nothing to catch up on.
            if visible {
                crate::toplevel::apply_decorations(server, tl);
            } else {
                // Shown again, it appears in its place rather than gliding
                // there from wherever it was.
                crate::anim::forget(tl);
            }
        }
    }

    let gap = server.config.gap;
    let bw = server.config.border_width;
    // What each output shows, its special workspace while open, and what
    // slides out of it or a swipe drags in (`crate::anim`), which must be
    // where it belongs too.
    let shown: Vec<(usize, usize)> = (0..server.outputs.len())
        .map(|out| (out, server.outputs[out].workspace))
        .chain(
            (0..server.outputs.len())
                .filter(|&out| server.outputs[out].special_shown)
                .map(|out| (out, crate::workspaces::shown_on(server, out))),
        )
        .chain(crate::anim::sliding_out_on(server))
        .collect();
    for (out, wi) in shown {
        let o = &server.outputs[out];
        let Some(ws) = server.workspaces.get(wi) else {
            continue;
        };
        if ws.windows.is_empty() {
            continue;
        }

        let place = |tl: *mut Toplevel, x: i32, y: i32, w: i32, h: i32| {
            crate::anim::place(server, tl, crate::anim::Rect { x, y, w, h });
            crate::window::set_size(tl, w, h);
            // TEMP TEST: disabled to check if clip is cropping Firefox's content.
            // crate::scene::set_tree_clip((*tl).scene_tree, w, h);
        };

        // Three kinds of window: fullscreen ones cover the output's full box
        // (over bars — their scene trees live in tree_fullscreen, above
        // layer-shell top); floating ones keep the rect they already have
        // (their size is the client's own; only their recorded position is
        // applied here); the rest tile in the usable area as usual.
        for &tl in ws.windows.iter().filter(|&&tl| (*tl).fullscreen) {
            place(tl, o.x, o.y, o.w, o.h);
        }
        // Re-applied because moving a workspace to another output changes
        // the recorded position without touching the scene
        // (`workspaces::move_to_output`).
        for &tl in ws
            .windows
            .iter()
            .filter(|&&tl| (*tl).floating && !(*tl).fullscreen)
        {
            let at = crate::anim::Rect {
                x: (*tl).x,
                y: (*tl).y,
                w: (*tl).w,
                h: (*tl).h,
            };
            crate::anim::place(server, tl, at);
        }

        if let Some(solo_tl) = ws.solo {
            // solo_tl is never fullscreen (set_solo excludes it) — the
            // branch above already placed any genuinely-fullscreen window on
            // this workspace. Give the solo target the box a lone tile gets:
            // the usable area less the outer gap (not the full output box —
            // solo isn't meant to be true fullscreen), and skip the normal
            // tiled placement entirely for this output.
            let tile = tree_rects(&Node::Leaf, o.ux, o.uy, o.uw, o.uh, gap)[0];
            let (x, y, w, h) = inset_for_border(tile, bw);
            place(solo_tl, x, y, w, h);
            continue;
        }

        let tiled = tiled_windows(ws);
        let rects = match &ws.tree {
            Some(t) => tree_rects(t, o.ux, o.uy, o.uw, o.uh, gap),
            None => Vec::new(),
        };
        for (&tl, &tile) in tiled.iter().zip(&rects) {
            let (x, y, w, h) = inset_for_border(tile, bw);
            place(tl, x, y, w, h);
        }
    }

    // Windows moved under a cursor that did not: point the pointer at what is
    // under it now, so scrolls reach a visible window and — with
    // focus_follows_mouse — the next nudge is not mistaken for entering it.
    // A Mod+drag owns the cursor until it ends.
    if server.grab == GrabMode::None {
        crate::cursor::rebase(server.cursor);
    }
}

/// The window's own rect within a tile: the border takes `border_width` on
/// every side, so it never reaches into the gap or past the screen edge, and
/// `gap` stays the space between two borders. Fullscreen windows have no
/// border and get no inset.
pub(crate) fn inset_for_border(
    (x, y, w, h): (i32, i32, i32, i32),
    border_width: i32,
) -> (i32, i32, i32, i32) {
    (
        x + border_width,
        y + border_width,
        (w - 2 * border_width).max(1),
        (h - 2 * border_width).max(1),
    )
}

/// The windows of a workspace that are tiled — neither fullscreen nor
/// floating — in stacking order; the same order the split tree's leaves are
/// in. Shared by `refresh()`, `tiled_position`, and the initial-configure
/// tile prediction (`toplevel::handle_commit`), so nothing can drift apart.
pub(crate) unsafe fn tiled_windows(ws: &Workspace) -> Vec<*mut Toplevel> {
    ws.windows
        .iter()
        .copied()
        .filter(|&tl| !(*tl).fullscreen && !(*tl).floating)
        .collect()
}

/// `tl`'s index among its workspace's tiled windows right now — its leaf
/// position in the split tree — or `None` if it's floating or fullscreen.
pub(crate) unsafe fn tiled_position(ws: &Workspace, tl: *mut Toplevel) -> Option<usize> {
    tiled_windows(ws).iter().position(|&w| w == tl)
}

/// Remove `tl`'s leaf from `ws`'s tree. Call *before* flipping whatever flag
/// (`floating`/`fullscreen`) is about to take it out of the tiled set — the
/// lookup needs the old state to still find it.
pub(crate) unsafe fn tree_untrack(ws: &mut Workspace, tl: *mut Toplevel) {
    if let Some(p) = tiled_position(ws, tl) {
        ws.tree = tree_remove(ws.tree.take(), p);
    }
}

/// Insert a leaf for `tl` into `ws`'s tree, at the position its (already
/// updated) tiled state puts it among the workspace's other tiled windows.
/// Call *after* flipping the flag that just made it tiled again.
pub(crate) unsafe fn tree_track(ws: &mut Workspace, tl: *mut Toplevel) {
    if let Some(p) = tiled_position(ws, tl) {
        ws.tree = Some(tree_insert_at(ws.tree.take(), p, ws.first_split_vertical));
    }
}

/// Which workspace currently holds `tl`, if any.
pub(crate) unsafe fn workspace_of(server: &Server, tl: *mut Toplevel) -> Option<usize> {
    server
        .workspaces
        .iter()
        .find(|(_, ws)| ws.windows.contains(&tl))
        .map(|(id, _)| id)
}

/// The rect a new tiled window would get if it mapped onto `ws` right now:
/// simulates the append on a clone of the tree, leaving the real one
/// untouched, so the very first configure a client gets already matches the
/// size it will actually receive once it maps (Stage 8: avoids a resize jump
/// on the client's first frame — see `toplevel::handle_commit`).
pub(crate) fn predict_tile_rect(
    ws: &Workspace,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    gap: i32,
) -> (i32, i32, i32, i32) {
    let n = ws.tree.as_ref().map_or(0, tree_leaf_count);
    let candidate = tree_insert_at(ws.tree.clone(), n, ws.first_split_vertical);
    *tree_rects(&candidate, x, y, w, h, gap).last().unwrap()
}

/// Find whichever window in workspace `ws_idx` is spatially adjacent to
/// `from_idx` in direction `dir` (by their rects as of the last `refresh()`),
/// or `None` if nothing qualifies (no wraparound).
///
/// Filters to windows whose center lies on the correct side, then — like
/// i3/sway's directional focus — prefers whichever candidate shares the most
/// overlapping border with the focused window on the axis perpendicular to
/// `dir` (most overlap wins; primary-axis gap breaks ties). That's a much
/// stronger signal for "the window actually next to me" than raw
/// center-to-center distance: the dwindle spiral often puts one window
/// spanning much more area than its neighbors, and center-distance alone can
/// pick a window that doesn't really border the focused one, in a way that
/// isn't even reversible (A's right neighbor being B doesn't imply B's left
/// neighbor is A). Falls back to raw center-distance only when no candidate
/// has any border overlap at all (e.g. windows that meet only at a corner).
pub(crate) unsafe fn spatial_neighbor(
    server: &Server,
    ws_idx: usize,
    from_idx: usize,
    dir: Direction,
) -> Option<usize> {
    let windows = &server.workspaces[ws_idx].windows;
    let rect = |tl: *mut Toplevel| ((*tl).x, (*tl).y, (*tl).w, (*tl).h);
    let (fx, fy, fw, fh) = rect(windows[from_idx]);
    let (fcx, fcy) = (fx + fw / 2, fy + fh / 2);

    let candidates: Vec<(usize, i32, i32)> = windows
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != from_idx)
        .filter_map(|(i, &tl)| {
            let (cx, cy, cw, ch) = rect(tl);
            let (ccx, ccy) = (cx + cw / 2, cy + ch / 2);
            let (dx, dy) = (ccx - fcx, ccy - fcy);
            let on_side = match dir {
                Direction::Left => dx < 0,
                Direction::Right => dx > 0,
                Direction::Up => dy < 0,
                Direction::Down => dy > 0,
            };
            if !on_side {
                return None;
            }
            let overlap = match dir {
                Direction::Left | Direction::Right => (fy + fh).min(cy + ch) - fy.max(cy),
                Direction::Up | Direction::Down => (fx + fw).min(cx + cw) - fx.max(cx),
            }
            .max(0);
            let gap = match dir {
                Direction::Left | Direction::Right => dx.abs(),
                Direction::Up | Direction::Down => dy.abs(),
            };
            Some((i, overlap, gap))
        })
        .collect();

    if candidates.iter().any(|&(_, overlap, _)| overlap > 0) {
        candidates
            .into_iter()
            .max_by_key(|&(_, overlap, gap)| (overlap, -gap))
            .map(|(i, ..)| i)
    } else {
        candidates
            .into_iter()
            .min_by_key(|&(_, _, gap)| gap)
            .map(|(i, ..)| i)
    }
}

/// Recompute one output's layer-shell placement: walk its layer surfaces in
/// background -> overlay order, positioning each per its anchors/margins and
/// shrinking a running "usable" box by any exclusive zone. Stores the result
/// on the `Output` so `refresh()` can tile app windows within it. Called after
/// any layer-surface commit/map/unmap/destroy on that output.
pub(crate) unsafe fn arrange_layers(server: &mut Server, output_idx: usize) {
    let o = &server.outputs[output_idx];
    let full = wlr::wlr_box {
        x: o.x,
        y: o.y,
        width: o.w,
        height: o.h,
    };
    let wlr_output = o.wlr_output;
    let mut usable = full;

    for layer in 0u32..=3 {
        for &ls in &server.layers {
            let l = &*ls;
            if l.wlr_output != wlr_output || (*l.wlr_layer_surface).pending.layer != layer {
                continue;
            }
            // A surface mid-unmap (or not yet role-initialized) isn't ready
            // for a configure — wlr_layer_surface_v1_configure() asserts on
            // surface->initialized, and this loop runs for every layer
            // surface on the output on every commit/map/unmap/destroy,
            // including the one that's currently unmapping.
            if !(*l.wlr_layer_surface).initialized {
                continue;
            }
            crate::layer_shell::configure(l.scene_ls, full, &mut usable);
        }
    }
    let (ux, uy, uw, uh) = (usable.x, usable.y, usable.width, usable.height);

    let o = &mut server.outputs[output_idx];
    (o.ux, o.uy, o.uw, o.uh) = (ux, uy, uw, uh);
    // Once the keyboard's layer surface has mapped, its exclusive zone gives
    // us the real boundary. Replace the startup height estimate so the handle
    // and recognizer follow the actual scaled surface on every device.
    if server.keyboard_visible {
        let usable_bottom = uy + uh;
        let reserved_bottom = full.y + full.height - usable_bottom;
        if reserved_bottom > 0 {
            crate::cursor::set_keyboard_height(server.cursor, reserved_bottom);
            if !o.gesture_handle.is_null() {
                scene::set_rect_position(
                    o.gesture_handle,
                    o.x + (o.w - 120) / 2,
                    usable_bottom - 8,
                );
            }
        }
    }
}

/// The output the cursor is currently on (the target for new windows and
/// workspace switches). Falls back to output 0 if the cursor is off all outputs.
pub(crate) unsafe fn active_output(server: &Server) -> usize {
    let cursor = &*server.cursor;
    let out = wlr::wlr_output_layout_output_at(server.output_layout, cursor.x, cursor.y);
    server
        .outputs
        .iter()
        .position(|o| o.wlr_output == out)
        .unwrap_or(0)
}

/// The workspace on top on the active (cursor's) output: its special
/// workspace while that is open, which every action then acts in.
pub(crate) unsafe fn active_workspace(server: &Server) -> usize {
    crate::workspaces::shown_on(server, active_output(server))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::Config;
    use crate::layout::spiral_rects;
    use std::ptr;

    unsafe fn server_from_rects(rects: &[(i32, i32, i32, i32)]) -> Server {
        let windows = rects
            .iter()
            .map(|&(x, y, w, h)| toplevel_at(x, y, w, h))
            .collect();
        server_with(windows)
    }

    #[test]
    fn a_border_is_taken_out_of_the_tile_not_the_gap() {
        assert_eq!(inset_for_border((10, 20, 300, 200), 0), (10, 20, 300, 200));
        assert_eq!(inset_for_border((10, 20, 300, 200), 3), (13, 23, 294, 194));
        // A tile too small for its border still leaves a window to draw.
        assert_eq!(inset_for_border((0, 0, 4, 4), 3), (3, 3, 1, 1));
    }

    // The bug this test guards against: at 4+ windows the spiral produces one
    // window (W2) whose only positive-overlap neighbor above it is W1, but the
    // old center-distance heuristic picked W0 instead (W0 spans the full
    // output height, so its center can be "closer" even with zero shared
    // border) — not reversible with W1's own Down pick. Confirmed via a
    // throwaway diagnostic dump of every window/direction pair at n=2..6
    // before writing this fix.
    #[test]
    fn spatial_neighbor_prefers_overlapping_border_at_4_windows() {
        unsafe {
            let rects = spiral_rects(4, 0, 0, 1280, 720, 0);
            let server = server_from_rects(&rects);
            assert_eq!(spatial_neighbor(&server, 0, 2, Direction::Up), Some(1));
            assert_eq!(spatial_neighbor(&server, 0, 1, Direction::Down), Some(3));
            for &tl in &server.workspaces[0].windows {
                drop(Box::from_raw(tl));
            }
        }
    }

    // Known, accepted limitation: the dwindle spiral can put two windows that
    // only touch at a single point (a "corner"), not a shared border — no
    // geometric heuristic makes that reversible, since neither window is
    // really "beside" the other. W1 and W3 meet only at (1280, 360) here, so
    // W1's Right neighbor (only candidate: W3) doesn't imply W3's Left
    // neighbor is W1 (it has real overlapping-border candidates, W0 and W2,
    // and correctly prefers one of those instead). Documented so a future
    // change to this heuristic doesn't have to silently re-discover this.
    #[test]
    fn spatial_neighbor_corner_touch_is_not_reversible() {
        unsafe {
            let rects = spiral_rects(4, 0, 0, 1280, 720, 0);
            let server = server_from_rects(&rects);
            assert_eq!(spatial_neighbor(&server, 0, 1, Direction::Right), Some(3));
            assert_ne!(spatial_neighbor(&server, 0, 3, Direction::Left), Some(1));
            for &tl in &server.workspaces[0].windows {
                drop(Box::from_raw(tl));
            }
        }
    }

    // spatial_neighbor only reads Toplevel.{x,y,w,h} and Server.workspaces, so
    // every other field can be a dangling/null placeholder for this test.
    pub(crate) unsafe fn toplevel_at(x: i32, y: i32, w: i32, h: i32) -> *mut Toplevel {
        Box::into_raw(Box::new(Toplevel {
            server: ptr::null_mut(),
            shell: Shell::Xdg(ptr::null_mut()),
            scene_tree: ptr::null_mut(),
            x,
            y,
            w,
            h,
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
        }))
    }

    /// A server with no outputs and one workspace (number 0) holding
    /// `windows`; every pointer is null.
    pub(crate) unsafe fn server_with(windows: Vec<*mut Toplevel>) -> Server {
        Server {
            display: ptr::null_mut(),
            session: ptr::null_mut(),
            scene: ptr::null_mut(),
            output_layout: ptr::null_mut(),
            scene_layout: ptr::null_mut(),
            seat: ptr::null_mut(),
            cursor: ptr::null_mut(),
            renderer: ptr::null_mut(),
            allocator: ptr::null_mut(),
            own_render: crate::render::OwnRenderer::off(),
            tree_bg_fallback: ptr::null_mut(),
            tree_layer_bg: ptr::null_mut(),
            tree_layer_bottom: ptr::null_mut(),
            tree_normal: ptr::null_mut(),
            tree_floating: ptr::null_mut(),
            tree_layer_top: ptr::null_mut(),
            tree_fullscreen: ptr::null_mut(),
            tree_special_dim: ptr::null_mut(),
            tree_special_normal: ptr::null_mut(),
            tree_special_floating: ptr::null_mut(),
            tree_special_top: ptr::null_mut(),
            tree_special_fullscreen: ptr::null_mut(),
            tree_x11_popups: ptr::null_mut(),
            tree_layer_overlay: ptr::null_mut(),
            tree_session_lock: ptr::null_mut(),
            layers: Vec::new(),
            lock_surfaces: Vec::new(),
            locked: false,
            active_lock: ptr::null_mut(),
            lock_new_surface_listener: ptr::null_mut(),
            lock_unlock_listener: ptr::null_mut(),
            lock_destroy_listener: ptr::null_mut(),
            workspaces: {
                let mut workspaces = Workspaces::default();
                let mut ws = Workspace::new("TEST-1", true);
                ws.windows = windows;
                workspaces.insert(0, ws);
                workspaces
            },
            remembered_workspace: Default::default(),
            outputs: Vec::new(),
            config: Config::default(),
            lua: crate::lua::link::LuaLink::disabled(),
            event_loop: ptr::null_mut(),
            backend: ptr::null_mut(),
            hold_source: ptr::null_mut(),
            held_keysym: 0,
            held_modifiers: 0,
            held_action: None,
            control_listener: None,
            control_path: None,
            event_listener: None,
            event_path: None,
            event_subscribers: Vec::new(),
            watch_fd: None,
            watch_timer: ptr::null_mut(),
            wallpaper: Default::default(),
            monitor_layout: Default::default(),
            keyboard_visible: false,
            grab: GrabMode::None,
            grab_tl: ptr::null_mut(),
            grab_cx: 0.0,
            grab_cy: 0.0,
            grab_x: 0,
            grab_y: 0,
            grab_w: 0,
            grab_h: 0,
            focused_tl: ptr::null_mut(),
            scratchpad_hidden: Vec::new(),
            scratchpad_spawning: Vec::new(),
            later: ptr::null_mut(),
            xwayland: ptr::null_mut(),
            window_list: ptr::null_mut(),
            shortcuts_inhibit: std::ptr::null_mut(),
            pass_keys_reported: false,
            closing: Vec::new(),
            slides: Vec::new(),
            tile_resize: TileResizeGrab::default(),
            drag_preview: ptr::null_mut(),
        }
    }

    // Floating and fullscreen windows must never join the spiral: both
    // refresh() and the initial-configure tile prediction count windows
    // through this one function, so this pins the partition rule itself.
    #[test]
    fn tiled_windows_excludes_floating_and_fullscreen() {
        unsafe {
            let windows = vec![
                toplevel_at(0, 0, 100, 100),
                toplevel_at(100, 0, 100, 100),
                toplevel_at(0, 100, 100, 100),
            ];
            let (floater, fuller) = (windows[1], windows[2]);
            (*floater).floating = true;
            (*fuller).fullscreen = true;
            let server = server_with(windows);

            let ws = &server.workspaces[0];
            assert_eq!(tiled_windows(ws), vec![ws.windows[0]]);

            for &tl in &server.workspaces[0].windows {
                drop(Box::from_raw(tl));
            }
        }
    }

    #[test]
    fn spatial_neighbor_2x2_grid() {
        unsafe {
            // top-left(0) top-right(1)
            // bot-left(2) bot-right(3)
            let windows = vec![
                toplevel_at(0, 0, 100, 100),
                toplevel_at(100, 0, 100, 100),
                toplevel_at(0, 100, 100, 100),
                toplevel_at(100, 100, 100, 100),
            ];
            let server = server_with(windows);

            assert_eq!(spatial_neighbor(&server, 0, 0, Direction::Right), Some(1));
            assert_eq!(spatial_neighbor(&server, 0, 0, Direction::Down), Some(2));
            assert_eq!(spatial_neighbor(&server, 0, 3, Direction::Left), Some(2));
            assert_eq!(spatial_neighbor(&server, 0, 3, Direction::Up), Some(1));
            // No neighbor further right/up from the top-right window.
            assert_eq!(spatial_neighbor(&server, 0, 1, Direction::Right), None);
            assert_eq!(spatial_neighbor(&server, 0, 1, Direction::Up), None);

            for &tl in &server.workspaces[0].windows {
                drop(Box::from_raw(tl));
            }
        }
    }

    #[test]
    fn spatial_neighbor_prefers_aligned_over_diagonal() {
        unsafe {
            // focused(0) at left; a slightly-offset-down neighbor(1) directly
            // right, and a far-diagonal neighbor(2) — same primary distance
            // but larger perpendicular offset. Right should pick (1).
            let windows = vec![
                toplevel_at(0, 0, 100, 100),
                toplevel_at(100, 10, 100, 100),
                toplevel_at(100, 500, 100, 100),
            ];
            let server = server_with(windows);
            assert_eq!(spatial_neighbor(&server, 0, 0, Direction::Right), Some(1));

            for &tl in &server.workspaces[0].windows {
                drop(Box::from_raw(tl));
            }
        }
    }
}
