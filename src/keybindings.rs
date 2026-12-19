//! Keybinding dispatch: VT switching, and the config's bind table.

use crate::config::{Action, Direction, MOD_ALT, MOD_CTRL, MOD_MASK};
use crate::layout::tree_resize;
use crate::scene;
use crate::state::*;
use crate::tiling::{active_output, active_workspace, refresh, spatial_neighbor, tiled_position};
use crate::toplevel::{clamp_floating, set_floating, set_fullscreen, set_solo};
use crate::wlr;
use crate::workspaces;
use std::os::raw::c_void;
use std::process::Command;

// Function-key keysyms (contiguous): F1 = 0xffbe … F12 = 0xffc9.
const KEY_F1: u32 = 0xffbe;
const KEY_F12: u32 = 0xffc9;

/// Give keyboard focus to window `idx` (wrapped) of the focused output's
/// workspace. Never while locked: the lock surface owns the keyboard, and a
/// window mapping behind it must not take keys typed into it.
pub(crate) unsafe fn focus_index(server: &mut Server, idx: usize) {
    if server.outputs.is_empty() || server.locked {
        return;
    }
    let a = active_workspace(server);
    let len = server.workspaces[a].windows.len();
    if len == 0 {
        return;
    }
    let i = idx % len;
    server.workspaces[a].focused = i;
    crate::seat::focus_toplevel(server.seat, server.workspaces[a].windows[i]);
}

/// A focus key picked window `idx` (wrapped) of the focused output's
/// workspace: focus it, and when that is another window, take the pointer
/// along (`oxin.cursor_follows_focus`).
unsafe fn focus_by_key(server: &mut Server, idx: usize) {
    let a = active_workspace(server);
    let before = server.workspaces[a].focused;
    focus_index(server, idx);
    let ws = &server.workspaces[a];
    if ws.focused != before {
        if let Some(&tl) = ws.windows.get(ws.focused) {
            crate::workspaces::warp_to_window(server, tl);
        }
    }
}

/// Ask the focused window of the focused output's workspace to close.
unsafe fn close_focused(server: &Server) {
    if server.outputs.is_empty() {
        return;
    }
    let ws = &server.workspaces[active_workspace(server)];
    if let Some(&tl) = ws.windows.get(ws.focused) {
        crate::window::close(tl);
    }
}

/// How far one Mod+Shift+hjkl press moves a floating window, in pixels.
const NUDGE_STEP: i32 = 50;

/// How far one Mod+Ctrl+hjkl press adjusts a tiled window's split ratio.
const RESIZE_STEP: f32 = 0.05;

/// Move a floating window one step in `dir`, kept within the usable area of
/// its output (the same clamp pointer-grab moves use).
unsafe fn nudge_floating(server: &mut Server, tl: *mut Toplevel, dir: Direction) {
    let (mut x, mut y) = ((*tl).x, (*tl).y);
    match dir {
        Direction::Left => x -= NUDGE_STEP,
        Direction::Right => x += NUDGE_STEP,
        Direction::Up => y -= NUDGE_STEP,
        Direction::Down => y += NUDGE_STEP,
    }
    let (x, y) = clamp_floating(server, tl, x, y);
    let (w, h) = ((*tl).w, (*tl).h);
    crate::anim::place(server, tl, crate::anim::Rect { x, y, w, h });
}

/// Launch a program as a client of 0xin (inherits our WAYLAND_DISPLAY). Runs
/// through a shell (like Hyprland's `exec`) so `~`, env vars, `&&`, and quoting
/// in bind commands work as expected — a plain `execvp` doesn't expand any of
/// that.
pub(crate) fn spawn(cmd: &str) {
    let mut command = Command::new("sh");
    command.arg("-c").arg(cmd);
    reset_signals(&mut command);
    if let Err(e) = command.spawn() {
        eprintln!("0xin: failed to spawn `{cmd}`: {e}");
    }
}

pub(crate) unsafe fn set_keyboard_visible(server: &mut Server, visible: bool) {
    if server.keyboard_visible == visible {
        return;
    }
    let command = if visible {
        server.config.virtual_keyboard_show.clone()
    } else {
        server.config.virtual_keyboard_hide.clone()
    };
    let Some(command) = command else {
        eprintln!(
            "0xin: no virtual_keyboard_{} command configured",
            if visible { "show" } else { "hide" }
        );
        return;
    };
    spawn(&command);
    server.keyboard_visible = visible;
    crate::cursor::set_keyboard_visible(server.cursor, visible);
    for output in &server.outputs {
        if !output.gesture_handle.is_null() {
            let y = output.y + output.h
                - if visible {
                    server.config.virtual_keyboard_height + 8
                } else {
                    10
                };
            scene::set_rect_position(output.gesture_handle, output.x + (output.w - 120) / 2, y);
        }
    }
}

