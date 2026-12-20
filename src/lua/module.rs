//! The `oxin` table a config assigns settings onto.
//!
//! Settings are *assigned*, not collected into a table the host merges:
//! `oxin.gap = 4`, not `oxin.setup { gap = 4 }`. A setting the config never
//! mentions is left alone, which is what keeps `OXIN_MOD` and the built-in
//! defaults working.
//!
//! The usual cost of that style is that settings share a namespace with the
//! API, so a typo (`oxin.gpa = 4`) is silently ignored — the host cannot tell
//! it from the user stashing a helper on the module. 0xin owns the whole
//! namespace, so it does not have to accept that: every write goes through
//! `__newindex`, which raises on a name it does not know. Helpers go in
//! `local`s, where they belong.
//!
//! `set_intercept_all_writes` is what makes that work for *re*-assignment too;
//! stock Lua fires `__newindex` only for absent keys, so the second
//! `oxin.gap = ...` would slip past the guard.

use luna::{Callback, CallbackReturn, Context, Error, Execution, IntoValue, Table, Value};

use crate::config::names::{mod_name, parse_mods};
use crate::config::{
    AnimStyle, Animations, Config, Direction, MonitorLayout, TileDrag, Touchpad, DRAWN_STYLES,
    MOD_LOGO,
};

use super::host::with_setting_target;

/// Every setting name the config may assign, in the order they appear in the
/// docs. Used for the guard's "did you mean" and to seed the table.
const SETTINGS: &[&str] = &[
    "modifier",
    "gap",
    "first_split",
    "monitor_layout",
    "background",
    "wallpaper",
    "window_opacity",
    "corner_radius",
    "border_width",
    "border_color_focused",
    "border_color_unfocused",
    "float_size",
    "focus_follows_mouse",
    "cursor_follows_focus",
    "xwayland",
    "tile_drag",
    "tile_resize",
    "animations",
    "rain_colors",
    "gesture_handle",
    "keyboard",
    "cursor",
    "touchpad",
    "shortcuts_inhibit",
    "virtual_keyboard_binds",
];

/// Build the `oxin` module table, seeded from `defaults` so a config can read
/// a setting it has not written (`oxin.gap` before any assignment).
pub(crate) fn build<'gc>(ctx: Context<'gc>, defaults: &Config) -> Result<Table<'gc>, Error<'gc>> {
    let oxin = Table::new(&ctx);

    seed(ctx, oxin, defaults)?;
    oxin.set_raw(
        &ctx,
        "action".into_value(ctx),
        super::action::build(ctx)?.into_value(ctx),
    )?;
    super::registrars::install(ctx, oxin)?;
    oxin.set_raw(
        &ctx,
        "on".into_value(ctx),
        super::events::build(ctx)?.into_value(ctx),
    )?;
    super::api::install(ctx, oxin)?;

    let meta = Table::new(&ctx);
    meta.set_field(
        ctx,
        "__newindex",
        Callback::from_fn(&ctx, |ctx, exec, mut stack| {
            let at = position(&exec);
            let (table, key, value): (Table, Value, Value) = stack.consume(ctx)?;
            let name = match key {
                Value::String(s) => String::from_utf8_lossy(s.as_bytes()).into_owned(),
                other => {
                    return Err(err(
                        ctx,
                        &at,
                        format!(
                            "oxin only has named settings, so it cannot be indexed by a {}",
                            other.type_name()
                        ),
                    ))
                }
            };

            // Apply first: if the value is wrong the table keeps the old one,
            // so a failed assignment leaves nothing half-set behind.
            match with_setting_target(|cfg, mod_used| apply(ctx, cfg, mod_used, &name, value)) {
                Ok(Ok(())) => {}
                Ok(Err(message)) => return Err(err(ctx, &at, message)),
                Err(park) => return Err(err(ctx, &at, park.message().to_owned())),
            }

            table.set_raw(&ctx, key, value)?;
            Ok(CallbackReturn::Return)
        }),
    );
    oxin.set_metatable(ctx, Some(meta));
    // Without this, `__newindex` fires only for keys the table does not have —
    // and every setting is seeded, so the guard would never run at all.
    oxin.set_intercept_all_writes(&ctx, true);

    Ok(oxin)
}

