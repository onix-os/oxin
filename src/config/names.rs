//! Resolving the names a config writes to what the compositor matches on.
//!
//! Modifier names, xkb key names, and the reverse mapping for reporting. This
//! is all that survived the line-based `0xin.conf` parser: the format is gone,
//! but the vocabulary it established is what `init.lua` still speaks, so
//! `"MOD+SHIFT+q"` means what it always did.
//!
//! And the built-in actions by name, which `oxin.action` and `0xinctl
//! dispatch` both speak: `workspace 3` from a shell is
//! `oxin.action.workspace(3)` in a config.

use super::types::{Action, Direction, MonitorLayout, MOD_ALT, MOD_CTRL, MOD_LOGO, MOD_SHIFT};
use std::ffi::CString;

/// Built-in actions that take no argument, by name.
pub(crate) const PLAIN_ACTIONS: &[(&str, Action)] = &[
    ("close", Action::Close),
    ("quit", Action::Quit),
    ("fullscreen", Action::Fullscreen),
    ("solo", Action::ToggleSolo),
    ("float", Action::ToggleFloating),
    ("focus_next", Action::FocusNext),
    ("focus_prev", Action::FocusPrev),
    ("workspace_next", Action::WorkspaceNext),
    ("workspace_prev", Action::WorkspacePrevious),
    ("focus_monitor_next", Action::FocusMonitorNext),
    ("focus_monitor_prev", Action::FocusMonitorPrevious),
    (
        "move_to_workspace_next",
        Action::MoveToWorkspaceNext { follow: true },
    ),
    (
        "move_to_workspace_prev",
        Action::MoveToWorkspacePrevious { follow: true },
    ),
    ("special", Action::ToggleSpecial),
    ("move_to_special", Action::MoveToSpecial { follow: true }),
    ("keyboard_show", Action::KeyboardShow),
    ("keyboard_hide", Action::KeyboardHide),
    ("keyboard_toggle", Action::KeyboardToggle),
    ("reload", Action::Reload),
    ("pass_keys", Action::PassKeys),
];

/// The ones that take an argument, for error messages.
pub(crate) const ACTIONS_WITH_ARG: &[&str] = &[
    "spawn",
    "scratchpad",
    "focus",
    "move",
    "resize",
    "workspace",
    "move_to_workspace",
    "monitor_layout",
];

/// Every action's name, for an error that has to say what exists.
pub(crate) fn action_names() -> String {
    format!(
        "taking no argument: {}; taking one: {}",
        PLAIN_ACTIONS
            .iter()
            .map(|(n, _)| *n)
            .collect::<Vec<_>>()
            .join(", "),
        ACTIONS_WITH_ARG.join(", "),
    )
}

/// A direction: the long names, and the single letters the `.conf` format
/// used.
pub(crate) fn direction(s: &str) -> Option<Direction> {
    match s.to_ascii_lowercase().as_str() {
        "l" | "left" => Some(Direction::Left),
        "r" | "right" => Some(Direction::Right),
        "u" | "up" => Some(Direction::Up),
        "d" | "down" => Some(Direction::Down),
        _ => None,
    }
}

/// A 1-based workspace number, as configs and scripts write them, as the
/// 0-based one `Action` carries. Any number may be used (workspaces are made
/// on demand) up to the 32-bit limit Hyprland also has.
pub(crate) fn workspace_number(n: i64) -> Result<usize, String> {
    let max = crate::state::MAX_WORKSPACE;
    if !(1..=max as i64).contains(&n) {
        return Err(format!("workspaces are numbered from 1 to {max}, got {n}"));
    }
    Ok(n as usize - 1)
}