/// Standard text-input-v3 clients reach the same provider-neutral keyboard
/// controller as manual gestures.
/// Whether the focused client has a text field enabled (src/text_input.rs):
/// show the on-screen keyboard for it, never over the lock screen.
pub(crate) unsafe fn text_input_changed(server: &mut Server, enabled: bool) {
    set_keyboard_visible(server, enabled && !server.locked);
}

/// Arrange for a spawned client to start with clean process state. The
/// compositor's ignored SIGCHLD, blocked SIGINT/SIGTERM, and private
/// `LD_LIBRARY_PATH` would otherwise leak into clients. The FP5 sysroot's
/// libraries are compositor dependencies and make Firefox crash when they
/// override its system libraries. Every spawn path must go through this.
pub(crate) fn reset_signals(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.env_remove("LD_LIBRARY_PATH");
    unsafe {
        command.pre_exec(|| {
            reset_child_signals();
            Ok(())
        });
    }
}

/// In a freshly forked child, before exec: undo the compositor's signal
/// state where it survives exec. libwayland's signalfd leaves SIGINT and
/// SIGTERM blocked, so a plain `kill -TERM` of a client would never arrive.
/// SIGCHLD goes back to its default too, though exec already drops the
/// flag that has the kernel reap our children (`main::setup_signals`): a
/// client whose own children were reaped for it would break anything
/// reading their exit codes (shells, Qt's QProcess). Only
/// async-signal-safe calls here.
fn reset_child_signals() {
    unsafe {
        wlr::signal(wlr::SIGCHLD as i32, None); // SIG_DFL
        let mut empty = std::mem::MaybeUninit::<wlr::sigset_t>::zeroed();
        wlr::sigemptyset(empty.as_mut_ptr());
        wlr::sigprocmask(
            wlr::SIG_SETMASK as i32,
            empty.as_ptr(),
            std::ptr::null_mut(),
        );
    }
}

/// Every key press and release (`seat`); returns true to consume the key.
/// The (modifiers, keysym) is looked up in the config's bind table; an
/// unmatched chord falls through to the focused app.
pub(crate) unsafe fn handle_keybinding(
    server: &mut Server,
    keysym: u32,
    modifiers: u32,
    pressed: bool,
    is_virtual: bool,
) -> bool {
    let mods = modifiers & MOD_MASK;

    // The lock client owns all physical and virtual keyboard input. Returning
    // false forwards the event through the seat instead of executing policy.
    if server.locked {
        return false;
    }
    // An on-screen keyboard only types. A remote-desktop server's keys drive
    // the compositor too, once the config says so.
    if is_virtual && !server.config.virtual_keyboard_binds {
        return false;
    }
    // A remote desktop or VM window that has every key: the only chord still
    // ours is the one that gives them back.
    let passing = pass_keys_active(server);

    if server.held_keysym == keysym && server.held_modifiers == mods {
        if !pressed {
            let short_action = if server.held_action.is_some() {
                server
                    .config
                    .binds
                    .iter()
                    .find(|binding| binding.mods == mods && binding.keysym == keysym)
                    .map(|binding| binding.action.clone())
            } else {
                None
            };
            cancel_hold(server);
            if let Some(action) = short_action {
                dispatch_action(server, action);
            }
        }
        return true;
    }

    if let Some(binding) = server
        .config
        .hold_binds
        .iter()
        .find(|binding| binding.mods == mods && binding.keysym == keysym)
        .filter(|binding| bind_allowed(&binding.action, passing))
        .cloned()
    {
        if pressed {
            cancel_hold(server);
            server.held_keysym = keysym;
            server.held_modifiers = mods;
            server.held_action = Some(binding.action);
            server.hold_source = crate::wl::add_timer(
                server.event_loop,
                binding.duration_ms,
                handle_hold_timer,
                server as *mut Server as *mut c_void,
            );
            if server.hold_source.is_null() {
                eprintln!("0xin: failed to arm hold binding timer");
                cancel_hold(server);
            }
        }
        return true;
    }

    // Ordinary bindings act only on press, but consume their release too so a
    // client never receives a release for a press handled by the compositor.
    let is_regular_bind = server.config.binds.iter().any(|binding| {
        binding.mods == mods && binding.keysym == keysym && bind_allowed(&binding.action, passing)
    });
    if !pressed {
        return is_regular_bind;
    }

    // VT switching (Ctrl+Alt+F1..F12). Handled before config binds and always
    // consumed — even while keys pass through, as the way out of last resort
    // — but only from real hardware. A no-op without a session (nested).
    if !is_virtual && mods == MOD_CTRL | MOD_ALT && (KEY_F1..=KEY_F12).contains(&keysym) {
        if !server.session.is_null() {
            wlr::wlr_session_change_vt(server.session, keysym - KEY_F1 + 1);
        }
        return true;
    }

    // Find the matching bind, then act. We clone the action first so the
    // immutable borrow of `server.config` ends before we mutate `server`.
    let action = server
        .config
        .binds
        .iter()
        .find(|b| b.mods == mods && b.keysym == keysym && bind_allowed(&b.action, passing))
        .map(|b| b.action.clone());
    let Some(action) = action else { return false };

    dispatch_action(server, action);
    true
}