/// Populate the table with the current values, so reads work before writes.
fn seed<'gc>(ctx: Context<'gc>, oxin: Table<'gc>, cfg: &Config) -> Result<(), Error<'gc>> {
    oxin.set_raw(
        &ctx,
        "modifier".into_value(ctx),
        modifier_name(cfg.modifier).into_value(ctx),
    )?;
    oxin.set_raw(
        &ctx,
        "gap".into_value(ctx),
        i64::from(cfg.gap).into_value(ctx),
    )?;
    oxin.set_raw(
        &ctx,
        "first_split".into_value(ctx),
        if cfg.first_split_vertical {
            "vertical"
        } else {
            "horizontal"
        }
        .into_value(ctx),
    )?;
    oxin.set_raw(
        &ctx,
        "monitor_layout".into_value(ctx),
        cfg.monitor_layout.name().into_value(ctx),
    )?;
    let bg = Table::new(&ctx);
    bg.set(ctx, 1, f64::from(cfg.background.0))?;
    bg.set(ctx, 2, f64::from(cfg.background.1))?;
    bg.set(ctx, 3, f64::from(cfg.background.2))?;
    oxin.set_raw(&ctx, "background".into_value(ctx), bg.into_value(ctx))?;
    oxin.set_raw(
        &ctx,
        "wallpaper".into_value(ctx),
        match &cfg.wallpaper {
            Some(p) => p.as_str().into_value(ctx),
            None => Value::Nil,
        },
    )?;
    oxin.set_raw(
        &ctx,
        "window_opacity".into_value(ctx),
        f64::from(cfg.window_opacity).into_value(ctx),
    )?;
    oxin.set_raw(
        &ctx,
        "corner_radius".into_value(ctx),
        i64::from(cfg.corner_radius).into_value(ctx),
    )?;
    oxin.set_raw(
        &ctx,
        "border_width".into_value(ctx),
        i64::from(cfg.border_width).into_value(ctx),
    )?;
    for (name, (r, g, b)) in [
        ("border_color_focused", cfg.border_color_focused),
        ("border_color_unfocused", cfg.border_color_unfocused),
    ] {
        let color = Table::new(&ctx);
        color.set(ctx, 1, f64::from(r))?;
        color.set(ctx, 2, f64::from(g))?;
        color.set(ctx, 3, f64::from(b))?;
        oxin.set_raw(&ctx, name.into_value(ctx), color.into_value(ctx))?;
    }
    let fs = Table::new(&ctx);
    fs.set(ctx, 1, i64::from(cfg.float_size.0))?;
    fs.set(ctx, 2, i64::from(cfg.float_size.1))?;
    oxin.set_raw(&ctx, "float_size".into_value(ctx), fs.into_value(ctx))?;
    oxin.set_raw(
        &ctx,
        "gesture_handle".into_value(ctx),
        if cfg.gesture_handle_visible {
            "visible"
        } else {
            "hidden"
        }
        .into_value(ctx),
    )?;
    let kb = Table::new(&ctx);
    if let Some(s) = &cfg.virtual_keyboard_show {
        kb.set(ctx, "show", s.as_str())?;
    }
    if let Some(h) = &cfg.virtual_keyboard_hide {
        kb.set(ctx, "hide", h.as_str())?;
    }
    kb.set(ctx, "height", i64::from(cfg.virtual_keyboard_height))?;
    oxin.set_raw(&ctx, "keyboard".into_value(ctx), kb.into_value(ctx))?;
    let cursor = Table::new(&ctx);
    if let Some(theme) = &cfg.cursor_theme {
        cursor.set(ctx, "theme", theme.as_str())?;
    }
    if let Some(size) = cfg.cursor_size {
        cursor.set(ctx, "size", i64::from(size))?;
    }
    if cfg.cursor_hide_after > 0 {
        cursor.set(ctx, "hide_after", i64::from(cfg.cursor_hide_after))?;
    }
    oxin.set_raw(&ctx, "cursor".into_value(ctx), cursor.into_value(ctx))?;
    // Only what the config set: the rest is each touchpad's own default.
    let tp = &cfg.touchpad;
    let touchpad = Table::new(&ctx);
    for (name, on) in [
        ("tap", tp.tap),
        ("drag", tp.drag),
        ("drag_lock", tp.drag_lock),
        ("disable_while_typing", tp.disable_while_typing),
        (
            "disable_while_trackpointing",
            tp.disable_while_trackpointing,
        ),
        ("natural_scroll", tp.natural_scroll),
        ("middle_emulation", tp.middle_emulation),
        ("left_handed", tp.left_handed),
    ] {
        if let Some(on) = on {
            touchpad.set(ctx, name, on)?;
        }
    }
    for (name, choice) in [
        ("tap_button_map", tp.tap_button_map),
        ("scroll_method", tp.scroll_method),
        ("click_method", tp.click_method),
        ("accel_profile", tp.accel_profile),
    ] {
        if let Some(choice) = choice {
            touchpad.set(ctx, name, choice)?;
        }
    }
    for (name, n) in [("speed", tp.speed), ("scroll_factor", tp.scroll_factor)] {
        if let Some(n) = n {
            touchpad.set(ctx, name, n)?;
        }
    }
    oxin.set_raw(&ctx, "touchpad".into_value(ctx), touchpad.into_value(ctx))?;
    for (name, on) in [
        ("shortcuts_inhibit", cfg.shortcuts_inhibit),
        ("virtual_keyboard_binds", cfg.virtual_keyboard_binds),
        ("focus_follows_mouse", cfg.focus_follows_mouse),
        ("cursor_follows_focus", cfg.cursor_follows_focus),
        ("xwayland", cfg.xwayland),
        ("tile_resize", cfg.tile_resize),
    ] {
        oxin.set_raw(&ctx, name.into_value(ctx), on.into_value(ctx))?;
    }
    let sides = Table::new(&ctx);
    for (i, &side) in cfg.tile_drag.sides.iter().enumerate() {
        sides.set(ctx, i as i64 + 1, side_name(side))?;
    }
    let tile_drag = Table::new(&ctx);
    tile_drag.set(ctx, "sides", sides.into_value(ctx))?;
    tile_drag.set(ctx, "replace", cfg.tile_drag.replace)?;
    oxin.set_raw(&ctx, "tile_drag".into_value(ctx), tile_drag.into_value(ctx))?;
    let animations = Table::new(&ctx);
    for (kind, ms) in animation_kinds(&cfg.animations) {
        animations.set(ctx, kind, i64::from(ms))?;
    }
    animations.set(ctx, "style", cfg.animations.style.as_name())?;
    oxin.set_raw(
        &ctx,
        "animations".into_value(ctx),
        animations.into_value(ctx),
    )?;
    Ok(())
}

