//! Reload the config when it is saved (Stage 31).
//!
//! The directories come from `lua::plugins::watch_dirs`, watched with
//! inotify. A save is rarely one event —
//! an editor writes a temporary, renames it over the original, and may touch a
//! backup on the way — so events only arm a short timer, and the reload runs
//! once things have been quiet for `DEBOUNCE_MS`.

use crate::lua::{plugins, session};
use crate::state::Server;
use crate::wlr;
use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::raw::c_void;
use std::os::unix::ffi::OsStrExt;

/// Quiet time after the last relevant event before reloading. Long enough to
/// cover an editor's write-then-rename, short enough to feel immediate.
const DEBOUNCE_MS: i32 = 200;

pub(crate) unsafe fn setup(
    server: &mut Server,
    event_loop: *mut wlr::wl_event_loop,
    userdata: *mut c_void,
) -> Result<(), String> {
    let fd = wlr::inotify_init1((wlr::IN_NONBLOCK | wlr::IN_CLOEXEC) as i32);
    if fd < 0 {
        return Err("cannot open inotify".into());
    }
    // SAFETY: a fresh fd from inotify_init1, owned by nothing else.
    let fd = OwnedFd::from_raw_fd(fd);
    if crate::wl::add_readable(event_loop, fd.as_raw_fd(), handle_readable, userdata).is_null() {
        return Err("cannot register inotify with the Wayland event loop".into());
    }
    server.watch_fd = Some(fd);
    let watched = watch(server);
    eprintln!("0xin: watching {watched} directories for config changes");
    Ok(())
}

/// Add a watch for every directory the config can load from. Re-adding one
/// already watched is a no-op, so this is also how directories created since
/// the last reload (a new `plugin/`) start being watched.
fn watch(server: &Server) -> usize {
    let Some(fd) = &server.watch_fd else {
        return 0;
    };
    let config = session::config_path();
    let dirs = plugins::watch_dirs(config.as_deref(), &plugins::runtimepath());
    let mut watched = 0;
    for dir in dirs {
        let Ok(path) = CString::new(dir.as_os_str().as_bytes()) else {
            continue;
        };
        // Directories, not files: editors save by writing a temporary and
        // renaming it over the original, which a watch on the file would lose.
        let mask = wlr::IN_CLOSE_WRITE
            | wlr::IN_MOVED_TO
            | wlr::IN_MOVED_FROM
            | wlr::IN_CREATE
            | wlr::IN_DELETE
            | wlr::IN_ONLYDIR;
        // SAFETY: a valid fd and a NUL-terminated path.
        if unsafe { wlr::inotify_add_watch(fd.as_raw_fd(), path.as_ptr(), mask) } >= 0 {
            watched += 1;
        }
    }
    watched
}

/// Read every pending inotify record from `fd`; whether any could change the
/// config.
unsafe fn drain(fd: i32) -> bool {
    let mut buf = [0u8; 4096];
    let mut relevant = false;
    loop {
        let len = wlr::read(fd, buf.as_mut_ptr() as *mut c_void, buf.len() as _);
        if len <= 0 {
            // EAGAIN: drained. Anything else: nothing more to read either.
            return relevant;
        }
        relevant |= any_relevant(&buf[..len as usize]);
    }
}

/// Whether any of the inotify records in `records` could change the config:
/// a `.lua` file, a directory (created or removed, maybe a `plugin/` that
/// changes what there is to watch), or a lost queue (which may have hidden a
/// save). Each record is a `struct inotify_event` (wd, mask, cookie, len)
/// followed by `len` bytes of NUL-padded name.
fn any_relevant(records: &[u8]) -> bool {
    const HEADER: usize = 16;
    let field = |at: usize| u32::from_ne_bytes(records[at..at + 4].try_into().unwrap());
    let mut at = 0;
    let mut relevant = false;
    while at + HEADER <= records.len() {
        let mask = field(at + 4);
        let len = field(at + 12) as usize;
        let end = (at + HEADER + len).min(records.len());
        let name = &records[at + HEADER..end];
        let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(name.len())];
        if mask & (wlr::IN_Q_OVERFLOW | wlr::IN_ISDIR) != 0
            || (name.len() > 4 && name.ends_with(b".lua"))
        {
            relevant = true;
        }
        at = end;
    }
    relevant
}

unsafe extern "C" fn handle_readable(userdata: *mut c_void, _data: *mut c_void) {
    let (_held, server) = Server::enter(userdata as *mut Server);
    let Some(fd) = &server.watch_fd else {
        return;
    };
    if !drain(fd.as_raw_fd()) {
        return;
    }
    // Restart the quiet period: only the last event of a burst reloads.
    if !server.watch_timer.is_null() {
        crate::wl::remove_source(server.watch_timer);
    }
    server.watch_timer =
        crate::wl::add_timer(server.event_loop, DEBOUNCE_MS, handle_timer, userdata);
}

unsafe extern "C" fn handle_timer(userdata: *mut c_void, source: *mut c_void) {
    let (_held, server) = Server::enter(userdata as *mut Server);
    let source = source as *mut crate::wl::Source;
    if server.watch_timer != source {
        return;
    }
    server.watch_timer = std::ptr::null_mut();
    crate::wl::remove_source(source);

    if server.locked {
        eprintln!(
            "0xin: config changed while the session is locked; run `0xinctl reload` \
             after unlocking"
        );
        return;
    }
    // A failure has already been reported in full; the session carries on
    // with the config it had.
    let _ = crate::reload::reload(server);
    watch(server);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One inotify record as the kernel writes it: the name padded with NULs.
    fn record(mask: u32, name: &str) -> Vec<u8> {
        let padded = if name.is_empty() {
            0
        } else {
            (name.len() + 1).next_multiple_of(16)
        };
        let mut r = Vec::new();
        r.extend_from_slice(&1i32.to_ne_bytes()); // wd
        r.extend_from_slice(&mask.to_ne_bytes());
        r.extend_from_slice(&0u32.to_ne_bytes()); // cookie
        r.extend_from_slice(&(padded as u32).to_ne_bytes());
        r.extend_from_slice(name.as_bytes());
        r.resize(16 + padded, 0);
        r
    }

    #[test]
    fn lua_files_directories_and_overflow_count() {
        assert!(any_relevant(&record(wlr::IN_CLOSE_WRITE, "init.lua")));
        assert!(any_relevant(&record(
            wlr::IN_CREATE | wlr::IN_ISDIR,
            "plugin"
        )));
        assert!(any_relevant(&record(wlr::IN_Q_OVERFLOW, "")));
    }

    #[test]
    fn other_files_do_not() {
        assert!(!any_relevant(&record(wlr::IN_CLOSE_WRITE, "init.lua~")));
        assert!(!any_relevant(&record(wlr::IN_MOVED_FROM, ".init.lua.swp")));
        assert!(!any_relevant(&record(wlr::IN_CREATE, ".lua")));
        assert!(!any_relevant(&[]));
    }

    #[test]
    fn finds_a_save_among_other_records() {
        // An editor's save: a backup, a temporary, then the rename.
        let mut burst = record(wlr::IN_CREATE, "init.lua~");
        burst.extend(record(wlr::IN_CLOSE_WRITE, "4913"));
        burst.extend(record(wlr::IN_MOVED_TO, "init.lua"));
        assert!(any_relevant(&burst));
        assert!(!any_relevant(&burst[..burst.len() - 32]));
    }
}
