//! Wayland plumbing: listening to a `wl_signal`, and fd/timer sources on the
//! event loop.
//!
//! A listener is a plain function plus a userdata pointer, not a closure:
//! handlers often remove their own listener while running (every destroy
//! handler does), and the function pointer and userdata are copied out
//! before the call, so freeing the listener mid-call is fine — a closure's
//! captures would be freed while it still runs.

use std::os::raw::{c_int, c_void};
use std::ptr;

use crate::wlr;

/// What a listener calls: `(userdata, the signal's data)`.
pub(crate) type Callback = unsafe extern "C" fn(*mut c_void, *mut c_void);

/// A `wl_listener` with our callback; `wl_listener` first, so libwayland's
/// pointer to it is a pointer to this.
#[repr(C)]
pub(crate) struct Listener {
    listener: wlr::wl_listener,
    callback: Callback,
    userdata: *mut c_void,
    once: bool,
}

unsafe extern "C" fn notify(listener: *mut wlr::wl_listener, data: *mut c_void) {
    let l = listener as *mut Listener;
    let (callback, userdata) = ((*l).callback, (*l).userdata);
    if (*l).once {
        remove(l);
    }
    callback(userdata, data);
}

/// Listen to `signal`, until `remove`d. That must happen by the time the
/// object owning the signal is destroyed: wlroots asserts that a destroyed
/// object's signals have no listeners left.
pub(crate) unsafe fn listen(
    signal: *mut wlr::wl_signal,
    callback: Callback,
    userdata: *mut c_void,
) -> *mut Listener {
    add(signal, callback, userdata, false)
}

/// Listen to `signal` for one emission: the listener is gone before
/// `callback` runs. For a destroy signal, so the handler needn't remove it.
pub(crate) unsafe fn listen_once(
    signal: *mut wlr::wl_signal,
    callback: Callback,
    userdata: *mut c_void,
) -> *mut Listener {
    add(signal, callback, userdata, true)
}

unsafe fn add(
    signal: *mut wlr::wl_signal,
    callback: Callback,
    userdata: *mut c_void,
    once: bool,
) -> *mut Listener {
    let l = Box::into_raw(Box::new(Listener {
        listener: wlr::wl_listener {
            link: wlr::wl_list {
                prev: ptr::null_mut(),
                next: ptr::null_mut(),
            },
            notify: Some(notify),
        },
        callback,
        userdata,
        once,
    }));
    // `wl_signal_add` is a static inline: append to the listener list.
    wlr::wl_list_insert((*signal).listener_list.prev, &mut (*l).listener.link);
    l
}

/// Stop listening and free the listener; null is a no-op. Fine from inside
/// its own callback (wlroots emits with `wl_signal_emit_mutable`).
pub(crate) unsafe fn remove(l: *mut Listener) {
    if l.is_null() {
        return;
    }
    wlr::wl_list_remove(&mut (*l).listener.link);
    drop(Box::from_raw(l));
}

/// The items on the `wl_list` at `head`, front to back, each holding its
/// link `link_offset` bytes in (`std::mem::offset_of!`). What C's
/// `wl_list_for_each` walks; a snapshot, so the list may change meanwhile.
pub(crate) unsafe fn items<T>(head: *mut wlr::wl_list, link_offset: usize) -> Vec<*mut T> {
    let mut items = Vec::new();
    let mut link = (*head).next;
    while link != head {
        items.push((link as *mut u8).sub(link_offset) as *mut T);
        link = (*link).next;
    }
    items
}

/// A readable-fd or timer source: our callback, and the source to remove.
pub(crate) struct Source {
    callback: Callback,
    userdata: *mut c_void,
    source: *mut wlr::wl_event_source,
}

unsafe extern "C" fn fd_ready(_fd: c_int, mask: u32, data: *mut c_void) -> c_int {
    if mask & wlr::WL_EVENT_READABLE != 0 {
        let s = data as *mut Source;
        ((*s).callback)((*s).userdata, ptr::null_mut());
    }
    0
}

unsafe extern "C" fn timer_fired(data: *mut c_void) -> c_int {
    let s = data as *mut Source;
    // The callback gets its own source, to remove (`remove_source`) once done.
    ((*s).callback)((*s).userdata, s as *mut c_void);
    0
}

/// Call `callback(userdata, NULL)` whenever `fd` is readable, for as long as
/// the event loop runs. Null if it couldn't be added.
pub(crate) unsafe fn add_readable(
    event_loop: *mut wlr::wl_event_loop,
    fd: c_int,
    callback: Callback,
    userdata: *mut c_void,
) -> *mut Source {
    let s = Box::into_raw(Box::new(Source {
        callback,
        userdata,
        source: ptr::null_mut(),
    }));
    (*s).source = wlr::wl_event_loop_add_fd(
        event_loop,
        fd,
        wlr::WL_EVENT_READABLE,
        Some(fd_ready),
        s as *mut c_void,
    );
    if (*s).source.is_null() {
        drop(Box::from_raw(s));
        return ptr::null_mut();
    }
    s
}

/// Call `callback(userdata, the source)` once, `delay_ms` from now. Null if
/// it couldn't be added. Remove it with `remove_source` (also once it fired).
pub(crate) unsafe fn add_timer(
    event_loop: *mut wlr::wl_event_loop,
    delay_ms: c_int,
    callback: Callback,
    userdata: *mut c_void,
) -> *mut Source {
    let s = Box::into_raw(Box::new(Source {
        callback,
        userdata,
        source: ptr::null_mut(),
    }));
    (*s).source = wlr::wl_event_loop_add_timer(event_loop, Some(timer_fired), s as *mut c_void);
    if (*s).source.is_null() || wlr::wl_event_source_timer_update((*s).source, delay_ms) < 0 {
        if !(*s).source.is_null() {
            wlr::wl_event_source_remove((*s).source);
        }
        drop(Box::from_raw(s));
        return ptr::null_mut();
    }
    s
}

/// Fire a timer made by `add_timer` once more, `delay_ms` from now (again,
/// if it fired already; instead, if it hadn't yet).
pub(crate) unsafe fn rearm(s: *mut Source, delay_ms: c_int) {
    wlr::wl_event_source_timer_update((*s).source, delay_ms);
}

/// Remove a source made by `add_readable` or `add_timer`; null is a no-op.
pub(crate) unsafe fn remove_source(s: *mut Source) {
    if s.is_null() {
        return;
    }
    wlr::wl_event_source_remove((*s).source);
    drop(Box::from_raw(s));
}