/// `oxin.animations`' members, by name.
fn animation_kinds(a: &Animations) -> [(&'static str, u32); 4] {
    [
        ("layout", a.layout),
        ("open", a.open),
        ("close", a.close),
        ("workspace", a.workspace),
    ]
}

/// Write one setting into the staged config, or say why it could not be.
///
/// The error strings are the ones a config author reads, so they name the
/// setting and what it wanted rather than quoting a Rust type.
fn apply<'gc>(
    ctx: Context<'gc>,
    cfg: &mut Config,
    mod_already_used: bool,
    name: &str,
    value: Value<'gc>,
) -> Result<(), String> {
    match name {
        "modifier" => {
            let s = want_string(name, value)?;
            let m = parse_mods(&s, MOD_LOGO)
                .ok_or_else(|| format!("oxin.modifier: unknown modifier {s:?}"))?;
            if m != cfg.modifier && mod_already_used {
                return Err(
                    "oxin.modifier must be set before any binding that uses MOD — \
                     those chords resolve MOD as they are written, so moving it \
                     afterwards would leave them on the old modifier"
                        .into(),
                );
            }
            cfg.modifier = m;
        }
        "gap" => {
            let g = want_integer(name, value)?;
            if g < 0 {
                return Err("oxin.gap: must not be negative".into());
            }
            cfg.gap = clamp_i32(g);
        }
        "first_split" => {
            cfg.first_split_vertical = match want_string(name, value)?.as_str() {
                "vertical" => true,
                "horizontal" => false,
                other => {
                    return Err(format!(
                        "oxin.first_split: expected \"vertical\" or \"horizontal\", got {other:?}"
                    ))
                }
            };
        }
        "monitor_layout" => {
            let s = want_string(name, value)?;
            cfg.monitor_layout = MonitorLayout::from_name(&s).ok_or_else(|| {
                format!("oxin.monitor_layout: expected \"right\" or \"above\", got {s:?}")
            })?;
        }
        "background" => {
            let rgb = want_number_triple(ctx, name, value)?;
            cfg.background = rgb;
        }
        "wallpaper" => {
            cfg.wallpaper = match value {
                Value::Nil => None,
                other => Some(want_string(name, other)?),
            };
        }
        "window_opacity" => {
            let o = want_number(name, value)?;
            if !(0.0..=1.0).contains(&o) {
                return Err("oxin.window_opacity: must be between 0.0 and 1.0".into());
            }
            cfg.window_opacity = o as f32;
        }
        "corner_radius" => {
            let r = want_integer(name, value)?;
            if !(0..=200).contains(&r) {
                return Err("oxin.corner_radius: must be between 0 and 200".into());
            }
            cfg.corner_radius = clamp_i32(r);
        }
        "border_width" => {
            let w = want_integer(name, value)?;
            if !(0..=50).contains(&w) {
                return Err("oxin.border_width: must be between 0 and 50".into());
            }
            cfg.border_width = clamp_i32(w);
        }
        "border_color_focused" => {
            cfg.border_color_focused = want_number_triple(ctx, name, value)?;
        }
        "border_color_unfocused" => {
            cfg.border_color_unfocused = want_number_triple(ctx, name, value)?;
        }
        "float_size" => {
            let (w, h) = want_integer_pair(ctx, name, value)?;
            if !(1..=100).contains(&w) || !(1..=100).contains(&h) {
                return Err(
                    "oxin.float_size: both values are percentages, between 1 and 100".into(),
                );
            }
            cfg.float_size = (clamp_i32(w), clamp_i32(h));
        }
        "gesture_handle" => {
            cfg.gesture_handle_visible = match want_string(name, value)?.as_str() {
                "visible" => true,
                "hidden" => false,
                other => {
                    return Err(format!(
                        "oxin.gesture_handle: expected \"visible\" or \"hidden\", got {other:?}"
                    ))
                }
            };
        }
        "keyboard" => {
            let t = want_table(name, value)?;
            // A partial table is fine — an unmentioned member keeps its value,
            // the same rule the top-level settings follow.
            for (k, v) in t.iter(ctx) {
                let k = want_string("keyboard", k)?;
                match k.as_str() {
                    "show" => cfg.virtual_keyboard_show = Some(want_string("keyboard.show", v)?),
                    "hide" => cfg.virtual_keyboard_hide = Some(want_string("keyboard.hide", v)?),
                    "height" => {
                        let h = want_integer("keyboard.height", v)?;
                        if !(80..=1000).contains(&h) {
                            return Err("oxin.keyboard.height: must be between 80 and 1000".into());
                        }
                        cfg.virtual_keyboard_height = clamp_i32(h);
                    }
                    other => {
                        return Err(format!(
                            "oxin.keyboard has no {other:?}; it takes show, hide and height"
                        ))
                    }
                }
            }
        }
        "cursor" => {
            let t = want_table(name, value)?;
            // A partial table is fine, as for oxin.keyboard.
            for (k, v) in t.iter(ctx) {
                let k = want_string("cursor", k)?;
                match k.as_str() {
                    "theme" => {
                        let theme = want_string("cursor.theme", v)?;
                        if theme.is_empty() {
                            return Err("oxin.cursor.theme: give a theme's name".into());
                        }
                        cfg.cursor_theme = Some(theme);
                    }
                    "size" => {
                        let size = want_integer("cursor.size", v)?;
                        if !(8..=256).contains(&size) {
                            return Err("oxin.cursor.size: must be between 8 and 256".into());
                        }
                        cfg.cursor_size = Some(size as u32);
                    }
                    "hide_after" => {
                        let ms = want_integer("cursor.hide_after", v)?;
                        if !(0..=86_400_000).contains(&ms) {
                            return Err("oxin.cursor.hide_after: milliseconds, 0 for never \
                                        (at most a day)"
                                .into());
                        }
                        cfg.cursor_hide_after = ms as u32;
                    }
                    other => {
                        return Err(format!(
                            "oxin.cursor has no {other:?}; it takes theme, size and hide_after"
                        ))
                    }
                }
            }
        }
        "touchpad" => {
            let t = want_table(name, value)?;
            // A partial table is fine, as for oxin.keyboard.
            let tp = &mut cfg.touchpad;
            for (k, v) in t.iter(ctx) {
                let k = want_string("touchpad", k)?;
                let key = format!("touchpad.{k}");
                let on = || want_boolean(&key, v).map(Some);
                let choice = |from| want_choice(&key, v, from).map(Some);
                match k.as_str() {
                    "tap" => tp.tap = on()?,
                    "tap_button_map" => tp.tap_button_map = choice(Touchpad::TAP_BUTTON_MAPS)?,
                    "drag" => tp.drag = on()?,
                    "drag_lock" => tp.drag_lock = on()?,
                    "disable_while_typing" => tp.disable_while_typing = on()?,
                    "disable_while_trackpointing" => tp.disable_while_trackpointing = on()?,
                    "natural_scroll" => tp.natural_scroll = on()?,
                    "scroll_method" => tp.scroll_method = choice(Touchpad::SCROLL_METHODS)?,
                    "scroll_factor" => {
                        let f = want_number(&key, v)?;
                        if !(f > 0.0 && f <= 10.0) {
                            return Err(
                                "oxin.touchpad.scroll_factor: must be above 0 and at most 10"
                                    .into(),
                            );
                        }
                        tp.scroll_factor = Some(f);
                    }
                    "click_method" => tp.click_method = choice(Touchpad::CLICK_METHODS)?,
                    "middle_emulation" => tp.middle_emulation = on()?,
                    "speed" => {
                        let s = want_number(&key, v)?;
                        if !(-1.0..=1.0).contains(&s) {
                            return Err("oxin.touchpad.speed: must be between -1.0 (slowest) \
                                        and 1.0 (fastest)"
                                .into());
                        }
                        tp.speed = Some(s);
                    }
                    "accel_profile" => tp.accel_profile = choice(Touchpad::ACCEL_PROFILES)?,
                    "left_handed" => tp.left_handed = on()?,
                    other => {
                        return Err(format!(
                            "oxin.touchpad has no {other:?}; it takes tap, tap_button_map, \
                             drag, drag_lock, disable_while_typing, \
                             disable_while_trackpointing, natural_scroll, scroll_method, \
                             scroll_factor, click_method, middle_emulation, speed, \
                             accel_profile and left_handed"
                        ))
                    }
                }
            }
        }
        "shortcuts_inhibit" => cfg.shortcuts_inhibit = want_boolean(name, value)?,
        "virtual_keyboard_binds" => cfg.virtual_keyboard_binds = want_boolean(name, value)?,
        "focus_follows_mouse" => cfg.focus_follows_mouse = want_boolean(name, value)?,
        "cursor_follows_focus" => cfg.cursor_follows_focus = want_boolean(name, value)?,
        "xwayland" => cfg.xwayland = want_boolean(name, value)?,
        "tile_resize" => cfg.tile_resize = want_boolean(name, value)?,
        "tile_drag" => {
            cfg.tile_drag = match value {
                Value::Boolean(on) => TileDrag::all(on),
                Value::Table(t) => {
                    // A partial table is fine, as for oxin.keyboard.
                    let mut tile_drag = cfg.tile_drag.clone();
                    for (k, v) in t.iter(ctx) {
                        match k {
                            Value::String(s) if s.as_bytes() == b"sides" => {
                                tile_drag.sides = want_sides(ctx, v)?;
                            }
                            Value::String(s) if s.as_bytes() == b"replace" => {
                                tile_drag.replace = want_boolean("tile_drag.replace", v)?;
                            }
                            other => {
                                return Err(format!(
                                    "oxin.tile_drag has no {}; it takes sides and replace, \
                                     e.g. {{ sides = {{ \"left\", \"right\" }}, replace = true }}",
                                    match other {
                                        Value::String(s) => {
                                            format!("{:?}", String::from_utf8_lossy(s.as_bytes()))
                                        }
                                        other => other.type_name().to_string(),
                                    }
                                ))
                            }
                        }
                    }
                    tile_drag
                }
                other => {
                    return Err(format!(
                        "oxin.tile_drag: expected a table, true or false, got {}",
                        other.type_name()
                    ))
                }
            };
        }
        "animations" => {
            cfg.animations = match value {
                Value::Boolean(on) => Animations::all(on),
                Value::Table(t) => {
                    // A partial table is fine, as for oxin.keyboard.
                    let mut animations = cfg.animations;
                    for (k, v) in t.iter(ctx) {
                        let k = want_string("animations", k)?;
                        if k == "style" {
                            let s = want_string("animations.style", v)?;
                            animations.style = drawn_style(&s)?;
                            continue;
                        }
                        let slot = match k.as_str() {
                            "layout" => &mut animations.layout,
                            "open" => &mut animations.open,
                            "close" => &mut animations.close,
                            "workspace" => &mut animations.workspace,
                            other => {
                                return Err(format!(
                                    "oxin.animations has no {other:?}; it takes layout, open, \
                                     close and workspace, each in milliseconds, and style"
                                ))
                            }
                        };
                        let ms = want_integer(&format!("animations.{k}"), v)?;
                        if !(0..=i64::from(Animations::MAX_MS)).contains(&ms) {
                            return Err(format!(
                                "oxin.animations.{k}: must be between 0 (off) and {} milliseconds",
                                Animations::MAX_MS
                            ));
                        }
                        *slot = ms as u32;
                    }
                    animations
                }
                other => {
                    return Err(format!(
                        "oxin.animations: expected a table, true or false, got {}",
                        other.type_name()
                    ))
                }
            };
        }
        "rain_colors" => {
            cfg.rain_colors = match value {
                Value::Nil => Vec::new(),
                other => {
                    let t = want_table(name, other)?;
                    let mut colors = Vec::new();
                    for i in 1.. {
                        let v = t.get_value(ctx, i);
                        if v.is_nil() {
                            break;
                        }
                        colors.push(want_number_triple(ctx, name, v)?);
                    }
                    if colors.len() > RAIN_COLORS_MAX {
                        return Err(format!(
                            "oxin.rain_colors: at most {RAIN_COLORS_MAX} colours"
                        ));
                    }
                    colors
                }
            };
        }
        "keys" | "hold" | "gestures" | "monitors" | "scratchpads" | "action" | "on" | "spawn"
        | "workspace" | "workspaces" => {
            return Err(format!(
                "oxin.{name} is a table you index, not a value you assign — \
                 e.g. `oxin.keys[\"MOD+Return\"] = ...`, not `oxin.keys = {{ ... }}`"
            ))
        }
        unknown => return Err(unknown_setting(unknown)),
    }
    Ok(())
}

