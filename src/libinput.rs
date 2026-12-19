//! What 0xin sets on libinput's devices: how touchpads tap, scroll, click
//! and move (`oxin.touchpad`), when one is plugged in and again on a
//! reload (`cursor::set_touchpad`). A setting left unset is the touchpad's
//! own default, which libinput picks for it, so taking a line out of the
//! config puts that back. Only libinput's devices have any of this: a
//! nested 0xin's pointer is its host's.

use crate::config::Touchpad;
use crate::wlr;
use std::ffi::CStr;
use std::ptr;

/// The libinput device behind `device`, if it is a touchpad: one that can
/// be tapped, libinput's own test (as sway's). Null for anything else.
pub(crate) unsafe fn touchpad(device: *mut wlr::wlr_input_device) -> *mut wlr::libinput_device {
    if !wlr::wlr_input_device_is_libinput(device) {
        return ptr::null_mut();
    }
    let dev = wlr::wlr_libinput_get_device_handle(device);
    if dev.is_null() || wlr::libinput_device_config_tap_get_finger_count(dev) == 0 {
        return ptr::null_mut();
    }
    dev
}

/// The device's name, for the log.
pub(crate) unsafe fn name(device: *mut wlr::wlr_input_device) -> String {
    let name = (*device).name;
    if name.is_null() {
        return "?".into();
    }
    CStr::from_ptr(name).to_string_lossy().into_owned()
}

/// Give touchpad `dev` (`device`'s) `settings`, each unset one its own
/// default. One it can't take (edge scrolling on a pad without edges) is
/// said in the log and left as it was.
pub(crate) unsafe fn apply(
    device: *mut wlr::wlr_input_device,
    dev: *mut wlr::libinput_device,
    settings: &Touchpad,
) {
    use wlr::*;
    let s = settings;
    let mut refused = Vec::new();
    let mut check = |setting: &'static str, asked: bool, status: libinput_config_status| {
        if asked && status != libinput_config_status_LIBINPUT_CONFIG_STATUS_SUCCESS {
            refused.push(setting);
        }
    };
    // libinput's on/off settings are 1 and 0 in their own enums.
    let flag = |on: Option<bool>, default: u32| on.map_or(default, u32::from);

    check(
        "tap",
        s.tap.is_some(),
        libinput_device_config_tap_set_enabled(
            dev,
            flag(s.tap, libinput_device_config_tap_get_default_enabled(dev)),
        ),
    );
    let map = match s.tap_button_map {
        Some("lmr") => libinput_config_tap_button_map_LIBINPUT_CONFIG_TAP_MAP_LMR,
        Some(_) => libinput_config_tap_button_map_LIBINPUT_CONFIG_TAP_MAP_LRM,
        None => libinput_device_config_tap_get_default_button_map(dev),
    };
    check(
        "tap_button_map",
        s.tap_button_map.is_some(),
        libinput_device_config_tap_set_button_map(dev, map),
    );
    check(
        "drag",
        s.drag.is_some(),
        libinput_device_config_tap_set_drag_enabled(
            dev,
            flag(
                s.drag,
                libinput_device_config_tap_get_default_drag_enabled(dev),
            ),
        ),
    );
    // On is the timeout kind, 1 in every libinput (newer ones also have a
    // sticky kind).
    check(
        "drag_lock",
        s.drag_lock.is_some(),
        libinput_device_config_tap_set_drag_lock_enabled(
            dev,
            flag(
                s.drag_lock,
                libinput_device_config_tap_get_default_drag_lock_enabled(dev),
            ),
        ),
    );
    check(
        "disable_while_typing",
        s.disable_while_typing.is_some(),
        libinput_device_config_dwt_set_enabled(
            dev,
            flag(
                s.disable_while_typing,
                libinput_device_config_dwt_get_default_enabled(dev),
            ),
        ),
    );
    check(
        "disable_while_trackpointing",
        s.disable_while_trackpointing.is_some(),
        libinput_device_config_dwtp_set_enabled(
            dev,
            flag(
                s.disable_while_trackpointing,
                libinput_device_config_dwtp_get_default_enabled(dev),
            ),
        ),
    );
    let natural = match s.natural_scroll {
        Some(on) => i32::from(on),
        None => libinput_device_config_scroll_get_default_natural_scroll_enabled(dev),
    };
    check(
        "natural_scroll",
        s.natural_scroll.is_some(),
        libinput_device_config_scroll_set_natural_scroll_enabled(dev, natural),
    );
    let method = match s.scroll_method {
        Some("two_finger") => libinput_config_scroll_method_LIBINPUT_CONFIG_SCROLL_2FG,
        Some("edge") => libinput_config_scroll_method_LIBINPUT_CONFIG_SCROLL_EDGE,
        Some(_) => libinput_config_scroll_method_LIBINPUT_CONFIG_SCROLL_NO_SCROLL,
        None => libinput_device_config_scroll_get_default_method(dev),
    };
    check(
        "scroll_method",
        s.scroll_method.is_some(),
        libinput_device_config_scroll_set_method(dev, method),
    );
    let click = match s.click_method {
        Some("button_areas") => {
            libinput_config_click_method_LIBINPUT_CONFIG_CLICK_METHOD_BUTTON_AREAS
        }
        Some("clickfinger") => {
            libinput_config_click_method_LIBINPUT_CONFIG_CLICK_METHOD_CLICKFINGER
        }
        Some(_) => libinput_config_click_method_LIBINPUT_CONFIG_CLICK_METHOD_NONE,
        None => libinput_device_config_click_get_default_method(dev),
    };
    check(
        "click_method",
        s.click_method.is_some(),
        libinput_device_config_click_set_method(dev, click),
    );
    check(
        "middle_emulation",
        s.middle_emulation.is_some(),
        libinput_device_config_middle_emulation_set_enabled(
            dev,
            flag(
                s.middle_emulation,
                libinput_device_config_middle_emulation_get_default_enabled(dev),
            ),
        ),
    );
    check(
        "speed",
        s.speed.is_some(),
        libinput_device_config_accel_set_speed(
            dev,
            s.speed
                .unwrap_or_else(|| libinput_device_config_accel_get_default_speed(dev)),
        ),
    );
    let profile = match s.accel_profile {
        Some("flat") => libinput_config_accel_profile_LIBINPUT_CONFIG_ACCEL_PROFILE_FLAT,
        Some(_) => libinput_config_accel_profile_LIBINPUT_CONFIG_ACCEL_PROFILE_ADAPTIVE,
        None => libinput_device_config_accel_get_default_profile(dev),
    };
    check(
        "accel_profile",
        s.accel_profile.is_some(),
        libinput_device_config_accel_set_profile(dev, profile),
    );
    let left = match s.left_handed {
        Some(on) => i32::from(on),
        None => libinput_device_config_left_handed_get_default(dev),
    };
    check(
        "left_handed",
        s.left_handed.is_some(),
        libinput_device_config_left_handed_set(dev, left),
    );
    if !refused.is_empty() {
        eprintln!(
            "0xin: touchpad {}: can't take oxin.touchpad.{}",
            name(device),
            refused.join(", oxin.touchpad.")
        );
    }
}
