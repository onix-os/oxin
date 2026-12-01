//! Mod+drag of a tiled window: pick it out of its workspace and drop it beside
//! another window — that window splits, and the dragged one takes the side the
//! cursor is nearest — or onto an empty monitor, which it then fills. Works
//! within a workspace and across monitors alike. While the button is held the
//! window stays where it is; a translucent box in the focus-border colour
//! shows where it will land.

use std::ptr;

use crate::config::Direction;
use crate::ffi::{
    oxide_focus_toplevel, oxide_scene_add_rect, oxide_scene_rect_set_enabled,
    oxide_scene_rect_set_position, oxide_scene_rect_set_size,
};
use crate::layout::{tree_rects, tree_remove, tree_split_leaf, Node};
use crate::state::{GrabMode, Server, Toplevel};
use crate::tiling::{
    active_output, refresh, tiled_position, tiled_windows, tree_track, workspace_of,
};

/// x, y, width, height in layout pixels.
type Rect = (i32, i32, i32, i32);

/// How opaque the drop preview is.
const PREVIEW_ALPHA: f32 = 0.3;

/// The offered side of `rect` nearest `(x, y)`, measured as a fraction of the
/// rect's width or height, so the whole window is a drop target and its
/// diagonals divide it. Ties go to the side listed first (left/right before
/// top/bottom). `None` when no side is offered.
pub(crate) fn drop_side(rect: Rect, x: f64, y: f64, sides: &[Direction]) -> Option<Direction> {
    let (rx, ry, rw, rh) = rect;
    let u = (x - f64::from(rx)) / f64::from(rw.max(1));
    let v = (y - f64::from(ry)) / f64::from(rh.max(1));
    let distance = |side: Direction| match side {
        Direction::Left => u,
        Direction::Right => 1.0 - u,
        Direction::Up => v,
        Direction::Down => 1.0 - v,
    };
    sides
        .iter()
        .copied()
        .min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
}

/// The tile a window dropped beside leaf `target` on its `side` will get —
/// computed the way the drop itself goes, so the preview never lies: take the
/// dragged window's own leaf out first when it is in the same tree
/// (`dragged`, which may make its neighbour grow), split the target's leaf,
/// lay the tree out over `area` as `tiling::refresh` does. Leaf indices are
/// as before the removal. `None` for a target past the last leaf.
pub(crate) fn landing_rect(
    tree: Option<Node>,
    dragged: Option<usize>,
    target: usize,
    side: Direction,
    area: Rect,
    gap: i32,
) -> Option<Rect> {
    let mut target = target;
    let mut tree = tree;
    if let Some(d) = dragged {
        tree = tree_remove(tree, d);
        if d < target {
            target -= 1;
        }
    }
    let tree = tree?;
    let vertical = matches!(side, Direction::Left | Direction::Right);
    let split = tree_split_leaf(tree, target, vertical);
    let leaf = if matches!(side, Direction::Left | Direction::Up) {
        target
    } else {
        target + 1
    };
    let (x, y, w, h) = area;
    tree_rects(&split, x, y, w, h, gap).get(leaf).copied()
}

/// Where a drop at the cursor would put the dragged window.
#[derive(Clone, Copy)]
enum Target {
    /// Beside this tiled window, on this side of it.
    Beside(*mut Toplevel, Direction),
    /// Onto this workspace, which has no tiled window to go beside.
    Empty(usize),
}

/// Whether `tl` is still something a tile drag can place: tiled, not
/// floating or fullscreen (a key may have changed that mid-drag).
unsafe fn is_tiled(tl: *mut Toplevel) -> bool {
    !(*tl).floating && !(*tl).fullscreen
}

