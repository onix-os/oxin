//! Work for once the current event is done.
//!
//! Some wlroots calls emit a signal straight back into 0xin: moving keyboard
//! focus emits the seat's `focus_change` before `wlr_seat_keyboard_notify_enter`
//! returns. The code that made the call still holds the `Server` then, so a
//! handler wlroots reaches that way must not borrow it (see
//! `state::ServerBorrow`). It queues what it would have done here instead,
//! and the event loop runs the queue as soon as it is idle — after the
//! current event, before it waits for the next.
//!
//! The queue is its own allocation, outside the `Server`: queueing from
//! inside such a handler touches nothing the caller holds.

use crate::state::Server;
use crate::wlr;
use std::os::raw::c_void;
use std::ptr;

type Job = Box<dyn FnOnce(&mut Server)>;

pub(crate) struct Later {
    server: *mut Server,
    event_loop: *mut wlr::wl_event_loop,
    jobs: Vec<Job>,
    /// The idle source that will run `jobs`, or null when none is queued.
    idle: *mut wlr::wl_event_source,
}

/// The queue for `server`. It lives as long as the process.
pub(crate) unsafe fn new(server: *mut Server, event_loop: *mut wlr::wl_event_loop) -> *mut Later {
    Box::into_raw(Box::new(Later {
        server,
        event_loop,
        jobs: Vec::new(),
        idle: ptr::null_mut(),
    }))
}

/// Run `job` with the `Server` once the current event is done. Jobs run in
/// the order they were queued.
pub(crate) unsafe fn run(later: *mut Later, job: impl FnOnce(&mut Server) + 'static) {
    (*later).jobs.push(Box::new(job));
    if (*later).idle.is_null() {
        (*later).idle =
            wlr::wl_event_loop_add_idle((*later).event_loop, Some(run_jobs), later as *mut c_void);
    }
}

unsafe extern "C" fn run_jobs(userdata: *mut c_void) {
    let later = userdata as *mut Later;
    // libwayland removes an idle source once it has run. A job that queues
    // another adds a new one, which runs in this same idle pass.
    (*later).idle = ptr::null_mut();
    let jobs = std::mem::take(&mut (*later).jobs);
    let (_held, server) = Server::enter((*later).server);
    for job in jobs {
        job(server);
    }
}
