//! Telling the rest of the desktop where this session is. Programs that
//! D-Bus or systemd start on demand, above all the xdg-desktop-portal
//! backends that screen sharing, screenshots and file pickers go through,
//! get the environment the user's bus was started with, not 0xin's: without
//! this they don't know 0xin's Wayland socket or X display, nor that the
//! desktop is 0xin, which is what picks the portal backends
//! (`dist/0xin-portals.conf`: xdg-desktop-portal-wlr for capturing). So an
//! app asking to share the screen got no answer at all.
//!
//! Only for a 0xin that is the session (it has a seat of its own): a nested
//! or headless one, the test suite's say, would point the desktop it runs
//! in at itself.

use std::env;
use std::process::Command;
use std::time::{Duration, Instant};

/// The names the desktop goes by, for whatever 0xin starts, unless the
/// session already set them (a display manager sets XDG_CURRENT_DESKTOP
/// from `dist/0xin.desktop`; started from a TTY, nothing does).
pub(crate) fn name_desktop() {
    for (name, value) in [
        ("XDG_CURRENT_DESKTOP", "0xin"),
        ("XDG_SESSION_TYPE", "wayland"),
    ] {
        if env::var_os(name).is_none_or(|v| v.is_empty()) {
            env::set_var(name, value);
        }
    }
}

/// What the bus and systemd's user manager pass on to what they start.
const PASSED_ON: [&str; 4] = [
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
];

/// Hand `PASSED_ON` to D-Bus and systemd (`dbus-update-activation-environment
/// --systemd`, as sway's docs have it), once WAYLAND_DISPLAY and DISPLAY are
/// set and before anything is started: a portal started before that would
/// keep the old values. `ours`: whether 0xin is the session.
pub(crate) fn pass_on(ours: bool) {
    if !ours {
        eprintln!("0xin: nested: leaving the desktop's D-Bus environment alone");
        return;
    }
    let names: Vec<&str> = PASSED_ON
        .into_iter()
        .filter(|name| env::var_os(name).is_some())
        .collect();
    let mut command = Command::new("dbus-update-activation-environment");
    command.arg("--systemd").args(&names);
    crate::keybindings::reset_signals(&mut command);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            eprintln!(
                "0xin: dbus-update-activation-environment: {error}; screen sharing \
                 and other portals won't find this session"
            );
            return;
        }
    };
    // It takes a few milliseconds; wait, so what starts next finds the new
    // values, but not for ever. The kernel reaps our children
    // (`main::setup_signals`), so once it is done there is nothing to wait
    // for: that is an error here, not an exit status.
    let deadline = Instant::now() + Duration::from_secs(1);
    while let Ok(None) = child.try_wait() {
        if Instant::now() > deadline {
            eprintln!("0xin: dbus-update-activation-environment is slow; going on without it");
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    eprintln!("0xin: passed {} on to D-Bus and systemd", names.join(" "));
}
