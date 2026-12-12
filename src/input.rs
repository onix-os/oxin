//! Input device hotplug, pointer-driven focus policy, and pointer grabs.

use crate::config::{Action, GestureTrigger, MOD_MASK};
use crate::keybindings::dispatch_action;
use crate::state::{GrabMode, Server, Toplevel};
use crate::toplevel::{clamp_floating, set_solo, toplevel_from_surface};
use crate::wlr;
use std::os::raw::c_void;
use std::ptr;

// Linux input-event button codes (input-event-codes.h).
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;

/// Smallest size a resize drag can shrink a floating window to.
const MIN_FLOAT_SIZE: i32 = 50;

/// A recognized gesture (`touch`, `touchpad`), by trigger number: run the
/// Action bound to it, as for a key chord. The double tap isn't here: it
/// comes with the tapped window, through `double_tap`.
pub(crate) unsafe fn gesture(server: &mut Server, raw_trigger: u32) {
    if server.locked {
        return;
    }
    if let Some(action) = gesture_action(server, raw_trigger) {
        dispatch_action(server, action);
    }
}

/// The Action bound to a gesture, by trigger number.
pub(crate) fn gesture_action(server: &Server, raw_trigger: u32) -> Option<Action> {
    let trigger = match raw_trigger {
        0 => GestureTrigger::BottomUp,
        1 => GestureTrigger::BottomDown,
        2 => GestureTrigger::EdgeLeftIn,
        3 => GestureTrigger::EdgeRightIn,
        4 => GestureTrigger::TopRight,
        5 => GestureTrigger::TopLeft,
        6 => GestureTrigger::TopDown,
        7 => GestureTrigger::ToTop,
        8 => GestureTrigger::TwoUp,
        9 => GestureTrigger::TwoDown,
        10 => GestureTrigger::TwoLeft,
        11 => GestureTrigger::TwoRight,
        12 => GestureTrigger::ThreeUp,
        13 => GestureTrigger::ThreeDown,
        14 => GestureTrigger::ThreeLeft,
        15 => GestureTrigger::ThreeRight,
        17 => GestureTrigger::EdgeLeftUp,
        18 => GestureTrigger::EdgeLeftDown,
        19 => GestureTrigger::ToLeft,
        20 => GestureTrigger::ToRight,
        21 => GestureTrigger::EdgeRightUp,
        22 => GestureTrigger::EdgeRightDown,
        23 => GestureTrigger::PadThreeLeft,
        24 => GestureTrigger::PadThreeRight,
        25 => GestureTrigger::PadThreeUp,
        26 => GestureTrigger::PadThreeDown,
        27 => GestureTrigger::PadPinchIn,
        28 => GestureTrigger::PadPinchOut,
        _ => return None,
    };
    server
        .config
        .gestures
        .iter()
        .find(|binding| binding.trigger == trigger)
        .map(|binding| binding.action.clone())
}

/// An input device appeared (or came back after a VT switch).
pub(crate) unsafe extern "C" fn handle_new_input(userdata: *mut c_void, data: *mut c_void) {
    let server = userdata as *mut Server;
    let device = data as *mut wlr::wlr_input_device;
    let cursor = (*server).cursor;
    match (*device).type_ {
        wlr::wlr_input_device_type_WLR_INPUT_DEVICE_KEYBOARD => {
            crate::seat::add_keyboard(server, device, false)
        }
        wlr::wlr_input_device_type_WLR_INPUT_DEVICE_POINTER => {
            crate::cursor::add_pointer(cursor, device)
        }
        wlr::wlr_input_device_type_WLR_INPUT_DEVICE_TOUCH => {
            crate::touch::add_device(cursor, device)
        }
        _ => {}
    }
}

/// The pointer moved keyboard focus (a click, a tap, or with
/// `focus_follows_mouse` the pointer entering a window) to the window with
/// root surface `root`. The seat already has it; this keeps
/// `Workspace.focused` in step, so close/movefocus/movewindow act on that
/// window. Anything else (a bar, the wallpaper) matches nothing.
pub(crate) unsafe fn click_focus(server: &mut Server, root: *mut wlr::wlr_surface) {
    if server.locked {
        return;
    }
    for ws in server.workspaces.values_mut() {
        let hit = ws
            .windows
            .iter()
            .position(|&tl| crate::xdg_shell::surface((*tl).xdg_toplevel) == root);
        if let Some(idx) = hit {
            ws.focused = idx;
            return;
        }
    }
}

