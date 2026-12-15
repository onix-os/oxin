//! The built-in bind table, replicating 0xin's original hardcoded behavior.
//! Always the starting point for `Config::binds` — see the module doc
//! comment in `mod.rs` for how a config file's own `bind =` lines layer on
//! top of this instead of replacing it.

use super::names::key;
use super::types::*;

pub(crate) fn default_binds(modifier: u32) -> Vec<Bind> {
    let m = modifier;
    let ms = modifier | MOD_SHIFT;
    let mc = modifier | MOD_CTRL;
    let mut binds = vec![
        Bind {
            mods: m,
            keysym: key("Return"),
            action: Action::Spawn("kitty".into()),
        },
        Bind {
            mods: m,
            keysym: key("Q"),
            action: Action::Close,
        },
        Bind {
            mods: ms,
            keysym: key("Q"),
            action: Action::Quit,
        },
        Bind {
            mods: m,
            keysym: key("H"),
            action: Action::MoveFocus(Direction::Left),
        },
        Bind {
            mods: m,
            keysym: key("J"),
            action: Action::MoveFocus(Direction::Down),
        },
        Bind {
            mods: m,
            keysym: key("K"),
            action: Action::MoveFocus(Direction::Up),
        },
        Bind {
            mods: m,
            keysym: key("L"),
            action: Action::MoveFocus(Direction::Right),
        },
        Bind {
            mods: ms,
            keysym: key("H"),
            action: Action::MoveWindow(Direction::Left),
        },
        Bind {
            mods: ms,
            keysym: key("J"),
            action: Action::MoveWindow(Direction::Down),
        },
        Bind {
            mods: ms,
            keysym: key("K"),
            action: Action::MoveWindow(Direction::Up),
        },
        Bind {
            mods: ms,
            keysym: key("L"),
            action: Action::MoveWindow(Direction::Right),
        },
        Bind {
            mods: mc,
            keysym: key("H"),
            action: Action::ResizeWindow(Direction::Left),
        },
        Bind {
            mods: mc,
            keysym: key("J"),
            action: Action::ResizeWindow(Direction::Down),
        },
        Bind {
            mods: mc,
            keysym: key("K"),
            action: Action::ResizeWindow(Direction::Up),
        },
        Bind {
            mods: mc,
            keysym: key("L"),
            action: Action::ResizeWindow(Direction::Right),
        },
        Bind {
            mods: m,
            keysym: key("F"),
            action: Action::Fullscreen,
        },
        Bind {
            mods: m,
            keysym: key("V"),
            action: Action::ToggleFloating,
        },
    ];
    // The way back out of a remote desktop that has every key. Not on MOD:
    // the remote already saw Super go down, and a lone Super tap (this key
    // being the compositor's) would open the Windows Start menu on it.
    binds.push(Bind {
        mods: MOD_CTRL | MOD_ALT,
        keysym: key("Escape"),
        action: Action::PassKeys,
    });
    // 1–9, and 0 for workspace 10, as in Hyprland's example config. More
    // exist on demand; these are only the ones with a key.
    for i in 0..10usize {
        let name = ((i + 1) % 10).to_string();
        binds.push(Bind {
            mods: m,
            keysym: key(&name),
            action: Action::Workspace(i),
        });
        binds.push(Bind {
            mods: ms,
            keysym: key(&name),
            action: Action::MoveToWorkspace {
                workspace: i,
                follow: true,
            },
        });
    }
    // The focused output's special workspace, as Hyprland's `special`.
    binds.push(Bind {
        mods: m,
        keysym: key("A"),
        action: Action::ToggleSpecial,
    });
    binds.push(Bind {
        mods: ms,
        keysym: key("A"),
        action: Action::MoveToSpecial { follow: true },
    });
    // From monitor to monitor. Up and down, since left and right on this
    // chord are commonly the neighbouring workspaces.
    binds.push(Bind {
        mods: m | MOD_ALT,
        keysym: key("Down"),
        action: Action::FocusMonitorNext,
    });
    binds.push(Bind {
        mods: m | MOD_ALT,
        keysym: key("Up"),
        action: Action::FocusMonitorPrevious,
    });
    binds
}