/// An action written out in words, as `0xinctl dispatch` sends it: the name
/// `oxin.action` gives it, then its argument. `close`, `workspace 3`,
/// `focus left`, `move_to_workspace 3 follow=false`, `spawn foot -e htop`
/// (the rest of the line, run by `sh` as `oxin.action.spawn` runs it),
/// `scratchpad term`.
pub(crate) fn parse_action(text: &str) -> Result<Action, String> {
    let text = text.trim();
    let (name, rest) = match text.split_once(char::is_whitespace) {
        Some((name, rest)) => (name, rest.trim()),
        None => (text, ""),
    };
    // Plain, or with the one option the window moves take.
    // Moves with no number: plain, or told to stay put.
    let moving: Option<fn(bool) -> Action> = match name {
        "move_to_special" => Some(|follow| Action::MoveToSpecial { follow }),
        "move_to_workspace_next" => Some(|follow| Action::MoveToWorkspaceNext { follow }),
        "move_to_workspace_prev" => Some(|follow| Action::MoveToWorkspacePrevious { follow }),
        _ => None,
    };
    if let Some(make) = moving {
        return match rest {
            "" | "follow=true" => Ok(make(true)),
            "follow=false" => Ok(make(false)),
            _ => Err(format!(
                "{name}: takes nothing, or follow=false, got {rest:?}"
            )),
        };
    }
    if let Some((_, action)) = PLAIN_ACTIONS.iter().find(|(n, _)| *n == name) {
        if !rest.is_empty() {
            return Err(format!("{name} takes no argument, got {rest:?}"));
        }
        return Ok(action.clone());
    }
    let words: Vec<&str> = rest.split_whitespace().collect();
    match name {
        "" => Err(format!("no action given ({})", action_names())),
        "spawn" | "scratchpad" if rest.is_empty() => Err(format!("{name} needs an argument")),
        "spawn" => Ok(Action::Spawn(rest.to_string())),
        "scratchpad" => Ok(Action::Scratchpad(rest.to_string())),
        "focus" | "move" | "resize" => {
            let dir = match words[..] {
                [dir] => direction(dir),
                _ => None,
            }
            .ok_or_else(|| format!("{name}: expected left, right, up or down, got {rest:?}"))?;
            Ok(match name {
                "focus" => Action::MoveFocus(dir),
                "move" => Action::MoveWindow(dir),
                _ => Action::ResizeWindow(dir),
            })
        }
        "monitor_layout" => match words[..] {
            ["toggle"] => Ok(Action::MonitorLayout(None)),
            [layout] => MonitorLayout::from_name(layout)
                .map(|l| Action::MonitorLayout(Some(l)))
                .ok_or_else(|| format!("{name}: expected right, above or toggle, got {rest:?}")),
            _ => Err(format!(
                "{name}: expected right, above or toggle, got {rest:?}"
            )),
        },
        "workspace" => match words[..] {
            [n] => Ok(Action::Workspace(workspace_word(name, n)?)),
            _ => Err(format!(
                "{name}: expected one workspace number, got {rest:?}"
            )),
        },
        "move_to_workspace" => {
            let (n, follow) = match words[..] {
                [n] | [n, "follow=true"] => (n, true),
                [n, "follow=false"] => (n, false),
                _ => {
                    return Err(format!(
                        "{name}: expected a workspace number, then optionally \
                         follow=false, got {rest:?}"
                    ))
                }
            };
            Ok(Action::MoveToWorkspace {
                workspace: workspace_word(name, n)?,
                follow,
            })
        }
        _ => Err(format!("no action {name:?} ({})", action_names())),
    }
}

/// `workspace_number` for a word on a command line.
fn workspace_word(action: &str, word: &str) -> Result<usize, String> {
    let n = word
        .parse::<i64>()
        .map_err(|_| format!("{action}: expected a workspace number, got {word:?}"))?;
    workspace_number(n).map_err(|e| format!("{action}: {e}"))
}

/// Parse a modifier spec like `SUPER SHIFT`, `super+shift`, `MOD`, `$mod`.
/// `MOD`/`$mod`/`mainmod` expand to `primary`.
pub(crate) fn parse_mods(spec: &str, primary: u32) -> Option<u32> {
    let mut bits = 0;
    for tok in spec.split(['+', ' ', '\t']).filter(|t| !t.is_empty()) {
        bits |= match tok.to_ascii_uppercase().trim_start_matches('$') {
            "MOD" | "MAINMOD" => primary,
            "SUPER" | "LOGO" | "WIN" => MOD_LOGO,
            "ALT" | "MOD1" => MOD_ALT,
            "SHIFT" => MOD_SHIFT,
            "CTRL" | "CONTROL" => MOD_CTRL,
            _ => return None,
        };
    }
    Some(bits)
}

