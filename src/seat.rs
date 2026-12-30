//! The seat: the clipboard, the keyboards, and which surface has the
//! keyboard. Pointer and touch input are in `cursor`, `touchpad` and `touch`.

use crate::keybindings::handle_keybinding;
use crate::state::Server;
use crate::{wl, wlr};
use std::os::raw::c_void;
use std::ptr;

/// The wl_seat global, offering keyboard and pointer (touch is added when a
/// touchscreen appears).
pub(crate) unsafe fn create(display: *mut wlr::wl_display) -> *mut wlr::wlr_seat {
    let seat = wlr::wlr_seat_create(display, c"seat0".as_ptr());
    assert!(!seat.is_null(), "failed to create the seat");
    wlr::wlr_seat_set_capabilities(
        seat,
        wlr::wl_seat_capability_WL_SEAT_CAPABILITY_KEYBOARD
            | wlr::wl_seat_capability_WL_SEAT_CAPABILITY_POINTER,
    );
    // A client asks to set the clipboard or primary selection; nothing holds
    // it until the compositor confirms. Without these every copy is accepted
    // and goes nowhere.
    let ud = seat as *mut c_void;
    wl::listen(
        &mut (*seat).events.request_set_selection,
        handle_set_selection,
        ud,
    );
    wl::listen(
        &mut (*seat).events.request_set_primary_selection,
        handle_set_primary_selection,
        ud,
    );
    seat
}

unsafe extern "C" fn handle_set_selection(userdata: *mut c_void, data: *mut c_void) {
    let event = &*(data as *mut wlr::wlr_seat_request_set_selection_event);
    wlr::wlr_seat_set_selection(userdata as *mut wlr::wlr_seat, event.source, event.serial);
}

unsafe extern "C" fn handle_set_primary_selection(userdata: *mut c_void, data: *mut c_void) {
    let event = &*(data as *mut wlr::wlr_seat_request_set_primary_selection_event);
    wlr::wlr_seat_set_primary_selection(userdata as *mut wlr::wlr_seat, event.source, event.serial);
}

/// Give `surface` keyboard focus, telling it which keys and modifiers are
/// already held (so a Shift held while focus moves still counts). Works with
/// no keyboard at all too, so a click can always move focus.
///
/// Even during a drag (`dnd`). wlroots' drag holds the keyboard and would
/// drop the change, leaving focus where the drag began: a workspace
/// switched to on the way, or a launcher opened, would never get the keys
/// once it is over. So then focus moves past the drag; keys still go
/// nowhere until it ends.
pub(crate) unsafe fn keyboard_enter(seat: *mut wlr::wlr_seat, surface: *mut wlr::wlr_surface) {
    let enter = if (*seat).drag.is_null() {
        wlr::wlr_seat_keyboard_notify_enter
    } else {
        wlr::wlr_seat_keyboard_enter
    };
    let keyboard = wlr::wlr_seat_get_keyboard(seat);
    if keyboard.is_null() {
        enter(seat, surface, ptr::null(), 0, ptr::null());
    } else {
        enter(
            seat,
            surface,
            (*keyboard).keycodes.as_ptr(),
            (*keyboard).num_keycodes,
            &(*keyboard).modifiers,
        );
    }
}

/// End whatever grab an app has on the seat: an open menu's, which wlroots
/// starts by itself and which keeps the keyboard and pointer from every
/// other app until a click outside it. The menu is told it is dismissed.
/// A drag ends through `dnd::cancel`, which goes first.
pub(crate) unsafe fn end_grabs(seat: *mut wlr::wlr_seat) {
    wlr::wlr_seat_keyboard_end_grab(seat);
    wlr::wlr_seat_pointer_end_grab(seat);
    wlr::wlr_seat_touch_end_grab(seat);
}

/// Give a window keyboard focus.
pub(crate) unsafe fn focus_toplevel(seat: *mut wlr::wlr_seat, tl: *mut crate::state::Toplevel) {
    keyboard_enter(seat, crate::window::surface(tl));
}

/// One keyboard, hardware or virtual. Its listeners go when the device does
/// (unplugged, or paused on a VT switch): wlroots asserts a keyboard's
/// signals have no listeners left when it is destroyed.
struct Keyboard {
    server: *mut Server,
    keyboard: *mut wlr::wlr_keyboard,
    is_virtual: bool,
    key: *mut wl::Listener,
    modifiers: *mut wl::Listener,
}