/// The most colours `oxin.rain_colors` takes.
const RAIN_COLORS_MAX: usize = 8;

/// The message for a name the module does not have. Naming the nearest known
/// setting turns the common case — a typo — into a one-line fix.
/// The style named `s`, if 0xin draws it; otherwise why not. kine knows more
/// styles than 0xin draws so far, and one (`shockwave`) is a pulse rather than
/// a way to open and close.
fn drawn_style(s: &str) -> Result<AnimStyle, String> {
    let list = DRAWN_STYLES
        .map(|d| format!("{:?}", d.as_name()))
        .join(", ");
    match AnimStyle::from_name(s) {
        Some(style) if DRAWN_STYLES.contains(&style) => Ok(style),
        Some(style) if !style.is_transition() => Err(format!(
            "oxin.animations.style: {s:?} is a pulse, not a way for a window to open and \
             close; it takes one of {list}"
        )),
        Some(_) => Err(format!(
            "oxin.animations.style: 0xin doesn't draw {s:?} yet; it takes one of {list}"
        )),
        None => Err(format!(
            "oxin.animations.style: expected one of {list}, got {s:?}"
        )),
    }
}

fn unknown_setting(name: &str) -> String {
    match SETTINGS.iter().copied().min_by_key(|k| distance(k, name)) {
        Some(near) if distance(near, name) <= 3 => {
            format!("oxin has no setting {name:?} — did you mean {near:?}?")
        }
        _ => format!(
            "oxin has no setting {name:?}. Settings are: {}. \
             (Helpers belong in a `local`, not on oxin.)",
            SETTINGS.join(", ")
        ),
    }
}

