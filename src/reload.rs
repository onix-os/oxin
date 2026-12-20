//! Re-reading the config into a running session (Stage 31).
//!
//! The Lua side is the easy half: `lua::session::reload` builds a whole new
//! VM, registry and `Config` and touches nothing live, so swapping them in is
//! three moves. The other half is the settings that are read once, when the
//! thing they shape is created (an output's background, a workspace's split
//! axis, the gesture recognizer's mask), which a new `Config` alone does not
//! reach. `apply` re-applies exactly those.

use std::mem;

use crate::config::{Config, MonitorConfig};
use crate::keybindings::cancel_hold;
use crate::lua;
use crate::state::Server;
use crate::{monitors, output, tiling, toplevel, wallpaper};

/// Load the config again and apply it, or leave the session as it was.
///
/// A config that fails to load is reported and kept on the registry for
/// `0xinctl config-error`, and the running config stays in place: falling
/// back to defaults here would take away every binding the user had because
/// of one typo in a file they are in the middle of editing.
///
/// # Safety
///
/// `server` must be the live compositor state, uniquely borrowed here, and
/// no Lua step may be running (checked: one is refused, not raced).
pub(crate) unsafe fn reload(server: &mut Server) -> Result<(), String> {
    if server.locked {
        return Err("session is locked".into());
    }
    let link = server.lua;
    let Some((vm, registry)) = link.get() else {
        return Err("the Lua layer is not running".into());
    };
    // Replacing the VM under a running handler would free the stack it is
    // executing on. Nothing can reach here from Lua today (`oxin.action.reload`
    // is dispatched by the compositor, not called), so this is a guard, not a
    // path.
    if registry.depth() > 0 {
        return Err("cannot reload from inside a running Lua handler".into());
    }

    let session = match lua::session::reload() {
        Ok(session) => session,
        Err(message) => {
            lua::session::report(&message, "keeping the previous config");
            registry.config_error = Some(format!(
                "reload failed; still running the previous config:\n{message}"
            ));
            crate::events::emit(server, "configreloaded", "");
            return Err(message);
        }
    };

    // A half-held key carries an `Action::Lua` id into the registry about to
    // be dropped, and its chord may not even be a hold bind any more.
    cancel_hold(server);

    // The old registry's stashed handles go before the VM they root into.
    drop(mem::replace(registry, session.registry));
    drop(mem::replace(vm, session.vm));
    let old = mem::replace(&mut server.config, session.config);

    apply(server, &old);
    crate::events::emit(server, "configreloaded", "");
    Ok(())
}

/// Re-apply the settings a swapped `Config` does not reach on its own.
///
/// Everything consulted per event (binds, holds, gestures, the modifier,
/// float size, keyboard commands) already sees the new config; this is the
/// rest.
unsafe fn apply(server: &mut Server, old: &Config) {
    if server.config.xwayland != old.xwayland {
        eprintln!("0xin: oxin.xwayland changed; that takes a restart of 0xin");
    }

    // New splits only. Reshaping a layout the user has already arranged would
    // be a surprise, not a setting.
    let vertical = server.config.first_split_vertical;
    for ws in server.workspaces.values_mut() {
        ws.first_split_vertical = vertical;
    }

    // Applied on commit, so an idle window would keep the old look until it
    // next redraws.
    if server.config.window_opacity != old.window_opacity
        || server.config.corner_radius != old.corner_radius
        || server.config.border_width != old.border_width
        || server.config.border_color_focused != old.border_color_focused
        || server.config.border_color_unfocused != old.border_color_unfocused
    {
        let windows: Vec<_> = server
            .workspaces
            .values()
            .flat_map(|ws| ws.windows.iter().copied())
            .collect();
        for tl in windows {
            toplevel::apply_decorations(server, tl);
        }
    }

    // The same file however it is written (`~/x.jpg`, `/home/me/x.jpg`) is
    // no change: making it again costs a decode.
    let path = |wallpaper: &Option<String>| wallpaper.as_deref().map(wallpaper::expand_home);
    if path(&server.config.wallpaper) != path(&old.wallpaper) {
        let wanted = server.config.wallpaper.clone();
        if let Err(error) = wallpaper::set(server, wanted.as_deref()) {
            // The rest of the config is fine; keep the picture on screen and
            // say why the new one is not there.
            eprintln!("0xin: reload: wallpaper: {error}; keeping the previous one");
            server.config.wallpaper = old.wallpaper.clone();
        }
    }

    output::apply_config(server);

    crate::cursor::set_focus_follows_mouse(server.cursor, server.config.focus_follows_mouse);
    crate::cursor::set_touchpad(server.cursor, &server.config.touchpad);
    crate::cursor::set_theme(
        server.cursor,
        server.config.cursor_theme.as_deref(),
        server.config.cursor_size,
    );
    crate::cursor::set_hide_after(server.cursor, server.config.cursor_hide_after);
    crate::xwayland::set_cursor(server);

    // Never reached while locked (refused above), so this cannot re-enable
    // gestures under a lock screen.
    crate::cursor::set_gestures(
        server.cursor,
        server.config.gesture_mask(),
        server.config.virtual_keyboard_height,
    );

    // A layout switched at runtime (`monitor_layout` action) stays through
    // a reload that leaves the setting alone: a theme script's reload must
    // not put the monitors back.
    if server.config.monitor_layout != old.monitor_layout {
        monitors::switch(server, Some(server.config.monitor_layout));
    } else if server.config.monitors != old.monitors {
        monitors::arrange(server);
    }
    let rescaled: Vec<&str> = server
        .outputs
        .iter()
        .filter(|o| {
            let scale = |monitors: &[MonitorConfig]| {
                monitors.iter().find(|m| m.name == o.name).map(|m| m.scale)
            };
            scale(&server.config.monitors) != scale(&old.monitors)
        })
        .map(|o| o.name.as_str())
        .collect();
    if !rescaled.is_empty() {
        eprintln!(
            "0xin: reload: a new scale for {} applies when it is next connected",
            rescaled.join(", ")
        );
    }

    // A scratchpad that is no longer defined could never be toggled again.
    crate::scratchpad::forget_undefined(server);

    // Gaps, border width (tiles give it room), and the keyboard handle's
    // final position.
    tiling::refresh(server);
}
