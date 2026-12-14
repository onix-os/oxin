//! Tiny line-based local control socket used by the bundled `0xinctl`:
//! query the compositor (`workspaces`, `windows`) and drive it (`dispatch`
//! any built-in action by its `oxin.action` name) from a script.
//!
//! Each request is read and answered right there in the event loop, so a
//! client gets [`STALL`] to send it and to take the reply, and no more: one
//! that connects and then sends nothing (a stuck script, `nc -U` left open)
//! would otherwise hold up input and drawing until it went away. `events`
//! bounds its subscribers the same way, by dropping one that falls behind.

use crate::state::{Server, Toplevel};
use crate::wallpaper;
use crate::wlr;
use std::env;
use std::ffi::CStr;
use std::fs;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::raw::c_void;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::time::Duration;

/// How long a client may take to send its request, and to take the reply.
/// `0xinctl` sends the moment it connects, and a reply fits in the socket's
/// buffer, so only a client that is stuck ever waits this long.
const STALL: Duration = Duration::from_millis(100);

fn socket_path() -> Result<PathBuf, String> {
    let runtime =
        env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| "XDG_RUNTIME_DIR is not set".to_string())?;
    let display = env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "default".into());
    let safe_display = display.replace('/', "_");
    Ok(PathBuf::from(runtime).join(format!("0xin-control-{safe_display}.sock")))
}

pub(crate) unsafe fn setup(
    server: &mut Server,
    event_loop: *mut wlr::wl_event_loop,
    userdata: *mut c_void,
) -> Result<(), String> {
    let path = socket_path()?;
    if path.exists() {
        fs::remove_file(&path)
            .map_err(|error| format!("cannot remove stale {}: {error}", path.display()))?;
    }
    let listener = UnixListener::bind(&path)
        .map_err(|error| format!("cannot bind {}: {error}", path.display()))?;
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("cannot make control socket nonblocking: {error}"))?;
    let fd = listener.as_raw_fd();
    server.control_listener = Some(listener);
    server.control_path = Some(path.clone());
    if crate::wl::add_readable(event_loop, fd, handle_readable, userdata).is_null() {
        server.control_listener = None;
        server.control_path = None;
        fs::remove_file(&path).ok();
        return Err("cannot register control socket with Wayland event loop".into());
    }
    eprintln!("0xin: control socket = {}", path.display());
    Ok(())
}

pub(crate) fn cleanup(server: &Server) {
    if let Some(path) = &server.control_path {
        fs::remove_file(path).ok();
    }
}

unsafe extern "C" fn handle_readable(userdata: *mut c_void, _data: *mut c_void) {
    let server = userdata as *mut Server;
    let accepted = Server::with(server, |server| {
        server
            .control_listener
            .as_ref()
            .map(|listener| listener.accept())
    });
    let Some(Ok((mut stream, _))) = accepted else {
        return;
    };
    // An accepted socket doesn't take the listener's nonblocking mode: unbounded,
    // the read below waits for as long as the client likes.
    if stream.set_read_timeout(Some(STALL)).is_err()
        || stream.set_write_timeout(Some(STALL)).is_err()
    {
        return;
    }

    let mut bytes = [0u8; 16 * 1024];
    let response = match stream.read(&mut bytes) {
        Ok(0) => "error empty request\n".to_string(),
        Ok(length) => {
            let request = String::from_utf8_lossy(&bytes[..length]);
            respond(server, request.trim())
        }
        Err(error) => format!("error cannot read request: {error}\n"),
    };
    stream.write_all(response.as_bytes()).ok();
}

