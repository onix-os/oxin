//! text-input-v3: whether the focused client has a text field enabled, which
//! shows or hides the on-screen keyboard (`keybindings::text_input_changed`).
//!
//! wlroots speaks the protocol. 0xin tells each text input when its client
//! gains or loses keyboard focus (enter/leave), and follows enable/disable.

use crate::later::Later;
use crate::{wl, wlr};
use std::os::raw::c_void;
use std::ptr;

/// The seat's text inputs. Lives as long as the process, like the seat.
struct TextInputs {
    /// Telling `keybindings` waits for the current event to end: the focus
    /// change that calls `update` comes from inside code holding the
    /// `Server`.
    later: *mut Later,
    seat: *mut wlr::wlr_seat,
    inputs: Vec<*mut TextInput>,
    /// What `text_input_changed` was last told.
    enabled: bool,
}

struct TextInput {
    all: *mut TextInputs,
    text_input: *mut wlr::wlr_text_input_v3,
    enable: *mut wl::Listener,
    disable: *mut wl::Listener,
}

pub(crate) unsafe fn setup(
    display: *mut wlr::wl_display,
    seat: *mut wlr::wlr_seat,
    later: *mut Later,
) {
    let manager = wlr::wlr_text_input_manager_v3_create(display);
    assert!(!manager.is_null(), "failed to create text-input manager");
    let all = Box::into_raw(Box::new(TextInputs {
        later,
        seat,
        inputs: Vec::new(),
        enabled: false,
    }));
    wl::listen(
        &mut (*manager).events.new_text_input,
        handle_new_text_input,
        all as *mut c_void,
    );
    wl::listen(
        &mut (*seat).keyboard_state.events.focus_change,
        handle_focus_change,
        all as *mut c_void,
    );
}

/// Tell `keybindings` when whether a focused text field is enabled changes.
unsafe fn update(all: *mut TextInputs) {
    let enabled = (*all).inputs.iter().any(|&input| {
        let text_input = (*input).text_input;
        (*text_input).current_enabled && !(*text_input).focused_surface.is_null()
    });
    if (*all).enabled != enabled {
        (*all).enabled = enabled;
        crate::later::run((*all).later, move |server| {
            crate::keybindings::text_input_changed(server, enabled)
        });
    }
}

unsafe fn same_client(a: *mut wlr::wl_resource, b: *mut wlr::wl_resource) -> bool {
    wlr::wl_resource_get_client(a) == wlr::wl_resource_get_client(b)
}

unsafe extern "C" fn handle_new_text_input(userdata: *mut c_void, data: *mut c_void) {
    let all = userdata as *mut TextInputs;
    let text_input = data as *mut wlr::wlr_text_input_v3;
    if (*text_input).seat != (*all).seat {
        return;
    }
    let input = Box::into_raw(Box::new(TextInput {
        all,
        text_input,
        enable: ptr::null_mut(),
        disable: ptr::null_mut(),
    }));
    let events = &mut (*text_input).events;
    (*input).enable = wl::listen(
        &mut events.enable,
        handle_enable_disable,
        input as *mut c_void,
    );
    (*input).disable = wl::listen(
        &mut events.disable,
        handle_enable_disable,
        input as *mut c_void,
    );
    wl::listen_once(&mut events.destroy, handle_destroy, input as *mut c_void);
    (*all).inputs.push(input);
    // A client may make its text input after its window already has keyboard
    // focus: no focus change will come to tell it that it may enable text
    // input, so say so now.
    let focused = (*(*all).seat).keyboard_state.focused_surface;
    if !focused.is_null() && same_client((*text_input).resource, (*focused).resource) {
        wlr::wlr_text_input_v3_send_enter(text_input, focused);
    }
}

unsafe extern "C" fn handle_enable_disable(userdata: *mut c_void, _data: *mut c_void) {
    update((*(userdata as *mut TextInput)).all);
}

unsafe extern "C" fn handle_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let input = userdata as *mut TextInput;
    let all = (*input).all;
    wl::remove((*input).enable);
    wl::remove((*input).disable);
    (*all).inputs.retain(|&item| item != input);
    drop(Box::from_raw(input));
    update(all);
}

unsafe extern "C" fn handle_focus_change(userdata: *mut c_void, data: *mut c_void) {
    let all = userdata as *mut TextInputs;
    let event = &*(data as *mut wlr::wlr_seat_keyboard_focus_change_event);
    for &input in &(*all).inputs {
        let text_input = (*input).text_input;
        if !(*text_input).focused_surface.is_null() {
            wlr::wlr_text_input_v3_send_leave(text_input);
        }
        let new = event.new_surface;
        if !new.is_null() && same_client((*text_input).resource, (*new).resource) {
            wlr::wlr_text_input_v3_send_enter(text_input, new);
        }
    }
    update(all);
}