/// The drop target under the cursor and the box to preview it with, or
/// `None` where a drop does nothing: a gap, the dragged window itself, a solo
/// workspace, or no output at all.
unsafe fn target_at(
    server: &Server,
    dragged: *mut Toplevel,
    x: f64,
    y: f64,
) -> Option<(Target, Rect)> {
    if server.outputs.is_empty() || dragged.is_null() || !is_tiled(dragged) {
        return None;
    }
    // The cursor is at (x, y), so the output it is on is the active one.
    let out = &server.outputs[active_output(server)];
    let id = out.workspace;
    let ws = &server.workspaces[id];
    if ws.solo.is_some() {
        return None;
    }
    let gap = server.config.gap;
    let bw = server.config.border_width;
    let area = (out.ux, out.uy, out.uw, out.uh);
    let tiled = tiled_windows(ws);
    if tiled.is_empty() {
        let whole = tree_rects(&Node::Leaf, area.0, area.1, area.2, area.3, gap)[0];
        return Some((Target::Empty(id), whole));
    }
    for &tl in &tiled {
        // The tile: the window's own rect plus the border around it.
        let tile = (
            (*tl).x - bw,
            (*tl).y - bw,
            (*tl).w + 2 * bw,
            (*tl).h + 2 * bw,
        );
        let (tx, ty, tw, th) = tile;
        let inside = x >= f64::from(tx)
            && x < f64::from(tx + tw)
            && y >= f64::from(ty)
            && y < f64::from(ty + th);
        if !inside {
            continue;
        }
        if tl == dragged {
            return None;
        }
        let side = drop_side(tile, x, y, &server.config.tile_drag.sides)?;
        let target = tiled.iter().position(|&w| w == tl)?;
        let dragged_here = tiled.iter().position(|&w| w == dragged);
        let landing = landing_rect(ws.tree.clone(), dragged_here, target, side, area, gap)?;
        return Some((Target::Beside(tl, side), landing));
    }
    None
}

/// Begin dragging tiled window `tl`, if `oxin.tile_drag` offers any side and
/// its workspace isn't showing one window solo. False leaves the press to the
/// app, as before tile dragging existed.
pub(crate) unsafe fn start(server: &mut Server, tl: *mut Toplevel) -> bool {
    if !server.config.tile_drag.enabled() || !is_tiled(tl) {
        return false;
    }
    match workspace_of(server, tl) {
        Some(id) if server.workspaces[id].solo.is_none() => {}
        _ => return false,
    }
    crate::input::end_grab(server);
    let (r, g, b) = server.config.border_color_focused;
    let a = PREVIEW_ALPHA;
    // Scene colours are premultiplied.
    let preview = oxide_scene_add_rect(server.tree_floating, 0, 0, 1, 1, r * a, g * a, b * a, a);
    oxide_scene_rect_set_enabled(preview, false);
    server.drag_preview = preview;
    server.grab = GrabMode::TileMove;
    server.grab_tl = tl;
    true
}

/// Show where a drop at the cursor would land, or nothing where it wouldn't.
pub(crate) unsafe fn motion(server: &mut Server, x: f64, y: f64) {
    let preview = server.drag_preview;
    if preview.is_null() {
        return;
    }
    match target_at(server, server.grab_tl, x, y) {
        Some((_, (px, py, pw, ph))) => {
            oxide_scene_rect_set_position(preview, px, py);
            oxide_scene_rect_set_size(preview, pw, ph);
            oxide_scene_rect_set_enabled(preview, true);
        }
        None => oxide_scene_rect_set_enabled(preview, false),
    }
}

/// The button was released: end the drag, and place the window where the
/// cursor is — worked out afresh, since windows may have come and gone
/// since the last motion.
pub(crate) unsafe fn finish(server: &mut Server, x: f64, y: f64) {
    let dragged = server.grab_tl;
    let target = target_at(server, dragged, x, y).map(|(target, _)| target);
    crate::input::end_grab(server);
    let Some(target) = target else {
        return;
    };
    if crate::workspaces::detach(server, dragged).is_none() {
        return;
    }
    match target {
        Target::Beside(beside, side) => {
            let Some(id) = workspace_of(server, beside) else {
                return;
            };
            let ws = &mut server.workspaces[id];
            // Found after the detach, which may have shifted it.
            let Some(leaf) = tiled_position(ws, beside) else {
                return;
            };
            let vertical = matches!(side, Direction::Left | Direction::Right);
            ws.tree = ws
                .tree
                .take()
                .map(|tree| tree_split_leaf(tree, leaf, vertical));
            // Leaf order is window-list order, so going just before or after
            // the window it splits puts it on the left/top or right/bottom.
            let at = ws.windows.iter().position(|&w| w == beside).unwrap_or(0);
            let at = if matches!(side, Direction::Left | Direction::Up) {
                at
            } else {
                at + 1
            };
            ws.windows.insert(at, dragged);
            ws.focused = at;
            eprintln!(
                "0xin: dropped window {side:?} of another on workspace {}",
                id + 1
            );
        }
        Target::Empty(id) => {
            let ws = &mut server.workspaces[id];
            ws.windows.push(dragged);
            ws.focused = ws.windows.len() - 1;
            tree_track(ws, dragged);
            eprintln!("0xin: dropped window onto workspace {}", id + 1);
        }
    }
    refresh(server);
    oxide_focus_toplevel(server.seat, (*dragged).xdg_toplevel);
}

