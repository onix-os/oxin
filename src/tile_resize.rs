//! Mod+right-drag of a tiled window: its edges follow the mouse. Moving left
//! or right drags the edge it shares with the window beside it, moving up or
//! down the one it shares with the window above or below — whichever of the
//! two on an axis is nearer where it was grabbed, or the only one there is.
//! A divider moves everything on both sides of it, so a window stacked under
//! the grabbed one widens with it. An axis with no shared edge (the screen's
//! edge on both sides) does nothing.

use crate::config::Direction;
use crate::layout::{edge_divider, move_edge};
use crate::state::{GrabMode, Server, TileResizeGrab, Toplevel};
use crate::tiling::{refresh, tiled_position, workspace_of};

/// The output showing workspace `id`, if it is on screen.
fn output_showing(server: &Server, id: usize) -> Option<usize> {
    server.outputs.iter().position(|o| o.workspace == id)
}

/// Begin resizing tiled window `tl` from the cursor at `(x, y)`. False — the
/// click goes to the app — when `oxin.tile_resize` is off, or the window is
/// not tiled on a workspace on screen. A window with no edge to move still
/// takes the drag, which then does nothing: Mod+right-click on a tiled
/// window means the same thing everywhere.
pub(crate) unsafe fn start(server: &mut Server, tl: *mut Toplevel, x: f64, y: f64) -> bool {
    if !server.config.tile_resize || (*tl).floating || (*tl).fullscreen {
        return false;
    }
    let Some(id) = workspace_of(server, tl) else {
        return false;
    };
    let ws = &server.workspaces[id];
    let Some(out) = output_showing(server, id) else {
        return false;
    };
    let edges = match (&ws.tree, tiled_position(ws, tl)) {
        // Solo shows one window over the whole area; its tree isn't laid out.
        (Some(tree), Some(i)) if ws.solo.is_none() => {
            let o = &server.outputs[out];
            let area = (o.ux, o.uy, o.uw, o.uh);
            let gap = server.config.gap;
            // The edge on the grabbed half if it is shared, else the other.
            let pick = |near: Direction, far: Direction| {
                [near, far]
                    .into_iter()
                    .find_map(|side| edge_divider(tree, i, side, area, gap).map(|at| (side, at)))
            };
            let middle_x = f64::from((*tl).x) + f64::from((*tl).w) / 2.0;
            let middle_y = f64::from((*tl).y) + f64::from((*tl).h) / 2.0;
            TileResizeGrab {
                x: if x < middle_x {
                    pick(Direction::Left, Direction::Right)
                } else {
                    pick(Direction::Right, Direction::Left)
                },
                y: if y < middle_y {
                    pick(Direction::Up, Direction::Down)
                } else {
                    pick(Direction::Down, Direction::Up)
                },
            }
        }
        _ => TileResizeGrab::default(),
    };
    crate::input::end_grab(server);
    server.grab = GrabMode::TileResize;
    server.grab_tl = tl;
    (server.grab_cx, server.grab_cy) = (x, y);
    server.tile_resize = edges;
    true
}

/// The cursor moved to `(x, y)`: put each grabbed edge where it was plus how
/// far the cursor has come, and re-tile if one moved. The edges are found
/// afresh from the window's place in the tree each time, so a window opening
/// or closing meanwhile can't leave it holding the wrong divider.
pub(crate) unsafe fn motion(server: &mut Server, x: f64, y: f64) {
    let tl = server.grab_tl;
    if tl.is_null() || (*tl).floating || (*tl).fullscreen {
        return;
    }
    let Some(id) = workspace_of(server, tl) else {
        return;
    };
    let Some(out) = output_showing(server, id) else {
        return;
    };
    let o = &server.outputs[out];
    let area = (o.ux, o.uy, o.uw, o.uh);
    let gap = server.config.gap;
    let TileResizeGrab {
        x: x_edge,
        y: y_edge,
    } = server.tile_resize;
    let (dx, dy) = (x - server.grab_cx, y - server.grab_cy);
    let ws = &mut server.workspaces[id];
    let Some(i) = tiled_position(ws, tl) else {
        return;
    };
    let Some(tree) = ws.tree.as_mut() else {
        return;
    };
    let mut moved = false;
    if let Some((side, from)) = x_edge {
        moved |= move_edge(tree, i, side, from + dx.round() as i32, area, gap);
    }
    if let Some((side, from)) = y_edge {
        moved |= move_edge(tree, i, side, from + dy.round() as i32, area, gap);
    }
    if moved {
        refresh(server);
    }
}