/// Levenshtein distance, only ever run on a config error path.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, ac) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, bc) in b.iter().enumerate() {
            let cost = usize::from(ac != bc);
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn clamp_i32(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Where in the config the current native call was made from.
///
/// luna positions errors raised *by Lua* ("init.lua:3: boom") but not ones a
/// native callback returns, and a config error with no line number is the one
/// thing a config author most needs. The calling frame knows both, so we
/// prefix it ourselves and the two kinds read alike.
pub(crate) fn position(exec: &Execution<'_, '_>) -> Option<String> {
    let frame = exec.upper_lua_frame()?;

    // `current_line` is attributed to the instruction about to run. luna steps
    // back one when the previous opcode is a Call, which covers a native
    // invoked as a function — but `__newindex` is triggered by a *store*, and
    // by the time we run, the pc has moved on to the next statement. So a
    // failed `oxin.gpa = 4` on line 3 would be reported as line 4. Look up the
    // store itself instead.
    let proto = frame.closure.prototype();
    let line = frame
        .pc
        .checked_sub(1)
        .and_then(|prev| {
            match proto
                .opcode_line_numbers
                .binary_search_by_key(&prev, |(op, _)| *op)
            {
                Ok(i) => Some(proto.opcode_line_numbers[i].1),
                Err(0) => None,
                Err(i) => Some(proto.opcode_line_numbers[i - 1].1),
            }
        })
        .unwrap_or(frame.current_line);

    Some(format!("{}:{}", frame.chunk_name.display_lossy(), line))
}

pub(crate) fn err<'gc>(ctx: Context<'gc>, at: &Option<String>, message: String) -> Error<'gc> {
    let text = match at {
        Some(at) => format!("{at}: {message}"),
        None => message,
    };
    Error::from_value(ctx.intern(text.as_bytes()).into_value(ctx))
}