/// Whether a binding to `action` may run. While keys pass through to the
/// focused window (`passing`), only the toggle that ends it may — any other
/// chord belongs to the remote desktop.
fn bind_allowed(action: &Action, passing: bool) -> bool {
    !passing || matches!(action, Action::PassKeys)
}

/// Whether every key goes to the focused window: it asked for them
/// (keyboard-shortcuts-inhibit, granted), or `pass_keys` was pressed in it.
pub(crate) unsafe fn pass_keys_active(server: &Server) -> bool {
    let flagged =
        crate::toplevel::focused_window(server).is_some_and(|tl| unsafe { (*tl).pass_keys });
    let asked = crate::shortcuts_inhibit::inhibited(server);
    flagged || asked
}

/// `oxin.action.pass_keys`: flip whether the focused window gets every key.
/// A window that asked has its request granted or withdrawn (and is told);
/// any other window is flagged.
unsafe fn toggle_pass_keys(server: &mut Server) {
    let Some(tl) = crate::toplevel::focused_window(server) else {
        eprintln!("0xin: pass_keys: no window has keyboard focus");
        return;
    };
    let on = !pass_keys_active(server);
    // Cleared either way, so a flag and a request can never disagree.
    (*tl).pass_keys = false;
    if !crate::shortcuts_inhibit::set(server, on) {
        (*tl).pass_keys = on;
    }
    report_pass_keys(server);
}

/// Log and publish (`passkeys>>on|off` on the event socket, for a bar) when
/// whether keys pass through to the focused window has changed.
pub(crate) unsafe fn report_pass_keys(server: &mut Server) {
    let on = pass_keys_active(server);
    if on == server.pass_keys_reported {
        return;
    }
    server.pass_keys_reported = on;
    let state = if on { "on" } else { "off" };
    println!("0xin: keys pass through to the focused window: {state}");
    crate::events::emit(server, "passkeys", state);
}

/// A client started or stopped asking for every key.
unsafe extern "C" fn handle_hold_timer(userdata: *mut c_void, source: *mut c_void) {
    let (_held, server) = Server::enter(userdata as *mut Server);
    let source = source as *mut crate::wl::Source;
    if server.hold_source != source {
        return;
    }
    server.hold_source = std::ptr::null_mut();
    crate::wl::remove_source(source);
    if let Some(action) = server.held_action.take() {
        dispatch_action(server, action);
    }
}

pub(crate) unsafe fn cancel_hold(server: &mut Server) {
    if !server.hold_source.is_null() {
        crate::wl::remove_source(server.hold_source);
        server.hold_source = std::ptr::null_mut();
    }
    server.held_keysym = 0;
    server.held_modifiers = 0;
    server.held_action = None;
}

