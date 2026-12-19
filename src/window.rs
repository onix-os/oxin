//! A window, whatever protocol it speaks; for now that is xdg-shell alone.
//! Window policy (`toplevel`, `tiling`, `anim`, …) asks here, and only
//! here, about a window's surface, names, size and state, and tells it what
//! to be; each answer goes to the shell's own terms (`xdg_shell`).

use crate::state::{Shell, Toplevel};
use crate::{wlr, xdg_shell};
use std::os::raw::c_char;

/// The window's root surface: what scene hit-testing resolves a click to,
/// and what keyboard focus goes to.
pub(crate) unsafe fn surface(tl: *mut Toplevel) -> *mut wlr::wlr_surface {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::surface(t),
    }
}

/// Whether `root` (a root surface) is a window's: what may take focus by
/// click or hover.
pub(crate) unsafe fn is_window(root: *mut wlr::wlr_surface) -> bool {
    !wlr::wlr_xdg_toplevel_try_from_wlr_surface(root).is_null()
}

/// The app id rules and scratchpads match (e.g. "foot"). Null if unset.
pub(crate) unsafe fn app_id(tl: *mut Toplevel) -> *const c_char {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::app_id(t),
    }
}

/// The window title; null if the client never set one.
pub(crate) unsafe fn title(tl: *mut Toplevel) -> *const c_char {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::title(t),
    }
}

/// Whether it is another window's dialog (a file picker, "Save as…").
pub(crate) unsafe fn is_dialog(tl: *mut Toplevel) -> bool {
    match (*tl).shell {
        Shell::Xdg(t) => !xdg_shell::parent(t).is_null(),
    }
}

/// Whether the client said it can't be resized: equal, nonzero minimum
/// and maximum sizes on both axes.
pub(crate) unsafe fn fixed_size(tl: *mut Toplevel) -> bool {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::fixed_size(t),
    }
}

/// The size the client last gave its window, without client-side shadows.
pub(crate) unsafe fn geometry(tl: *mut Toplevel) -> (i32, i32) {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::geometry(t),
    }
}

/// The window's box size: what it has drawn. None before it has a size at
/// all.
pub(crate) unsafe fn window_box(tl: *mut Toplevel) -> Option<(i32, i32)> {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::window_box(t),
    }
}

/// Whether the client wants to be fullscreen.
pub(crate) unsafe fn requested_fullscreen(tl: *mut Toplevel) -> bool {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::requested_fullscreen(t),
    }
}

/// Whether this commit is the client's very first, which an xdg window
/// needs answered with a configure before it maps.
pub(crate) unsafe fn initial_commit(tl: *mut Toplevel) -> bool {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::initial_commit(t),
    }
}

/// Whether the window can be told its size and state yet. An xdg window
/// can't before its first commit.
pub(crate) unsafe fn configurable(tl: *mut Toplevel) -> bool {
    match (*tl).shell {
        Shell::Xdg(t) => (*(*t).base).initialized,
    }
}

/// The size to draw at. 0×0 leaves it to the client.
pub(crate) unsafe fn set_size(tl: *mut Toplevel, w: i32, h: i32) {
    match (*tl).shell {
        Shell::Xdg(t) => {
            wlr::wlr_xdg_toplevel_set_size(t, w, h);
        }
    }
}

/// Tiled (the size it is told is binding) or not.
pub(crate) unsafe fn set_tiled(tl: *mut Toplevel, tiled: bool) {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::set_tiled(t, tiled),
    }
}

/// Tell the client it is fullscreen, or not. Also the answer every
/// fullscreen request needs, granted or not.
pub(crate) unsafe fn set_fullscreen(tl: *mut Toplevel, on: bool) {
    match (*tl).shell {
        Shell::Xdg(t) => {
            wlr::wlr_xdg_toplevel_set_fullscreen(t, on);
        }
    }
}

/// Ask the client to close the window.
pub(crate) unsafe fn close(tl: *mut Toplevel) {
    match (*tl).shell {
        Shell::Xdg(t) => wlr::wlr_xdg_toplevel_send_close(t),
    }
}

/// Make the window's scene tree under `parent`: its surfaces, and the
/// tree its menus join.
pub(crate) unsafe fn add_tree(
    parent: *mut wlr::wlr_scene_tree,
    tl: *mut Toplevel,
) -> *mut wlr::wlr_scene_tree {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::add_toplevel_tree(parent, t),
    }
}

/// Close the window's open menus, before its tree is destroyed and remade.
pub(crate) unsafe fn close_popups(tl: *mut Toplevel) {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::close_popups((*t).base),
    }
}