/// The answer to one request. Adding or removing an output is the one that
/// can't hold the `Server` throughout: wlroots runs 0xin's own output
/// handlers before it returns, and they borrow it themselves. So what to
/// change is worked out with the `Server` borrowed, and changed after.
unsafe fn respond(server: *mut Server, request: &str) -> String {
    let result = match request.strip_prefix("headless-output ") {
        Some(argument) => Server::with(server, |server| headless_output(server, argument))
            .and_then(|change| change.make()),
        None => return Server::with(server, |server| dispatch(server, request)),
    };
    match result {
        Ok(()) => "ok\n".into(),
        Err(error) => format!("error {error}\n"),
    }
}
unsafe fn dispatch(server: &mut Server, request: &str) -> String {
    if request == "workspaces" {
        return query_workspaces(server);
    }
    // Read-only too, like `workspaces`.
    if request == "windows" {
        return query_windows(server);
    }
    // Read-only, and exempt from the lock check for the same reason
    // `workspaces` is: it only reports. Worth having at all because a config
    // that failed to load leaves a *working* compositor on defaults, which is
    // otherwise indistinguishable from one that loaded fine — the message
    // went to a log the user may never see.
    if request == "config-error" {
        return match config_error(server) {
            Some(message) => format!("ok\n{}\n", message.trim_end()),
            None => "ok\nconfig loaded without error\n".into(),
        };
    }
    if server.locked {
        return "error session is locked\n".into();
    }
    if request == "quit" {
        wlr::wl_display_terminate(server.display);
        return "ok\n".into();
    }
    // Any built-in action, by the name a config gives it: what a key bound
    // to it would do, from a script.
    if let Some(text) = request
        .strip_prefix("dispatch")
        .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
    {
        return match crate::config::names::parse_action(text) {
            Ok(action) => {
                crate::keybindings::dispatch_action(server, action);
                "ok\n".into()
            }
            Err(error) => format!("error {error}\n"),
        };
    }
    if request == "reload" {
        return match crate::reload::reload(server) {
            Ok(()) => "ok\n".into(),
            Err(error) => format!("error {}\n", error.trim_end()),
        };
    }
    if let Some(name) = request.strip_prefix("scratchpad ") {
        return match crate::scratchpad::toggle(server, name.trim()) {
            Ok(()) => "ok\n".into(),
            Err(error) => format!("error {error}\n"),
        };
    }
    if let Some(argument) = request.strip_prefix("rotate ") {
        return match parse_rotate(argument) {
            Some((name, transform)) => match crate::output::rotate(server, name, transform) {
                Ok(()) => "ok\n".into(),
                Err(error) => format!("error {error}\n"),
            },
            None => "error expected `rotate NAME normal|90|180|270`\n".into(),
        };
    }
    let Some(argument) = request.strip_prefix("wallpaper ") else {
        return "error expected `quit`, `config-error`, `workspaces`, `windows`, \
                `dispatch ACTION [ARGUMENT]`, `reload`, `wallpaper PATH`, \
                `wallpaper clear`, `rotate NAME normal|90|180|270`, `scratchpad NAME`, \
                or `headless-output add WxH|remove NAME`\n"
            .into();
    };
    let result = if argument == "clear" {
        wallpaper::set(server, None)
    } else if argument.is_empty() {
        Err("wallpaper path is empty".into())
    } else {
        wallpaper::set(server, Some(argument))
    };
    match result {
        Ok(()) => "ok\n".into(),
        Err(error) => format!("error {error}\n"),
    }
}

/// One `output NAME WORKSPACE` line per connected monitor, then one
/// `workspace N occupied|empty OUTPUT` line per workspace that exists, in
/// number order, naming the output it belongs to (1-indexed, matching
/// `oxin.action.workspace(N)`). Workspaces are made on demand, so the numbers
/// can have gaps, and only one that is on screen can be empty. Then a
/// `special OUTPUT shown|hidden occupied|empty` line per output, for its
/// special workspace. Exempt from
/// the lock check above: unlike the mutating commands, showing workspace
/// state isn't a lock-screen security concern.
unsafe fn query_workspaces(server: &Server) -> String {
    let mut out = String::from("ok\n");
    for output in &server.outputs {
        out.push_str(&format!(
            "output {} {}\n",
            output.name,
            output.workspace + 1
        ));
    }
    for (id, workspace) in server.workspaces.iter() {
        let state = if workspace.windows.is_empty() {
            "empty"
        } else {
            "occupied"
        };
        // Its own kind of line, so a script reading numbers here gets one.
        if workspace.special {
            continue;
        }
        out.push_str(&format!(
            "workspace {} {state} {}\n",
            id + 1,
            workspace.monitor
        ));
    }
    // One per output: `special OUTPUT shown|hidden empty|occupied`.
    for (out_idx, output) in server.outputs.iter().enumerate() {
        let occupied = crate::workspaces::special_of(server, out_idx)
            .is_some_and(|id| !server.workspaces[id].windows.is_empty());
        out.push_str(&format!(
            "special {} {} {}\n",
            output.name,
            if output.special_shown {
                "shown"
            } else {
                "hidden"
            },
            if occupied { "occupied" } else { "empty" },
        ));
    }
    out
}