/// Execute compositor policy independently of which input produced it.
pub(crate) unsafe fn dispatch_action(server: &mut Server, action: Action) {
    // Window count on the focused output's workspace (0 if no output yet).
    let n = if server.outputs.is_empty() {
        0
    } else {
        server.workspaces[active_workspace(server)].windows.len()
    };
    match action {
        // Bound to a Lua function by the config. The keyboard handler runs it
        // before it ever reaches here, so this arm only catches an action
        // routed from somewhere that has not learned to yet (a gesture, say).
        Action::Lua(id) => crate::lua::run_bind(server, id),
        Action::Spawn(cmd) => spawn(&cmd),
        Action::Scratchpad(name) => {
            if let Err(error) = crate::scratchpad::toggle(server, &name) {
                eprintln!("0xin: scratchpad: {error}");
            }
        }
        Action::Close => close_focused(server),
        Action::Quit => wlr::wl_display_terminate(server.display),
        Action::FocusNext if n > 0 => {
            let f = server.workspaces[active_workspace(server)].focused;
            focus_by_key(server, f + 1);
        }
        Action::FocusPrev if n > 0 => {
            let f = server.workspaces[active_workspace(server)].focused;
            focus_by_key(server, f + n - 1);
        }
        Action::FocusNext | Action::FocusPrev => {}
        Action::MoveFocus(dir) if n > 0 => {
            let a = active_workspace(server);
            let f = server.workspaces[a].focused;
            if let Some(i) = spatial_neighbor(server, a, f, dir) {
                focus_by_key(server, i);
            }
        }
        Action::MoveWindow(dir) if n > 0 => {
            let a = active_workspace(server);
            let f = server.workspaces[a].focused;
            let tl = server.workspaces[a].windows[f];
            if (*tl).floating && !(*tl).fullscreen {
                // A floating window has no tiling position to swap; nudge it
                // instead (keyboard-only move until interactive drag lands).
                nudge_floating(server, tl, dir);
            } else if let Some(i) = spatial_neighbor(server, a, f, dir) {
                server.workspaces[a].windows.swap(f, i);
                server.workspaces[a].focused = i;
                refresh(server);
            }
        }
        Action::ResizeWindow(dir) if n > 0 => {
            let a = active_workspace(server);
            let f = server.workspaces[a].focused;
            if let Some(&tl) = server.workspaces[a].windows.get(f) {
                if let Some(i) = tiled_position(&server.workspaces[a], tl) {
                    if let Some(tree) = &mut server.workspaces[a].tree {
                        tree_resize(tree, i, dir, RESIZE_STEP);
                    }
                    refresh(server);
                }
            }
        }
        Action::MoveFocus(_) | Action::MoveWindow(_) | Action::ResizeWindow(_) => {}
        Action::Fullscreen if n > 0 => {
            let a = active_workspace(server);
            let ws = &server.workspaces[a];
            if let Some(&tl) = ws.windows.get(ws.focused) {
                set_fullscreen(server, tl, !(*tl).fullscreen);
            }
        }
        Action::Fullscreen => {}
        Action::ToggleSolo if n > 0 => {
            let a = active_workspace(server);
            let ws = &server.workspaces[a];
            if let Some(&tl) = ws.windows.get(ws.focused) {
                set_solo(server, tl, ws.solo != Some(tl));
            }
        }
        Action::ToggleSolo => {}
        Action::ToggleFloating if n > 0 => {
            let a = active_workspace(server);
            let ws = &server.workspaces[a];
            if let Some(&tl) = ws.windows.get(ws.focused) {
                set_floating(server, tl, !(*tl).floating);
            }
        }
        Action::ToggleFloating => {}
        Action::Workspace(ws) => workspaces::focus(server, ws),
        Action::MoveToWorkspace { workspace, follow } => {
            workspaces::move_focused_window(server, workspace, follow)
        }
        // Hyprland's `r+1` / `r-1`: numbers on this output, new ones
        // included, skipping those another output has.
        Action::MoveToWorkspaceNext { follow } | Action::MoveToWorkspacePrevious { follow }
            if n > 0 =>
        {
            let forward = matches!(action, Action::MoveToWorkspaceNext { .. });
            let target = workspaces::relative(server, active_output(server), forward);
            workspaces::move_focused_window(server, target, follow);
        }
        Action::MoveToWorkspaceNext { .. } | Action::MoveToWorkspacePrevious { .. } => {}
        Action::WorkspaceNext | Action::WorkspacePrevious if !server.outputs.is_empty() => {
            let forward = matches!(action, Action::WorkspaceNext);
            let target = workspaces::relative(server, active_output(server), forward);
            workspaces::focus(server, target);
        }
        Action::WorkspaceNext | Action::WorkspacePrevious => {}
        Action::ToggleSpecial => workspaces::toggle_special(server),
        Action::MoveToSpecial { follow } => workspaces::move_to_special(server, follow),
        Action::FocusMonitorNext => workspaces::focus_monitor(server, true),
        Action::FocusMonitorPrevious => workspaces::focus_monitor(server, false),
        Action::MonitorLayout(layout) => crate::monitors::switch(server, layout),
        Action::KeyboardShow => set_keyboard_visible(server, true),
        Action::KeyboardHide => set_keyboard_visible(server, false),
        Action::KeyboardToggle => set_keyboard_visible(server, !server.keyboard_visible),
        Action::PassKeys => toggle_pass_keys(server),
        Action::Reload => {
            // The failure was already reported loudly; nothing to add here.
            let _ = crate::reload::reload(server);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn while_keys_pass_through_only_the_way_out_is_still_a_binding() {
        assert!(bind_allowed(&Action::Close, false));
        assert!(bind_allowed(&Action::PassKeys, false));
        assert!(
            !bind_allowed(&Action::Close, true),
            "Super+Q belongs to the remote"
        );
        assert!(
            !bind_allowed(&Action::Lua(0), true),
            "so does a Lua binding"
        );
        assert!(bind_allowed(&Action::PassKeys, true));
    }
}