pub(super) fn want_string(name: &str, value: Value<'_>) -> Result<String, String> {
    match value {
        Value::String(s) => Ok(String::from_utf8_lossy(s.as_bytes()).into_owned()),
        other => Err(format!(
            "oxin.{name}: expected a string, got {}",
            other.type_name()
        )),
    }
}

fn want_integer(name: &str, value: Value<'_>) -> Result<i64, String> {
    value.to_integer().ok_or_else(|| {
        format!(
            "oxin.{name}: expected a whole number, got {}",
            value.type_name()
        )
    })
}

fn want_boolean(name: &str, value: Value<'_>) -> Result<bool, String> {
    match value {
        Value::Boolean(b) => Ok(b),
        other => Err(format!(
            "oxin.{name}: expected true or false, got {}",
            other.type_name()
        )),
    }
}

/// `oxin.tile_drag.sides`: a list of side names, kept in one fixed order so
/// the same sides always compare (and read back) the same.
fn want_sides<'gc>(ctx: Context<'gc>, value: Value<'gc>) -> Result<Vec<Direction>, String> {
    let t = want_table("tile_drag.sides", value)?;
    let mut wanted = Vec::new();
    for (_, v) in t.iter(ctx) {
        let side = match want_string("tile_drag.sides", v)?.as_str() {
            "left" => Direction::Left,
            "right" => Direction::Right,
            "top" => Direction::Up,
            "bottom" => Direction::Down,
            other => {
                return Err(format!(
                    "oxin.tile_drag.sides: {other:?} is not a side; use left, right, top or bottom"
                ))
            }
        };
        wanted.push(side);
    }
    Ok(TileDrag::ALL_SIDES
        .into_iter()
        .filter(|side| wanted.contains(side))
        .collect())
}