/// Resolve a key name to a keysym, or None if xkb doesn't know it.
pub(crate) fn keysym_from_name(name: &str) -> Option<u32> {
    let c = CString::new(name).ok()?;
    // Case-insensitive: bindings match level-0 keysyms, so "Q" gives the
    // unshifted q that key handling reports.
    let sym = unsafe {
        crate::wlr::xkb_keysym_from_name(
            c.as_ptr(),
            crate::wlr::xkb_keysym_flags_XKB_KEYSYM_CASE_INSENSITIVE,
        )
    };
    (sym != 0).then_some(sym)
}

/// Like `keysym_from_name` but for trusted built-in defaults (must resolve).
pub(crate) fn key(name: &str) -> u32 {
    keysym_from_name(name).expect("built-in default key name should resolve")
}

/// How a modifier is named back to the user — in a log line, and when a config
/// reads `oxin.modifier` without having written it.
pub(crate) fn mod_name(m: u32) -> &'static str {
    match m {
        MOD_ALT => "Alt",
        MOD_LOGO => "Super",
        _ => "custom",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_parse_by_the_names_lua_uses() {
        assert_eq!(parse_action("close"), Ok(Action::Close));
        assert_eq!(parse_action("  solo \n"), Ok(Action::ToggleSolo));
        assert_eq!(parse_action("workspace 3"), Ok(Action::Workspace(2)));
        assert_eq!(
            parse_action("focus L"),
            Ok(Action::MoveFocus(Direction::Left))
        );
        assert_eq!(
            parse_action("resize down"),
            Ok(Action::ResizeWindow(Direction::Down))
        );
        assert_eq!(
            parse_action("move_to_workspace 2"),
            Ok(Action::MoveToWorkspace {
                workspace: 1,
                follow: true
            })
        );
        assert_eq!(
            parse_action("move_to_special"),
            Ok(Action::MoveToSpecial { follow: true })
        );
        assert_eq!(
            parse_action("move_to_special follow=false"),
            Ok(Action::MoveToSpecial { follow: false })
        );
        assert_eq!(
            parse_action("move_to_workspace_next"),
            Ok(Action::MoveToWorkspaceNext { follow: true })
        );
        assert_eq!(
            parse_action("move_to_workspace_prev follow=false"),
            Ok(Action::MoveToWorkspacePrevious { follow: false })
        );
        assert_eq!(parse_action("special"), Ok(Action::ToggleSpecial));
        assert_eq!(
            parse_action("move_to_workspace 2 follow=false"),
            Ok(Action::MoveToWorkspace {
                workspace: 1,
                follow: false
            })
        );
        assert_eq!(
            parse_action("spawn foot -e  htop"),
            Ok(Action::Spawn("foot -e  htop".into()))
        );
        assert_eq!(
            parse_action("scratchpad term"),
            Ok(Action::Scratchpad("term".into()))
        );
        assert_eq!(
            parse_action("monitor_layout above"),
            Ok(Action::MonitorLayout(Some(MonitorLayout::Above)))
        );
        assert_eq!(
            parse_action("monitor_layout toggle"),
            Ok(Action::MonitorLayout(None))
        );
        assert!(parse_action("monitor_layout").is_err());
        assert!(parse_action("monitor_layout left").is_err());
    }

    #[test]
    fn bad_actions_say_what_is_wrong() {
        let err = |text: &str| parse_action(text).unwrap_err();
        assert!(
            err("clsoe").contains("no action \"clsoe\""),
            "{}",
            err("clsoe")
        );
        assert!(err("clsoe").contains("move_to_workspace"));
        assert!(err("").contains("no action given"));
        assert!(err("close now").contains("takes no argument"));
        assert!(err("focus sideways").contains("left, right, up or down"));
        assert!(err("workspace").contains("one workspace number"));
        assert!(err("workspace x").contains("expected a workspace number"));
        assert!(err("workspace 0").contains("numbered from 1"));
        assert!(err("move_to_workspace 2 follow=no").contains("follow=false"));
        assert!(err("move_to_special 2").contains("follow=false"));
        assert!(err("move_to_workspace_next 2").contains("follow=false"));
        assert!(err("spawn").contains("needs an argument"));
    }
}
