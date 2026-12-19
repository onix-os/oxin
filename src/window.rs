//! A window, whatever protocol it speaks: an xdg-shell window, or an X11
//! one through Xwayland. Window policy (`toplevel`, `tiling`, `anim`, …)
//! asks here, and only here, about a window's surface, names, size and
//! state, and tells it what to be; each answer goes to the shell's own
//! terms (`xdg_shell`, wlroots' xwm).

use crate::state::{Shell, Toplevel};
use crate::{wlr, xdg_shell};
use std::os::raw::c_char;
use std::ptr;

/// The window's root surface: what scene hit-testing resolves a click to,
/// and what keyboard focus goes to. Null for an X11 window that isn't
/// mapped: it has no surface then.
pub(crate) unsafe fn surface(tl: *mut Toplevel) -> *mut wlr::wlr_surface {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::surface(t),
        Shell::X11(x) => (*x).surface,
    }
}

/// Whether `root` (a root surface) is a window's: what may take focus by
/// click or hover. Not an X11 menu or tooltip (override-redirect), which
/// is no window of ours.
pub(crate) unsafe fn is_window(root: *mut wlr::wlr_surface) -> bool {
    if !wlr::wlr_xdg_toplevel_try_from_wlr_surface(root).is_null() {
        return true;
    }
    let x = wlr::wlr_xwayland_surface_try_from_wlr_surface(root);
    !x.is_null() && !(*x).override_redirect
}

/// The app id rules and scratchpads match (e.g. "foot"); for an X11 app,
/// its WM_CLASS class (e.g. "steam"). Null if unset.
pub(crate) unsafe fn app_id(tl: *mut Toplevel) -> *const c_char {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::app_id(t),
        Shell::X11(x) => (*x).class,
    }
}

/// The window title; null if the client never set one.
pub(crate) unsafe fn title(tl: *mut Toplevel) -> *const c_char {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::title(t),
        Shell::X11(x) => (*x).title,
    }
}

/// Whether it is another window's dialog (a file picker, "Save as…"). An
/// X11 window also says so by being modal, or by its type: a dialog, a
/// tool palette, a toolbar or a splash screen.
pub(crate) unsafe fn is_dialog(tl: *mut Toplevel) -> bool {
    match (*tl).shell {
        Shell::Xdg(t) => !xdg_shell::parent(t).is_null(),
        Shell::X11(x) => {
            !(*x).parent.is_null()
                || (*x).modal
                || [
                    wlr::wlr_xwayland_net_wm_window_type_WLR_XWAYLAND_NET_WM_WINDOW_TYPE_DIALOG,
                    wlr::wlr_xwayland_net_wm_window_type_WLR_XWAYLAND_NET_WM_WINDOW_TYPE_UTILITY,
                    wlr::wlr_xwayland_net_wm_window_type_WLR_XWAYLAND_NET_WM_WINDOW_TYPE_TOOLBAR,
                    wlr::wlr_xwayland_net_wm_window_type_WLR_XWAYLAND_NET_WM_WINDOW_TYPE_SPLASH,
                ]
                .into_iter()
                .any(|kind| wlr::wlr_xwayland_surface_has_window_type(x, kind))
        }
    }
}

/// Whether the client said it can't be resized: equal, nonzero minimum
/// and maximum sizes on both axes.
pub(crate) unsafe fn fixed_size(tl: *mut Toplevel) -> bool {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::fixed_size(t),
        Shell::X11(x) => {
            let hints = (*x).size_hints;
            !hints.is_null() && {
                let s = &*hints;
                s.min_width > 0
                    && s.min_width == s.max_width
                    && s.min_height > 0
                    && s.min_height == s.max_height
            }
        }
    }
}

/// The size the client last gave its window, without client-side shadows.
pub(crate) unsafe fn geometry(tl: *mut Toplevel) -> (i32, i32) {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::geometry(t),
        Shell::X11(x) => (i32::from((*x).width), i32::from((*x).height)),
    }
}

/// The window's box size: what it has drawn. None before it has a size at
/// all.
pub(crate) unsafe fn window_box(tl: *mut Toplevel) -> Option<(i32, i32)> {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::window_box(t),
        Shell::X11(x) => {
            let surface = (*x).surface;
            if surface.is_null() {
                return None;
            }
            let current = &(*surface).current;
            (current.width > 0 && current.height > 0).then_some((current.width, current.height))
        }
    }
}

/// Whether the client wants to be fullscreen.
pub(crate) unsafe fn requested_fullscreen(tl: *mut Toplevel) -> bool {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::requested_fullscreen(t),
        Shell::X11(x) => (*x).fullscreen,
    }
}

/// Whether this commit is the client's very first, which an xdg window
/// needs answered with a configure before it maps. An X11 window asks to
/// map instead (`xwayland`).
pub(crate) unsafe fn initial_commit(tl: *mut Toplevel) -> bool {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::initial_commit(t),
        Shell::X11(_) => false,
    }
}