fn side_name(side: Direction) -> &'static str {
    match side {
        Direction::Left => "left",
        Direction::Right => "right",
        Direction::Up => "top",
        Direction::Down => "bottom",
    }
}

/// One of `choices`, as the very string from that list.
fn want_choice(
    name: &str,
    value: Value<'_>,
    choices: &[&'static str],
) -> Result<&'static str, String> {
    let s = want_string(name, value)?;
    choices.iter().copied().find(|&c| c == s).ok_or_else(|| {
        let quoted: Vec<String> = choices.iter().map(|c| format!("{c:?}")).collect();
        let (last, rest) = quoted.split_last().expect("choices are never empty");
        format!(
            "oxin.{name}: expected {} or {last}, got {s:?}",
            rest.join(", ")
        )
    })
}

fn want_number(name: &str, value: Value<'_>) -> Result<f64, String> {
    value
        .to_number()
        .ok_or_else(|| format!("oxin.{name}: expected a number, got {}", value.type_name()))
}

pub(super) fn want_table<'gc>(name: &str, value: Value<'gc>) -> Result<Table<'gc>, String> {
    match value {
        Value::Table(t) => Ok(t),
        other => Err(format!(
            "oxin.{name}: expected a table, got {}",
            other.type_name()
        )),
    }
}

