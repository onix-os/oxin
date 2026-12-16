//! Where monitors sit in the layout.
//!
//! 0xin places every monitor itself. One that `oxin.monitors` gives a
//! position sits there; the rest chain from the main one (the built-in
//! panel, else the first connected), each to the right of the one before
//! (`oxin.monitor_layout = "right"`) or above it, bottom-left corner on its
//! top-left (`"above"`). wlroots' automatic placement only knows "to the
//! right", and re-flows on its own when a monitor changes size or goes,
//! behind the back of the boxes 0xin keeps for tiling.
//!
//! `arrange` runs whenever that could change the answer: a monitor arrives
//! or goes, one rotates, the layout is switched, or a reload changes the
//! config's say. Everything 0xin keeps at a monitor's position moves along.

use crate::config::MonitorLayout;
use crate::state::Server;
use crate::wlr;
use std::fmt::Write;

/// One monitor to place: its connector name, its size in layout units, and
/// the position the config gives it, if any.
pub(crate) struct Placing<'a> {
    pub(crate) name: &'a str,
    pub(crate) w: i32,
    pub(crate) h: i32,
    pub(crate) pinned: Option<(i32, i32)>,
}

/// A laptop's own panel, by its connector name.
fn built_in(name: &str) -> bool {
    ["eDP", "LVDS", "DSI"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// Where each of `monitors` goes, in the same order. The others chain from
/// the main one in the order given (the order they were connected). With
/// no position from the config anywhere, the whole is moved so its top-left
/// corner is 0,0: stacking one above the laptop moves the laptop down.
pub(crate) fn positions(layout: MonitorLayout, monitors: &[Placing]) -> Vec<(i32, i32)> {
    let Some(main) = monitors
        .iter()
        .position(|m| built_in(m.name))
        .or((!monitors.is_empty()).then_some(0))
    else {
        return Vec::new();
    };
    let mut at = vec![(0, 0); monitors.len()];
    at[main] = monitors[main].pinned.unwrap_or((0, 0));
    let (mut x, mut y, mut w) = (at[main].0, at[main].1, monitors[main].w);
    for (i, m) in monitors.iter().enumerate() {
        if i == main {
            continue;
        }
        if let Some(pinned) = m.pinned {
            at[i] = pinned;
            continue;
        }
        (x, y) = match layout {
            MonitorLayout::Right => (x + w, y),
            MonitorLayout::Above => (x, y - m.h),
        };
        w = m.w;
        at[i] = (x, y);
    }
    if monitors.iter().all(|m| m.pinned.is_none()) {
        let left = at.iter().map(|p| p.0).min().unwrap_or(0);
        let top = at.iter().map(|p| p.1).min().unwrap_or(0);
        for p in &mut at {
            *p = (p.0 - left, p.1 - top);
        }
    }
    at
}

/// Put every output where `positions` says, and along with each one that
/// moved what 0xin keeps at its place: background, wallpaper, bars, its
/// floating windows, a lock surface, and the pointer if it was on it.
/// True if any moved or changed size; the caller then re-tiles (`refresh`).
pub(crate) unsafe fn arrange(server: &mut Server) -> bool {
    if server.outputs.is_empty() {
        return false;
    }
    let wanted = {
        let placing: Vec<Placing> = server
            .outputs
            .iter()
            .map(|o| {
                let (_, _, w, h) = crate::output::layout_box(server, o.wlr_output);
                let pinned = server
                    .config
                    .monitors
                    .iter()
                    .find(|m| m.name == o.name)
                    .and_then(|m| m.position);
                Placing {
                    name: &o.name,
                    w,
                    h,
                    pinned,
                }
            })
            .collect();
        positions(server.monitor_layout, &placing)
    };
    // Where the pointer is on its output, before that moves.
    let (cx, cy) = ((*server.cursor).x, (*server.cursor).y);
    let pointer = server
        .outputs
        .iter()
        .position(|o| {
            cx >= f64::from(o.x)
                && cy >= f64::from(o.y)
                && cx < f64::from(o.x + o.w)
                && cy < f64::from(o.y + o.h)
        })
        .map(|i| {
            let o = &server.outputs[i];
            (i, cx - f64::from(o.x), cy - f64::from(o.y))
        });

    crate::anim::end_slides(server);
    for (o, &(x, y)) in server.outputs.iter().zip(&wanted) {
        wlr::wlr_output_layout_add(server.output_layout, o.wlr_output, x, y);
    }
    let (mut changed, mut resized) = (false, false);
    for i in 0..server.outputs.len() {
        let o = &server.outputs[i];
        let area = (o.ux, o.uy, o.uw, o.uh);
        let Some((_, _, old_w, old_h)) = crate::output::sync_box(server, i) else {
            continue;
        };
        changed = true;
        let o = &server.outputs[i];
        resized |= (old_w, old_h) != (o.w, o.h);
        crate::workspaces::output_moved(server, i, area);
    }
    if !changed {
        return false;
    }
    crate::session_lock::place_surfaces(server);
    if let Some((i, dx, dy)) = pointer {
        let o = &server.outputs[i];
        crate::cursor::warp(server.cursor, f64::from(o.x) + dx, f64::from(o.y) + dy);
    }
    if resized {
        crate::wallpaper::request(server);
    }
    let mut line = format!("0xin: monitors {}:", server.monitor_layout.name());
    for o in &server.outputs {
        let _ = write!(line, " {} {},{} {}x{};", o.name, o.x, o.y, o.w, o.h);
    }
    eprintln!("{}", line.trim_end_matches(';'));
    true
}

/// `oxin.action.monitor_layout`: side by side, stacked, or (`None`)
/// whichever it isn't now. Lasts until switched again, or until a reload
/// changes `oxin.monitor_layout`.
pub(crate) unsafe fn switch(server: &mut Server, to: Option<MonitorLayout>) {
    let layout = to.unwrap_or(server.monitor_layout.toggled());
    server.monitor_layout = layout;
    if arrange(server) {
        crate::tiling::refresh(server);
    }
    eprintln!("0xin: monitor layout {}", layout.name());
    crate::events::emit(server, "monitorlayout", layout.name());
}

#[cfg(test)]
mod tests {
    use super::{positions, Placing};
    use crate::config::MonitorLayout::{Above, Right};

    fn monitor(name: &str, w: i32, h: i32) -> Placing<'_> {
        Placing {
            name,
            w,
            h,
            pinned: None,
        }
    }

    #[test]
    fn side_by_side_from_the_laptop() {
        let laptop_first = [monitor("eDP-1", 1920, 1200), monitor("DP-4", 2560, 1440)];
        assert_eq!(positions(Right, &laptop_first), [(0, 0), (1920, 0)]);
        // The panel is the main one whichever came first.
        let dock_first = [monitor("DP-4", 2560, 1440), monitor("eDP-1", 1920, 1200)];
        assert_eq!(positions(Right, &dock_first), [(1920, 0), (0, 0)]);
        // Without a panel, the first one is.
        let desk = [
            monitor("DP-1", 1920, 1080),
            monitor("DP-2", 2560, 1440),
            monitor("HDMI-A-1", 1280, 1024),
        ];
        assert_eq!(positions(Right, &desk), [(0, 0), (1920, 0), (4480, 0)]);
    }

    #[test]
    fn stacked_bottom_left_on_top_left() {
        let docked = [monitor("eDP-1", 1920, 1200), monitor("DP-4", 2560, 1440)];
        // The screen above goes to 0,0; the laptop moves down under it.
        assert_eq!(positions(Above, &docked), [(0, 1440), (0, 0)]);
        let three = [
            monitor("eDP-1", 1280, 800),
            monitor("DP-1", 1920, 1080),
            monitor("DP-2", 2560, 1440),
        ];
        assert_eq!(
            positions(Above, &three),
            [(0, 2520), (0, 1440), (0, 0)],
            "each one above the one before"
        );
        assert_eq!(positions(Above, &[monitor("eDP-1", 1920, 1200)]), [(0, 0)]);
        assert!(positions(Above, &[]).is_empty());
    }

    #[test]
    fn a_position_from_the_config_is_kept_as_it_is() {
        let mut dock = monitor("DP-4", 2560, 1440);
        dock.pinned = Some((-320, -1440));
        let laptop = monitor("eDP-1", 1920, 1200);
        // Nothing is moved to 0,0 once the config has a say.
        assert_eq!(positions(Right, &[laptop, dock]), [(0, 0), (-320, -1440)]);

        // The main one pinned: the others chain from there.
        let mut laptop = monitor("eDP-1", 1920, 1200);
        laptop.pinned = Some((100, 2000));
        let dock = monitor("DP-4", 2560, 1440);
        assert_eq!(positions(Above, &[laptop, dock]), [(100, 2000), (100, 560)]);
    }
}