/// One `window WORKSPACE STATE FOCUS APP_ID TITLE` line per window: by
/// workspace number, each in its workspace's order, then hidden scratchpads.
///
/// - WORKSPACE: 1-based, `special` for one in an output's special workspace,
///   or `-` for a hidden scratchpad (on no workspace).
/// - STATE: `tiled`, `floating`, `fullscreen`, or `hidden` (a scratchpad).
/// - FOCUS: `focused` for the one window with keyboard focus, else
///   `unfocused`.
/// - APP_ID: `-` when the app set none; any whitespace in it becomes `_`, so
///   it is always one word.
/// - TITLE: the rest of the line, possibly empty or with spaces; line breaks
///   in it become spaces.
///
/// So `awk '$5 == "firefox" {print $2}'` finds Firefox's workspace.
unsafe fn query_windows(server: &Server) -> String {
    let mut out = String::from("ok\n");
    for (id, workspace) in server.workspaces.iter() {
        for &tl in &workspace.windows {
            out.push_str(&window_line(server, tl, Some(id)));
        }
    }
    for &tl in &server.scratchpad_hidden {
        out.push_str(&window_line(server, tl, None));
    }
    out
}

unsafe fn window_line(server: &Server, tl: *mut Toplevel, workspace: Option<usize>) -> String {
    let text = |p: *const std::os::raw::c_char| {
        if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    };
    let workspace = workspace.map_or("-".to_string(), |id| crate::workspaces::label(server, id));
    let state = if workspace == "-" {
        "hidden"
    } else if (*tl).fullscreen {
        "fullscreen"
    } else if (*tl).floating {
        "floating"
    } else {
        "tiled"
    };
    let focus = if server.focused_tl == tl {
        "focused"
    } else {
        "unfocused"
    };
    let app_id = text(crate::xdg_shell::app_id((*tl).xdg_toplevel));
    let app_id = if app_id.is_empty() {
        "-".to_string()
    } else {
        app_id.replace(char::is_whitespace, "_")
    };
    let title = text(crate::xdg_shell::title((*tl).xdg_toplevel)).replace(['\n', '\r'], " ");
    format!("window {workspace} {state} {focus} {app_id} {title}\n")
}

/// `headless-output add WxH` / `headless-output remove NAME`: plug and unplug
/// a monitor on the headless backend, so what that does to workspaces can be
/// tested without hardware. Refused for anything but a headless output.
/// A `headless-output` request, checked and ready to make (`respond`).
enum OutputChange {
    Add {
        backend: *mut wlr::wlr_backend,
        w: i32,
        h: i32,
    },
    Remove {
        output: *mut wlr::wlr_output,
        name: String,
    },
}

impl OutputChange {
    /// Make the change. Must run with the `Server` not borrowed.
    unsafe fn make(self) -> Result<(), String> {
        match self {
            OutputChange::Add { backend, w, h } => {
                if !crate::output::headless_add(backend, w, h) {
                    return Err("no headless backend (it failed to start; see the 0xin log)".into());
                }
            }
            OutputChange::Remove { output, name } => {
                if !crate::output::headless_remove(output) {
                    return Err(format!("{name} is not a headless output"));
                }
            }
        }
        Ok(())
    }
}

unsafe fn headless_output(server: &Server, argument: &str) -> Result<OutputChange, String> {
    // The others mutating state are refused in `dispatch`, but this one
    // never gets there.
    if server.locked {
        return Err("session is locked".into());
    }
    if let Some(size) = argument.strip_prefix("add ") {
        let (w, h) = size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<i32>().ok()?, h.parse::<i32>().ok()?)))
            .filter(|&(w, h)| w > 0 && h > 0)
            .ok_or("expected `headless-output add WIDTHxHEIGHT`")?;
        return Ok(OutputChange::Add {
            backend: server.backend,
            w,
            h,
        });
    }
    if let Some(name) = argument.strip_prefix("remove ") {
        let output = server
            .outputs
            .iter()
            .find(|o| o.name == name)
            .ok_or_else(|| format!("no output named {name}"))?
            .wlr_output;
        return Ok(OutputChange::Remove {
            output,
            name: name.to_owned(),
        });
    }
    Err("expected `headless-output add WxH` or `headless-output remove NAME`".into())
}

/// `NAME normal|90|180|270` -> (name, WL_OUTPUT_TRANSFORM_* value). Only the
/// four unflipped rotations are exposed here — that's all the accelerometer
/// watcher and manual testing need.
fn parse_rotate(argument: &str) -> Option<(&str, u32)> {
    let (name, transform) = argument.rsplit_once(' ')?;
    let transform = match transform {
        "normal" => 0,
        "90" => 1,
        "180" => 2,
        "270" => 3,
        _ => return None,
    };
    if name.is_empty() {
        return None;
    }
    Some((name, transform))
}

/// The message from a config that failed to load, if there was one.
unsafe fn config_error(server: &Server) -> Option<String> {
    let link = server.lua;
    // SAFETY: the registry is a `main` local held for the run, and nothing
    // else borrows it here.
    let (_, registry) = link.get()?;
    registry.config_error.clone()
}