/// Destroy the preview box, if a drag has one. Part of `input::end_grab`.
pub(crate) unsafe fn drop_preview(server: &mut Server) {
    if !server.drag_preview.is_null() {
        crate::ffi::oxide_scene_rect_destroy(server.drag_preview);
        server.drag_preview = ptr::null_mut();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TileDrag;
    use Direction::*;

    const ALL: [Direction; 4] = TileDrag::ALL_SIDES;

    #[test]
    fn the_nearest_edge_wins() {
        let r = (100, 100, 400, 200);
        assert_eq!(drop_side(r, 110.0, 200.0, &ALL), Some(Left));
        assert_eq!(drop_side(r, 490.0, 200.0, &ALL), Some(Right));
        assert_eq!(drop_side(r, 300.0, 105.0, &ALL), Some(Up));
        assert_eq!(drop_side(r, 300.0, 295.0, &ALL), Some(Down));
    }

    // Measured as a fraction of the window's size, so the diagonals divide
    // even a wide window: 30% across and 20% down is nearer the top.
    #[test]
    fn distance_is_relative_to_the_windows_size() {
        let r = (0, 0, 1000, 200);
        assert_eq!(drop_side(r, 300.0, 40.0, &ALL), Some(Up));
        assert_eq!(drop_side(r, 100.0, 40.0, &ALL), Some(Left));
    }

    #[test]
    fn only_offered_sides_are_picked() {
        let r = (0, 0, 400, 400);
        let sides = [Left, Right];
        // Right at the top edge, but top is not offered: the nearer of
        // left and right.
        assert_eq!(drop_side(r, 100.0, 5.0, &sides), Some(Left));
        assert_eq!(drop_side(r, 300.0, 395.0, &sides), Some(Right));
        assert_eq!(drop_side(r, 100.0, 5.0, &[]), None);
        // An exact tie goes to the side listed first.
        assert_eq!(drop_side(r, 200.0, 200.0, &ALL), Some(Left));
    }

    fn halves(vertical: bool) -> Node {
        Node::Split {
            vertical,
            ratio: 0.5,
            first: Box::new(Node::Leaf),
            second: Box::new(Node::Leaf),
        }
    }

    // Beside a window in another workspace: its tile is halved in place.
    #[test]
    fn landing_beside_a_window_elsewhere_halves_its_tile() {
        let area = (0, 0, 1000, 600);
        // A|B; drop right of B (leaf 1) → B's right half.
        assert_eq!(
            landing_rect(Some(halves(true)), None, 1, Right, area, 0),
            Some((750, 0, 250, 600))
        );
        assert_eq!(
            landing_rect(Some(Node::Leaf), None, 0, Up, area, 0),
            Some((0, 0, 1000, 300))
        );
    }

    // Dragged onto its own neighbour: taking it out first makes the target
    // grow, and the landing is half of the *grown* tile. This is why the
    // preview simulates the drop instead of halving the target's tile.
    #[test]
    fn landing_beside_its_own_neighbour_counts_the_neighbour_growing() {
        let area = (0, 0, 1000, 600);
        // A|B, drag A (leaf 0) below B (leaf 1): B fills the width first.
        assert_eq!(
            landing_rect(Some(halves(true)), Some(0), 1, Down, area, 0),
            Some((0, 300, 1000, 300))
        );
        // Same with a gap: exactly what refresh will lay out.
        let gap = 10;
        let expected = tree_rects(&halves(false), 0, 0, 1000, 600, gap)[1];
        assert_eq!(
            landing_rect(Some(halves(true)), Some(0), 1, Down, area, gap),
            Some(expected)
        );
        // A target after the dragged one shifts down a place, one before
        // it does not.
        assert_eq!(
            landing_rect(Some(halves(true)), Some(1), 0, Left, area, 0),
            Some((0, 0, 500, 600))
        );
    }
}