/// Whether the window can be told its size and state yet. An xdg window
/// can't before its first commit; an X11 window's state is ours to change
/// only while it is mapped.
pub(crate) unsafe fn configurable(tl: *mut Toplevel) -> bool {
    match (*tl).shell {
        Shell::Xdg(t) => (*(*t).base).initialized,
        Shell::X11(_) => !(*tl).scene_tree.is_null(),
    }
}

/// The size to draw at. 0×0 leaves it to the client.
pub(crate) unsafe fn set_size(tl: *mut Toplevel, w: i32, h: i32) {
    match (*tl).shell {
        Shell::Xdg(t) => {
            wlr::wlr_xdg_toplevel_set_size(t, w, h);
        }
        Shell::X11(_) if w > 0 && h > 0 => configure(tl, (*tl).x, (*tl).y, w, h),
        Shell::X11(_) => {}
    }
}

/// The window was given a new rect, `(*tl).x, y, w, h` (`anim::place`). An
/// X11 app is told where it is, not only its size: it places its menus
/// from its own position.
pub(crate) unsafe fn placed(tl: *mut Toplevel) {
    if let Shell::X11(_) = (*tl).shell {
        if (*tl).w > 0 && (*tl).h > 0 {
            configure(tl, (*tl).x, (*tl).y, (*tl).w, (*tl).h);
        }
    }
}

/// An X11 window's rect, sent only when the X server has another one.
unsafe fn configure(tl: *mut Toplevel, x: i32, y: i32, w: i32, h: i32) {
    let Shell::X11(s) = (*tl).shell else {
        return;
    };
    let (x, y) = (
        x.clamp(i16::MIN.into(), i16::MAX.into()),
        y.clamp(i16::MIN.into(), i16::MAX.into()),
    );
    let (w, h) = (w.clamp(1, u16::MAX.into()), h.clamp(1, u16::MAX.into()));
    if (
        i32::from((*s).x),
        i32::from((*s).y),
        i32::from((*s).width),
        i32::from((*s).height),
    ) == (x, y, w, h)
    {
        return;
    }
    wlr::wlr_xwayland_surface_configure(s, x as i16, y as i16, w as u16, h as u16);
}

/// Tell an X11 window its rect again, unchanged: the answer to a request
/// to change it that isn't granted, which the X server won't send on its
/// own.
pub(crate) unsafe fn configure_again(tl: *mut Toplevel) {
    if let Shell::X11(s) = (*tl).shell {
        wlr::wlr_xwayland_surface_configure(s, (*s).x, (*s).y, (*s).width, (*s).height);
    }
}

/// Tiled (the size it is told is binding) or not. An X11 app learns it as
/// being maximized, which is what keeps it from offering its own resize.
pub(crate) unsafe fn set_tiled(tl: *mut Toplevel, tiled: bool) {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::set_tiled(t, tiled),
        Shell::X11(x) => wlr::wlr_xwayland_surface_set_maximized(x, tiled, tiled),
    }
}

/// Tell the client it is fullscreen, or not. Also the answer every
/// fullscreen request needs, granted or not.
pub(crate) unsafe fn set_fullscreen(tl: *mut Toplevel, on: bool) {
    match (*tl).shell {
        Shell::Xdg(t) => {
            wlr::wlr_xdg_toplevel_set_fullscreen(t, on);
        }
        Shell::X11(x) => wlr::wlr_xwayland_surface_set_fullscreen(x, on),
    }
}

/// The window got keyboard focus, or lost it. An X11 app takes keys only
/// once told it is the active window, and goes on top of the other X11
/// windows, which its menus and dialogs place themselves by.
pub(crate) unsafe fn activate(tl: *mut Toplevel, on: bool) {
    if let Shell::X11(x) = (*tl).shell {
        if (*x).surface.is_null() {
            return;
        }
        wlr::wlr_xwayland_surface_activate(x, on);
        if on {
            wlr::wlr_xwayland_surface_restack(
                x,
                ptr::null_mut(),
                wlr::xcb_stack_mode_t_XCB_STACK_MODE_ABOVE,
            );
        }
    }
}

/// Ask the client to close the window.
pub(crate) unsafe fn close(tl: *mut Toplevel) {
    match (*tl).shell {
        Shell::Xdg(t) => wlr::wlr_xdg_toplevel_send_close(t),
        Shell::X11(x) => wlr::wlr_xwayland_surface_close(x),
    }
}

/// Make the window's scene tree under `parent`: its surfaces, and the
/// tree its menus join. An X11 window only has one while it is mapped.
pub(crate) unsafe fn add_tree(
    parent: *mut wlr::wlr_scene_tree,
    tl: *mut Toplevel,
) -> *mut wlr::wlr_scene_tree {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::add_toplevel_tree(parent, t),
        Shell::X11(x) => {
            let tree = wlr::wlr_scene_tree_create(parent);
            wlr::wlr_scene_subsurface_tree_create(tree, (*x).surface);
            tree
        }
    }
}

/// Close the window's open menus, before its tree is destroyed and remade.
/// An X11 app's menus are windows of their own, outside its tree.
pub(crate) unsafe fn close_popups(tl: *mut Toplevel) {
    match (*tl).shell {
        Shell::Xdg(t) => xdg_shell::close_popups((*t).base),
        Shell::X11(_) => {}
    }
}
