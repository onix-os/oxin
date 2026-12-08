//! What a program that drives this session from outside needs: a remote-desktop
//! server (wayvnc, 0xin-rdp), a clipboard manager, wl-clipboard. All standard
//! protocols that wlroots implements in full; 0xin only creates the globals and
//! plugs a virtual pointer into the cursor.
//!
//!  - wlr-virtual-pointer-unstable-v1: the remote user's mouse. Its events go
//!    through the same wlr_cursor as a real mouse, so focus, grabs and gestures
//!    behave the same.
//!  - wlr-data-control-unstable-v1 and ext-data-control-v1: read and set the
//!    clipboard without having keyboard focus (a server syncing it with the
//!    remote side; wl-copy, which otherwise waits for focus).
//!  - ext-image-copy-capture-v1 with the output capture source: the modern
//!    screen-capture protocol, next to wlr-screencopy (created in main.rs).
//!
//! The virtual keyboard is set up with the other keyboards (keyboard_seat.c).

use crate::{wl, wlr};
use std::ffi::CStr;
use std::os::raw::c_void;

pub(crate) unsafe fn setup(display: *mut wlr::wl_display, cursor: *mut wlr::wlr_cursor) {
    let pointers = wlr::wlr_virtual_pointer_manager_v1_create(display);
    assert!(
        !pointers.is_null(),
        "failed to create virtual-pointer manager"
    );
    wl::listen(
        &mut (*pointers).events.new_virtual_pointer,
        handle_new_virtual_pointer,
        cursor as *mut c_void,
    );
    wlr::wlr_data_control_manager_v1_create(display);
    wlr::wlr_ext_data_control_manager_v1_create(display, 1);
    wlr::wlr_ext_image_copy_capture_manager_v1_create(display, 1);
    wlr::wlr_ext_output_image_capture_source_manager_v1_create(display, 1);
}

unsafe extern "C" fn handle_new_virtual_pointer(userdata: *mut c_void, data: *mut c_void) {
    let cursor = userdata as *mut wlr::wlr_cursor;
    let event = &*(data as *mut wlr::wlr_virtual_pointer_v1_new_pointer_event);
    let device = &mut (*event.new_pointer).pointer.base as *mut wlr::wlr_input_device;
    // wlr_cursor drops the device by itself when the client destroys it.
    wlr::wlr_cursor_attach_input_device(cursor, device);
    // A client that names an output sends absolute motion relative to that
    // output rather than to the whole layout.
    let output = event.suggested_output;
    if output.is_null() {
        eprintln!("0xin: virtual pointer attached");
    } else {
        wlr::wlr_cursor_map_input_to_output(cursor, device, output);
        let name = CStr::from_ptr((*output).name).to_string_lossy();
        eprintln!("0xin: virtual pointer attached, mapped to {name}");
    }
}