fn want_number_triple<'gc>(
    ctx: Context<'gc>,
    name: &str,
    value: Value<'gc>,
) -> Result<(f32, f32, f32), String> {
    let t = want_table(name, value)?;
    let mut out = [0.0f32; 3];
    for (i, slot) in out.iter_mut().enumerate() {
        let v = t.get_value(ctx, i as i64 + 1);
        let n = v.to_number().ok_or_else(|| {
            format!("oxin.{name}: expected three numbers, e.g. {{ 0.0, 0.6, 0.6 }}")
        })?;
        *slot = n as f32;
    }
    Ok((out[0], out[1], out[2]))
}

pub(super) fn want_integer_pair<'gc>(
    ctx: Context<'gc>,
    name: &str,
    value: Value<'gc>,
) -> Result<(i64, i64), String> {
    let t = want_table(name, value)?;
    let w = t
        .get_value(ctx, 1)
        .to_integer()
        .ok_or_else(|| format!("oxin.{name}: expected two whole numbers, e.g. {{ 60, 60 }}"))?;
    let h = t
        .get_value(ctx, 2)
        .to_integer()
        .ok_or_else(|| format!("oxin.{name}: expected two whole numbers, e.g. {{ 60, 60 }}"))?;
    Ok((w, h))
}

/// The name we round-trip a modifier back to, so `oxin.modifier` reads the way
/// it was written.
fn modifier_name(m: u32) -> &'static str {
    mod_name(m)
}