/// Start using a keyboard: the default (us) keymap, repeat, and its keys
/// offered to the bindings before the focused client.
pub(crate) unsafe fn add_keyboard(
    server: *mut Server,
    device: *mut wlr::wlr_input_device,
    is_virtual: bool,
) {
    let keyboard = wlr::wlr_keyboard_from_input_device(device);
    let context = wlr::xkb_context_new(wlr::xkb_context_flags_XKB_CONTEXT_NO_FLAGS);
    let keymap = wlr::xkb_keymap_new_from_names(
        context,
        ptr::null(),
        wlr::xkb_keymap_compile_flags_XKB_KEYMAP_COMPILE_NO_FLAGS,
    );
    wlr::wlr_keyboard_set_keymap(keyboard, keymap);
    wlr::xkb_keymap_unref(keymap);
    wlr::xkb_context_unref(context);
    wlr::wlr_keyboard_set_repeat_info(keyboard, 25, 600);

    let kb = Box::into_raw(Box::new(Keyboard {
        server,
        keyboard,
        is_virtual,
        key: ptr::null_mut(),
        modifiers: ptr::null_mut(),
    }));
    let ud = kb as *mut c_void;
    (*kb).key = wl::listen(&mut (*keyboard).events.key, handle_key, ud);
    (*kb).modifiers = wl::listen(&mut (*keyboard).events.modifiers, handle_modifiers, ud);
    wl::listen_once(&mut (*device).events.destroy, handle_keyboard_destroy, ud);
    wlr::wlr_seat_set_keyboard((*server).seat, keyboard);
    eprintln!("0xin: keyboard attached");
}

unsafe extern "C" fn handle_key(userdata: *mut c_void, data: *mut c_void) {
    let kb = &*(userdata as *mut Keyboard);
    let event = &*(data as *mut wlr::wlr_keyboard_key_event);
    let (_held, server) = Server::enter(kb.server);
    let seat = server.seat;
    // Bindings get it first (releases too: they end long presses). Matched
    // on the layout's level-0 keysym, so Mod+Shift+1 reads as '1' plus Shift,
    // not '!'. wlroots keycodes are xkb's minus 8.
    let keycode = event.keycode + 8;
    let layout = wlr::xkb_state_key_get_layout((*kb.keyboard).xkb_state, keycode);
    let mut syms: *const wlr::xkb_keysym_t = ptr::null();
    let count =
        wlr::xkb_keymap_key_get_syms_by_level((*kb.keyboard).keymap, keycode, layout, 0, &mut syms);
    let modifiers = wlr::wlr_keyboard_get_modifiers(kb.keyboard);
    let pressed = event.state == wlr::wl_keyboard_key_state_WL_KEYBOARD_KEY_STATE_PRESSED;
    let mut handled = false;
    for i in 0..count.max(0) as usize {
        if handle_keybinding(server, *syms.add(i), modifiers, pressed, kb.is_virtual) {
            handled = true;
        }
    }
    // Everything else goes to the focused client.
    if !handled {
        wlr::wlr_seat_set_keyboard(seat, kb.keyboard);
        wlr::wlr_seat_keyboard_notify_key(seat, event.time_msec, event.keycode, event.state);
    }
}

unsafe extern "C" fn handle_modifiers(userdata: *mut c_void, _data: *mut c_void) {
    let kb = &*(userdata as *mut Keyboard);
    let seat = Server::with(kb.server, |server| server.seat);
    wlr::wlr_seat_set_keyboard(seat, kb.keyboard);
    wlr::wlr_seat_keyboard_notify_modifiers(seat, &(*kb.keyboard).modifiers);
}

unsafe extern "C" fn handle_keyboard_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let kb = Box::from_raw(userdata as *mut Keyboard);
    let seat = Server::with(kb.server, |server| server.seat);
    if wlr::wlr_seat_get_keyboard(seat) == kb.keyboard {
        wlr::wlr_seat_set_keyboard(seat, ptr::null_mut());
    }
    wl::remove(kb.key);
    wl::remove(kb.modifiers);
    eprintln!("0xin: keyboard removed");
}

/// virtual-keyboard-unstable-v1: on-screen keyboards and remote-desktop
/// servers make keyboards for this seat. Their keys are offered to the
/// bindings flagged as virtual: an on-screen keyboard types, it doesn't drive
/// the compositor, unless `oxin.virtual_keyboard_binds` says otherwise.
pub(crate) unsafe fn setup_virtual_keyboards(display: *mut wlr::wl_display, server: *mut Server) {
    let manager = wlr::wlr_virtual_keyboard_manager_v1_create(display);
    assert!(
        !manager.is_null(),
        "failed to create virtual-keyboard manager"
    );
    wl::listen(
        &mut (*manager).events.new_virtual_keyboard,
        handle_new_virtual_keyboard,
        server as *mut c_void,
    );
}

unsafe extern "C" fn handle_new_virtual_keyboard(userdata: *mut c_void, data: *mut c_void) {
    let virtual_keyboard = data as *mut wlr::wlr_virtual_keyboard_v1;
    add_keyboard(
        userdata as *mut Server,
        &mut (*virtual_keyboard).keyboard.base,
        true,
    );
    eprintln!("0xin: virtual keyboard attached");
}