/// A two-finger double tap on the window with root surface `root` (`touch`).
/// Focuses the tapped window, then applies whatever
/// action is configured for `double-tap`. `Action::ToggleSolo` is resolved
/// directly against the tapped window rather than through `dispatch_action`'s
/// usual active-workspace lookup: that lookup depends on the pointer
/// cursor's last position, which touch never updates, so on a multi-monitor
/// setup it could target the wrong output's focused window — we already
/// have the exact tapped window in hand from the hit test above.
pub(crate) unsafe fn double_tap(server: &mut Server, root: *mut wlr::wlr_surface) {
    if server.locked {
        return;
    }
    let Some(tl) = toplevel_from_surface(server, root) else {
        return;
    };
    let Some(wi) = crate::tiling::workspace_of(server, tl) else {
        return;
    };
    let idx = server.workspaces[wi]
        .windows
        .iter()
        .position(|&w| w == tl)
        .unwrap();
    server.workspaces[wi].focused = idx;
    crate::seat::focus_toplevel(server.seat, (*tl).xdg_toplevel);

    let action = server
        .config
        .gestures
        .iter()
        .find(|binding| binding.trigger == GestureTrigger::DoubleTap)
        .map(|binding| binding.action.clone());
    let Some(action) = action else {
        return;
    };

    match action {
        Action::ToggleSolo => {
            let want_on = server.workspaces[wi].solo != Some(tl);
            set_solo(server, tl, want_on);
        }
        other => dispatch_action(server, other),
    }
}

/// End any pointer grab, and remove a tile drag's preview with it. Also for
/// whatever cuts a grab short: its window closing or hiding, the screen
/// locking.
pub(crate) unsafe fn end_grab(server: &mut Server) {
    set_grab(server, GrabMode::None, ptr::null_mut());
    crate::tile_drag::drop_preview(server);
}

/// Start (or with `GrabMode::None`, end) a pointer grab of `tl`. The cursor
/// keeps a copy of whether one is on.
pub(crate) unsafe fn set_grab(server: &mut Server, mode: GrabMode, tl: *mut Toplevel) {
    server.grab = mode;
    server.grab_tl = tl;
    crate::cursor::set_grabbing(server.cursor, mode != GrabMode::None);
}

/// Every pointer button, before the client (`cursor`); `root` is the window
/// clicked (null on release). Returning true consumes the event. A press with the primary modifier held starts a grab: on a floating
/// window the left button moves it and the right resizes it; on a tiled one
/// the left button drags it to a new place (`crate::tile_drag`) and the right
/// moves its edges (`crate::tile_resize`). Any release
/// ends an active grab — and is swallowed with it, since the client never
/// saw the press.
pub(crate) unsafe fn grab_button(
    server: &mut Server,
    root_surface: *mut wlr::wlr_surface,
    button: u32,
    modifiers: u32,
    pressed: bool,
    cx: f64,
    cy: f64,
) -> bool {
    if server.locked {
        return false;
    }

    if !pressed {
        match server.grab {
            GrabMode::None => return false,
            GrabMode::TileMove => crate::tile_drag::finish(server, cx, cy),
            GrabMode::Move | GrabMode::Resize | GrabMode::TileResize => end_grab(server),
        }
        return true;
    }

    if modifiers & MOD_MASK != server.config.modifier || root_surface.is_null() {
        return false;
    }
    let mode = match button {
        BTN_LEFT => GrabMode::Move,
        BTN_RIGHT => GrabMode::Resize,
        _ => return false,
    };
    let Some(tl) = toplevel_from_surface(server, root_surface) else {
        return false;
    };
    if (*tl).fullscreen {
        return false;
    }
    if !(*tl).floating {
        return match mode {
            GrabMode::Move => crate::tile_drag::start(server, tl),
            _ => crate::tile_resize::start(server, tl, cx, cy),
        };
    }
    end_grab(server);
    set_grab(server, mode, tl);
    (server.grab_cx, server.grab_cy) = (cx, cy);
    (server.grab_x, server.grab_y, server.grab_w, server.grab_h) =
        ((*tl).x, (*tl).y, (*tl).w, (*tl).h);
    true
}

/// Every cursor motion, before any client sees it (`cursor`). Returning true
/// means a grab is active: the grabbed window followed the cursor and no
/// client should see enter or motion.
pub(crate) unsafe fn grab_motion(server: &mut Server, cx: f64, cy: f64) -> bool {
    if server.locked {
        return false;
    }
    let tl = server.grab_tl;
    let (dx, dy) = ((cx - server.grab_cx) as i32, (cy - server.grab_cy) as i32);
    match server.grab {
        GrabMode::None => false,
        GrabMode::TileMove => {
            crate::tile_drag::motion(server, cx, cy);
            true
        }
        GrabMode::TileResize => {
            crate::tile_resize::motion(server, cx, cy);
            true
        }
        GrabMode::Move => {
            let (x, y) = clamp_floating(server, tl, server.grab_x + dx, server.grab_y + dy);
            let (w, h) = ((*tl).w, (*tl).h);
            // A grab is on, so it goes there at once.
            crate::anim::place(server, tl, crate::anim::Rect { x, y, w, h });
            true
        }
        GrabMode::Resize => {
            // Bottom-right-corner semantics: position stays, size follows.
            // The size is a floating-semantics hint, but the clients that
            // matter honor it.
            let w = (server.grab_w + dx).max(MIN_FLOAT_SIZE);
            let h = (server.grab_h + dy).max(MIN_FLOAT_SIZE);
            wlr::wlr_xdg_toplevel_set_size((*tl).xdg_toplevel, w, h);
            ((*tl).w, (*tl).h) = (w, h);
            true
        }
    }
}
