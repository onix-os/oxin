//! Phase 0 spike: prove the assumptions the whole Lua design rests on.
//!
//! The load-bearing one is the last test in this file. If a runaway config
//! cannot be stopped, none of the rest of the design is worth building.

use std::time::{Duration, Instant};

use luna::{Callback, CallbackReturn, Closure, Executor, Lua, Table};

use std::path::Path;

use super::drive::{drive, Outcome};
use super::load::start_chunk;
use super::park::{park, with_parked, ParkError};

/// Stand-in for `Server`. The real one needs a live wlroots session, and none
/// of what we are proving here depends on what the host struct actually is.
struct FakeServer {
    gap: i32,
    spawned: Vec<String>,
}

/// Load `source` as a named chunk and hand back a started executor.
fn start(vm: &mut Lua, name: &str, source: &str) -> luna::StashedExecutor {
    vm.try_enter(|ctx| {
        let closure = Closure::load(ctx, Some(name), source.as_bytes())?;
        Ok(ctx.stash(Executor::start(ctx, closure.into(), ())))
    })
    .expect("chunk should compile")
}

// ---------------------------------------------------------------------------
// The assumption everything else rests on
// ---------------------------------------------------------------------------

#[test]
fn a_runaway_loop_is_killed_rather_than_hanging_the_compositor() {
    let mut vm = Lua::core();
    let ex = start(&mut vm, "runaway", "while true do end");

    let began = Instant::now();
    let outcome = drive(&mut vm, &ex, 2_000_000, Duration::from_millis(50));
    let took = began.elapsed();

    assert!(
        matches!(outcome, Outcome::Killed(_)),
        "expected the drive to stop it, got {outcome:?}",
    );
    // The deadline is 50ms; allow generous slack for a loaded CI machine while
    // still failing loudly if we actually hung.
    assert!(
        took < Duration::from_secs(2),
        "runaway loop took {took:?} to stop",
    );
}

#[test]
fn a_killed_executor_can_be_reused_for_the_next_keypress() {
    let mut vm = Lua::core();
    let ex = start(&mut vm, "runaway", "while true do end");
    assert!(matches!(
        drive(&mut vm, &ex, 100_000, Duration::from_millis(50)),
        Outcome::Killed(_)
    ));

    // `stop` reset the executor, so the same one takes the next handler.
    vm.try_enter(|ctx| {
        let closure = Closure::load(ctx, Some("after"), b"return 1 + 1")?;
        ctx.fetch(&ex).restart(ctx, closure.into(), ());
        Ok(())
    })
    .expect("restart after a kill should work");

    assert!(matches!(
        drive(&mut vm, &ex, 1_000_000, Duration::from_secs(1)),
        Outcome::Finished
    ));
    let got: i64 = vm
        .try_enter(|ctx| ctx.fetch(&ex).take_result::<i64>(ctx)?)
        .expect("result");
    assert_eq!(got, 2);
}

#[test]
fn fuel_exhaustion_alone_stops_a_loop_that_beats_the_clock() {
    // A tiny fuel budget with a long deadline: proves the fuel arm works on
    // its own, independent of wall-clock timing.
    let mut vm = Lua::core();
    let ex = start(&mut vm, "runaway", "while true do end");
    let outcome = drive(&mut vm, &ex, 50_000, Duration::from_secs(30));
    match outcome {
        Outcome::Killed(why) => assert_eq!(why, "fuel budget exhausted"),
        other => panic!("expected a fuel kill, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Reaching the host from a callback
// ---------------------------------------------------------------------------

#[test]
fn a_callback_reads_and_mutates_the_parked_host() {
    let mut vm = Lua::core();
    let mut server = FakeServer {
        gap: 4,
        spawned: Vec::new(),
    };

    vm.enter(|ctx| {
        let oxin = Table::new(&ctx);
        oxin.set_field(
            ctx,
            "gap",
            Callback::from_fn(&ctx, |ctx, _, mut stack| {
                let got = with_parked::<FakeServer, _>(|s| s.gap).map_err(|e| {
                    luna::Error::from_value(ctx.intern(e.message().as_bytes()).into())
                })?;
                stack.replace(ctx, i64::from(got));
                Ok(CallbackReturn::Return)
            }),
        );
        oxin.set_field(
            ctx,
            "spawn",
            Callback::from_fn(&ctx, |ctx, _, mut stack| {
                let cmd: luna::String = stack.consume(ctx)?;
                let cmd = String::from_utf8_lossy(cmd.as_bytes()).into_owned();
                with_parked::<FakeServer, _>(move |s| s.spawned.push(cmd)).map_err(|e| {
                    luna::Error::from_value(ctx.intern(e.message().as_bytes()).into())
                })?;
                Ok(CallbackReturn::Return)
            }),
        );
        ctx.set_global("oxin", oxin);
    });

    let ex = start(
        &mut vm,
        "init.lua",
        r#"
            oxin.spawn("kitty")
            oxin.spawn("gap is " .. oxin.gap())
        "#,
    );

    // SAFETY: `server` is a live local, uniquely borrowed for the drive, and
    // nothing below touches it through another reference.
    let outcome = unsafe {
        park(&mut server as *mut FakeServer, || {
            drive(&mut vm, &ex, 1_000_000, Duration::from_secs(5))
        })
    };
    assert!(matches!(outcome, Outcome::Finished), "{outcome:?}");
    assert_eq!(server.spawned, vec!["kitty", "gap is 4"]);
}

#[test]
fn a_host_call_outside_a_drive_is_an_error_not_a_crash() {
    assert_eq!(
        with_parked::<FakeServer, _>(|s| s.gap).unwrap_err(),
        ParkError::NotParked,
    );
}

#[test]
fn a_nested_host_borrow_is_refused() {
    let mut server = FakeServer {
        gap: 4,
        spawned: Vec::new(),
    };
    // SAFETY: `server` is live and uniquely borrowed for the closure.
    let inner = unsafe {
        park(&mut server as *mut FakeServer, || {
            with_parked::<FakeServer, _>(|_outer| {
                // Simulates a host fn that re-enters another host fn while it
                // still holds the `&mut`. Must be refused, not aliased.
                with_parked::<FakeServer, _>(|_nested| ()).unwrap_err()
            })
            .unwrap()
        })
    };
    assert_eq!(inner, ParkError::Reentered);
}

#[test]
fn parking_is_restored_after_the_drive_ends() {
    let mut server = FakeServer {
        gap: 1,
        spawned: Vec::new(),
    };
    // SAFETY: as above.
    unsafe { park(&mut server as *mut FakeServer, || {}) };
    assert_eq!(
        with_parked::<FakeServer, _>(|s| s.gap).unwrap_err(),
        ParkError::NotParked,
        "the pointer must not stay parked after the drive returns",
    );
}

// ---------------------------------------------------------------------------
// Load-time error reporting
// ---------------------------------------------------------------------------

#[test]
fn a_named_chunk_reports_file_and_line() {
    let mut vm = Lua::core();
    let err = vm
        .try_enter(|ctx| {
            let closure = Closure::load(
                ctx,
                Some("init.lua"),
                b"local a = 1\nlocal b = 2\nerror('boom')\n",
            )?;
            Ok(ctx.stash(Executor::start(ctx, closure.into(), ())))
        })
        .and_then(|ex| {
            assert!(matches!(
                drive(&mut vm, &ex, 1_000_000, Duration::from_secs(5)),
                Outcome::Finished
            ));
            // `Value<'gc>` cannot escape `try_enter` — it is invariant in
            // 'gc — so take the result for its error alone.
            vm.try_enter(|ctx| ctx.fetch(&ex).take_result::<()>(ctx)?)
        })
        .expect_err("the chunk raises");

    let text = err.to_string();
    assert!(text.contains("init.lua"), "no chunk name in {text:?}");
    assert!(text.contains(':'), "no line number in {text:?}");
    assert!(text.contains("boom"), "no message in {text:?}");
}

#[test]
fn a_syntax_error_names_the_file_only_because_the_loader_adds_it() {
    // luna attaches the chunk name to runtime errors but not to compile ones:
    // a ParseError stringifies as "parse error at line N: ..." with no file.
    // Raw `Closure::load` therefore loses the filename...
    let mut vm = Lua::core();
    let raw = vm
        .try_enter(|ctx| {
            let closure = Closure::load(ctx, Some("init.lua"), b"oxin.gap = = 4\n")?;
            Ok(ctx.stash(Executor::start(ctx, closure.into(), ())))
        })
        .expect_err("should not compile");
    assert!(
        !raw.to_string().contains("init.lua"),
        "luna started naming the file in compile errors; start_chunk can stop \
         prepending it: {raw}",
    );

    // ...and `start_chunk` is what puts it back.
    let err = start_chunk(
        &mut vm,
        Path::new("/etc/0xin/init.lua"),
        b"oxin.gap = = 4\n",
    )
    .expect_err("should not compile");
    assert!(err.contains("/etc/0xin/init.lua"), "{err}");
    assert!(err.contains("line 1"), "{err}");
}

// ---------------------------------------------------------------------------
// Stdlib shape: what `core()` actually gives a config
// ---------------------------------------------------------------------------

#[test]
fn core_has_no_print_so_we_must_supply_one() {
    // Documents why the module builder installs its own `print`: without it a
    // config's first `print(...)` fails with "attempt to call a nil value".
    let mut vm = Lua::core();
    let missing = vm.enter(|ctx| ctx.get_global_value("print").is_nil());
    assert!(
        missing,
        "core() gained a print; the module builder can stop adding one"
    );
}

#[test]
fn core_has_no_os_or_io() {
    // `os.exit` would kill the compositor mid-session and `os.execute` would
    // freeze it while bypassing reset_signals, so neither may be reachable.
    let mut vm = Lua::core();
    vm.enter(|ctx| {
        assert!(
            ctx.get_global_value("os").is_nil(),
            "os must not be reachable"
        );
        assert!(
            ctx.get_global_value("io").is_nil(),
            "io must not be reachable"
        );
    });
}

#[test]
fn a_module_parked_in_package_loaded_is_returned_by_require() {
    let mut vm = Lua::core();
    vm.load_package();
    vm.try_enter(|ctx| {
        let oxin = Table::new(&ctx);
        oxin.set_field(ctx, "gap", 7);
        let package: Table = ctx.get_global("package")?;
        let loaded: Table = package.get(ctx, "loaded")?;
        loaded.set(ctx, "oxin", oxin)?;
        Ok(())
    })
    .expect("park the module");

    let ex = start(
        &mut vm,
        "init.lua",
        "local oxin = require('oxin')\nreturn oxin.gap\n",
    );
    assert!(matches!(
        drive(&mut vm, &ex, 1_000_000, Duration::from_secs(5)),
        Outcome::Finished
    ));
    let got: i64 = vm
        .try_enter(|ctx| ctx.fetch(&ex).take_result::<i64>(ctx)?)
        .expect("require should find the parked module without touching disk");
    assert_eq!(got, 7);
}

// ---------------------------------------------------------------------------
// Settings: assignment, the typo guard, and all-or-nothing
// ---------------------------------------------------------------------------

mod settings {
    use std::path::Path;

    use crate::config::{Config, Direction, MOD_ALT};
    use crate::lua::{config, vm};

    fn load(source: &str) -> Result<Config, String> {
        let mut lua = vm::build();
        config::load_all(
            &mut lua,
            Some((Path::new("init.lua"), source.as_bytes().to_vec())),
            &[],
        )
        .map(|f| f.config)
    }

    #[test]
    fn settings_are_assigned_onto_the_module() {
        let cfg = load(
            r#"
                local oxin = require("oxin")
                oxin.modifier       = "alt"
                oxin.gap            = 7
                oxin.first_split    = "horizontal"
                oxin.background     = { 0.04, 0.04, 0.06 }
                oxin.wallpaper      = "~/pics/286257.jpg"
                oxin.window_opacity = 0.95
                oxin.corner_radius  = 40
                oxin.border_width   = 3
                oxin.border_color_focused   = { 0.9, 0.5, 0.1 }
                oxin.border_color_unfocused = { 0.1, 0.1, 0.1 }
                oxin.float_size     = { 70, 55 }
                oxin.gesture_handle = "hidden"
                oxin.keyboard = {
                  show   = "pkill -USR2 -x patin-osk",
                  hide   = "pkill -USR1 -x patin-osk",
                  height = 262,
                }
            "#,
        )
        .expect("config should load");

        assert_eq!(cfg.modifier, MOD_ALT);
        assert_eq!(cfg.gap, 7);
        assert!(!cfg.first_split_vertical);
        assert_eq!(cfg.background, (0.04, 0.04, 0.06));
        assert_eq!(cfg.wallpaper.as_deref(), Some("~/pics/286257.jpg"));
        assert_eq!(cfg.window_opacity, 0.95);
        assert_eq!(cfg.corner_radius, 40);
        assert_eq!(cfg.border_width, 3);
        assert_eq!(cfg.border_color_focused, (0.9, 0.5, 0.1));
        assert_eq!(cfg.border_color_unfocused, (0.1, 0.1, 0.1));
        assert_eq!(cfg.float_size, (70, 55));
        assert!(!cfg.gesture_handle_visible);
        assert_eq!(
            cfg.virtual_keyboard_show.as_deref(),
            Some("pkill -USR2 -x patin-osk")
        );
        assert_eq!(cfg.virtual_keyboard_height, 262);
    }

    #[test]
    fn the_cursor_theme_and_size_are_set_together_or_apart() {
        let cfg =
            load(r#"oxin.cursor = { theme = "Bibata-Modern-Classic", size = 32 }"#).expect("loads");
        assert_eq!(cfg.cursor_theme.as_deref(), Some("Bibata-Modern-Classic"));
        assert_eq!(cfg.cursor_size, Some(32));
        // Unset, the session's or the built-in default applies (cursor.rs).
        let cfg = load("oxin.cursor = { size = 48 }").expect("loads");
        assert_eq!((cfg.cursor_theme, cfg.cursor_size), (None, Some(48)));
        let cfg = load("oxin.gap = 3").expect("loads");
        assert_eq!((cfg.cursor_theme, cfg.cursor_size), (None, None));
        // And read back, after being set.
        let cfg = load(
            r#"
                oxin.cursor = { theme = "Breeze" }
                oxin.gap = #oxin.cursor.theme
            "#,
        )
        .expect("loads");
        assert_eq!(cfg.gap, 6);
        // Hiding it is off unless asked for, and keeps the theme as it was.
        assert_eq!(load("oxin.gap = 3").expect("loads").cursor_hide_after, 0);
        let cfg = load("oxin.cursor = { hide_after = 3000 }").expect("loads");
        assert_eq!((cfg.cursor_hide_after, cfg.cursor_size), (3000, None));
        for (source, want) in [
            ("oxin.cursor = { size = 4 }", "between 8 and 256"),
            (r#"oxin.cursor = { theme = "" }"#, "theme's name"),
            (
                "oxin.cursor = { colour = 1 }",
                "takes theme, size and hide_after",
            ),
            ("oxin.cursor = { hide_after = -1 }", "0 for never"),
        ] {
            let err = load(source).unwrap_err();
            assert!(err.contains(want), "{source}: {err}");
        }
    }

    #[test]
    fn a_setting_the_config_never_mentions_keeps_its_default() {
        let defaults = Config::default();
        let cfg = load("oxin.gap = 9").expect("loads");
        assert_eq!(cfg.gap, 9);
        assert_eq!(cfg.modifier, defaults.modifier);
        assert_eq!(cfg.background, defaults.background);
        assert_eq!(cfg.corner_radius, defaults.corner_radius);
        assert_eq!(cfg.border_width, 0, "no border unless asked for");
    }

    #[test]
    fn a_typo_is_refused_and_names_the_setting_it_meant() {
        let err = load("oxin.gpa = 4").expect_err("a typo must not be silently ignored");
        assert!(err.contains("gpa"), "{err}");
        assert!(err.contains("gap"), "should suggest the near miss: {err}");
    }

    #[test]
    fn an_unrecognisable_name_lists_the_settings() {
        let err = load("oxin.frobnicate = 1").expect_err("unknown setting");
        assert!(err.contains("corner_radius"), "should list settings: {err}");
    }

    #[test]
    fn a_typo_reports_the_line_it_is_on() {
        let err = load("local a = 1\nlocal b = 2\noxin.gpa = 4\n").expect_err("a typo");
        assert!(err.contains("init.lua"), "{err}");
        assert!(err.contains(":3"), "should point at line 3: {err}");
    }

    #[test]
    fn tile_drag_offers_every_side_and_replace_by_default_and_each_turns_off() {
        use Direction::*;
        let cfg = load("").expect("loads");
        assert_eq!(cfg.tile_drag.sides, vec![Left, Right, Up, Down]);
        assert!(cfg.tile_drag.replace);
        assert!(cfg.tile_drag.enabled());

        // Any order in, one order out; it reads back as written.
        let cfg = load(
            r#"
                assert(#oxin.tile_drag.sides == 4 and oxin.tile_drag.replace)
                oxin.tile_drag = { sides = { "right", "left" } }
                assert(#oxin.tile_drag.sides == 2)
            "#,
        )
        .expect("loads");
        assert_eq!(cfg.tile_drag.sides, vec![Left, Right]);
        assert!(cfg.tile_drag.replace, "a partial table keeps replace");

        // Each half on its own; both off is off.
        let cfg = load("oxin.tile_drag = { sides = {} }").expect("loads");
        assert!(
            cfg.tile_drag.enabled() && cfg.tile_drag.sides.is_empty(),
            "replace only"
        );
        let cfg = load("oxin.tile_drag = { replace = false }").expect("loads");
        assert!(
            !cfg.tile_drag.replace && cfg.tile_drag.sides.len() == 4,
            "sides only"
        );
        let cfg = load("oxin.tile_drag = { sides = {}, replace = false }").expect("loads");
        assert!(!cfg.tile_drag.enabled());
        let cfg = load("oxin.tile_drag = false").expect("loads");
        assert!(!cfg.tile_drag.enabled());
        let cfg = load("oxin.tile_drag = false\noxin.tile_drag = true").expect("loads");
        assert_eq!(
            cfg.tile_drag,
            crate::config::TileDrag::all(true),
            "true is everything"
        );
        let cfg = load("oxin.tile_drag = false\noxin.tile_drag = {}").expect("loads");
        assert!(!cfg.tile_drag.enabled(), "an empty table changes nothing");

        let err = load(r#"oxin.tile_drag = { sides = { "up" } }"#).expect_err("not a side");
        assert!(err.contains("left, right, top or bottom"), "{err}");
        let err = load("oxin.tile_drag = { replace = 1 }").expect_err("not a switch");
        assert!(err.contains("true or false"), "{err}");
        let err = load("oxin.tile_drag = { swap = true }").expect_err("unknown member");
        assert!(
            err.contains("swap") && err.contains("sides and replace"),
            "{err}"
        );
        let err = load("oxin.tile_drag = 1").expect_err("a number");
        assert!(err.contains("true or false"), "{err}");
    }

    #[test]
    fn animations_are_on_by_default_and_each_kind_turns_off() {
        use crate::config::Animations;
        let cfg = load("").expect("loads");
        assert_eq!(cfg.animations, Animations::default());
        assert!(cfg.animations.layout > 0);

        // A partial table keeps the rest; it reads back as written.
        let cfg = load(
            r#"
                assert(oxin.animations.layout == 200)
                oxin.animations = { layout = 0, workspace = 400 }
                assert(oxin.animations.workspace == 400)
            "#,
        )
        .expect("loads");
        assert_eq!(
            cfg.animations,
            Animations {
                layout: 0,
                workspace: 400,
                ..Animations::default()
            }
        );

        let cfg = load("oxin.animations = false").expect("loads");
        assert_eq!(cfg.animations, Animations::all(false));
        let cfg = load("oxin.animations = false\noxin.animations = true").expect("loads");
        assert_eq!(
            cfg.animations,
            Animations::default(),
            "true is the defaults"
        );

        let err = load("oxin.animations = { layout = 9000 }").expect_err("too long");
        assert!(err.contains("between 0 (off) and 5000"), "{err}");
        let err = load("oxin.animations = { layout = -1 }").expect_err("negative");
        assert!(err.contains("between 0 (off) and 5000"), "{err}");
        let err = load("oxin.animations = { layout = 0.5 }").expect_err("a fraction");
        assert!(err.contains("whole number"), "{err}");
        let err = load("oxin.animations = { fade = 100 }").expect_err("unknown member");
        assert!(
            err.contains("fade") && err.contains("layout, open, close and workspace"),
            "{err}"
        );
        let err = load("oxin.animations = 200").expect_err("a number");
        assert!(err.contains("true or false"), "{err}");
    }

    #[test]
    fn windows_rain_in_and_out_unless_told_to_fade() {
        use crate::config::AnimStyle;
        let cfg = load("assert(oxin.animations.style == 'rain')").expect("loads");
        assert_eq!(cfg.animations.style, AnimStyle::Rain);
        assert_eq!((cfg.animations.open, cfg.animations.close), (360, 380));

        // The style is one member of the partial table; the times stay.
        let cfg = load("oxin.animations = { style = 'fade', open = 150 }").expect("loads");
        assert_eq!(cfg.animations.style, AnimStyle::Fade);
        assert_eq!((cfg.animations.open, cfg.animations.close), (150, 380));

        let err = load("oxin.animations = { style = 'rian' }").expect_err("a typo");
        assert!(
            err.contains("\"rain\", \"fade\", \"crt\", \"ember\", \"dissolve\"")
                && err.contains("rian"),
            "{err}"
        );
        let err = load("oxin.animations = { style = 1 }").expect_err("not a name");
        assert!(err.contains("animations.style"), "{err}");
    }

    #[test]
    fn a_window_can_switch_off_burn_or_dissolve_but_not_every_kine_style_is_drawn_yet() {
        use crate::config::AnimStyle;
        for (name, style) in [
            ("crt", AnimStyle::Crt),
            ("ember", AnimStyle::Ember),
            ("Dissolve", AnimStyle::Dissolve),
        ] {
            let cfg = load(&format!("oxin.animations = {{ style = '{name}' }}")).expect("loads");
            assert_eq!(cfg.animations.style, style);
        }
        let cfg =
            load("oxin.animations = { style = 'ember' }\nassert(oxin.animations.style == 'ember')")
                .expect("reads back");
        assert_eq!(cfg.animations.style, AnimStyle::Ember);

        // kine knows it, 0xin can't draw it yet.
        let err = load("oxin.animations = { style = 'vortex' }").expect_err("not drawn");
        assert!(
            err.contains("doesn't draw \"vortex\" yet") && err.contains("\"dissolve\""),
            "{err}"
        );
        // A pulse never opens or closes anything.
        let err = load("oxin.animations = { style = 'shockwave' }").expect_err("a pulse");
        assert!(err.contains("pulse"), "{err}");
    }

    #[test]
    fn the_rain_falls_in_the_border_colour_or_the_colours_given() {
        assert!(
            load("").expect("loads").rain_colors.is_empty(),
            "follows the border"
        );
        let cfg = load("oxin.rain_colors = { { 0, 1, 0 }, { 0.5, 0.25, 1 } }").expect("loads");
        assert_eq!(cfg.rain_colors, vec![(0.0, 1.0, 0.0), (0.5, 0.25, 1.0)]);
        let cfg = load("oxin.rain_colors = { { 0, 1, 0 } }\noxin.rain_colors = {}").expect("loads");
        assert!(
            cfg.rain_colors.is_empty(),
            "an empty list follows the border again"
        );
        let cfg =
            load("oxin.rain_colors = { { 0, 1, 0 } }\noxin.rain_colors = nil").expect("loads");
        assert!(cfg.rain_colors.is_empty(), "so does nil");

        let err = load("oxin.rain_colors = { { 0, 1 } }").expect_err("two numbers");
        assert!(
            err.contains("rain_colors") && err.contains("three numbers"),
            "{err}"
        );
        let err = load("oxin.rain_colors = { 0, 1, 0 }").expect_err("one colour, not a list");
        assert!(err.contains("rain_colors"), "{err}");
        let many = ["{ 0, 1, 0 }"; 9].join(", ");
        let err = load(&format!("oxin.rain_colors = {{ {many} }}")).expect_err("too many");
        assert!(err.contains("at most 8"), "{err}");
        let err = load("oxin.rain_color = {}").expect_err("a typo");
        assert!(err.contains("rain_colors"), "{err}");
    }

    #[test]
    fn tile_resize_is_on_by_default_and_a_boolean() {
        assert!(load("").expect("loads").tile_resize);
        let cfg = load(
            r#"
                assert(oxin.tile_resize == true)
                oxin.tile_resize = false
            "#,
        )
        .expect("loads");
        assert!(!cfg.tile_resize);
        let err = load("oxin.tile_resize = 0").expect_err("not a switch");
        assert!(err.contains("true or false"), "{err}");
    }

    #[test]
    fn focus_follows_mouse_is_an_opt_in_boolean() {
        let cfg = load("").expect("loads");
        assert!(!cfg.focus_follows_mouse, "click to focus by default");
        let cfg = load(
            r#"
                assert(oxin.focus_follows_mouse == false)
                oxin.focus_follows_mouse = true
                assert(oxin.focus_follows_mouse)
            "#,
        )
        .expect("loads");
        assert!(cfg.focus_follows_mouse);
        let err =
            load(r#"oxin.focus_follows_mouse = "yes""#).expect_err("a string is not a switch");
        assert!(err.contains("true or false"), "{err}");
    }

    #[test]
    fn the_cursor_follows_focus_unless_told_not_to() {
        let cfg = load("").expect("loads");
        assert!(
            cfg.cursor_follows_focus,
            "focus keys take the pointer along"
        );
        let cfg = load(
            r#"
                assert(oxin.cursor_follows_focus == true)
                oxin.cursor_follows_focus = false
                assert(oxin.cursor_follows_focus == false)
            "#,
        )
        .expect("loads");
        assert!(!cfg.cursor_follows_focus);
        let err = load("oxin.cursor_follows_focus = 1").expect_err("a number is not a switch");
        assert!(err.contains("true or false"), "{err}");
    }

    #[test]
    fn x11_apps_run_unless_told_not_to() {
        let cfg = load("").expect("loads");
        assert!(cfg.xwayland, "Xwayland is on by default");
        let cfg = load(
            r#"
                assert(oxin.xwayland == true)
                oxin.xwayland = false
                assert(oxin.xwayland == false)
            "#,
        )
        .expect("loads");
        assert!(!cfg.xwayland);
        let err = load(r#"oxin.xwayland = "no""#).expect_err("a string is not a switch");
        assert!(err.contains("true or false"), "{err}");
    }

    #[test]
    fn touchpad_settings_are_each_touchpads_own_until_set() {
        use crate::config::Touchpad;
        let cfg = load("").expect("loads");
        assert_eq!(
            cfg.touchpad,
            Touchpad::default(),
            "nothing set: libinput's defaults"
        );
        let cfg = load(
            r#"
                assert(next(oxin.touchpad) == nil)
                oxin.touchpad = { tap = true, disable_while_typing = false, speed = 0.3 }
                assert(oxin.touchpad.disable_while_typing == false)
                assert(oxin.touchpad.speed == 0.3)
                oxin.touchpad = { natural_scroll = true, click_method = "clickfinger" }
                assert(oxin.touchpad.click_method == "clickfinger")
            "#,
        )
        .expect("loads");
        assert_eq!(
            cfg.touchpad,
            Touchpad {
                tap: Some(true),
                disable_while_typing: Some(false),
                speed: Some(0.3),
                natural_scroll: Some(true),
                click_method: Some("clickfinger"),
                ..Touchpad::default()
            },
            "a second table keeps what the first set"
        );
        for (config, says) in [
            (
                r#"oxin.touchpad = { tap = "yes" }"#,
                "oxin.touchpad.tap: expected true or false",
            ),
            (
                r#"oxin.touchpad = { scroll_method = "circle" }"#,
                r#"expected "two_finger", "edge" or "none", got "circle""#,
            ),
            (r#"oxin.touchpad = { speed = 2 }"#, "between -1.0"),
            (r#"oxin.touchpad = { scroll_factor = 0 }"#, "above 0"),
            (
                r#"oxin.touchpad = { dwt = false }"#,
                r#"no "dwt"; it takes tap"#,
            ),
        ] {
            let err = load(config).expect_err(config);
            assert!(err.contains(says), "{config}: {err}");
        }
    }

    #[test]
    fn remote_desktop_switches_are_booleans_with_safe_defaults() {
        let cfg = load("").expect("loads");
        assert!(
            cfg.shortcuts_inhibit,
            "a window that asks for every key gets it"
        );
        assert!(
            !cfg.virtual_keyboard_binds,
            "an on-screen keyboard only types"
        );
        let cfg = load(
            r#"
                oxin.shortcuts_inhibit = false
                oxin.virtual_keyboard_binds = true
                assert(oxin.shortcuts_inhibit == false and oxin.virtual_keyboard_binds)
            "#,
        )
        .expect("loads");
        assert!(!cfg.shortcuts_inhibit);
        assert!(cfg.virtual_keyboard_binds);
        let err = load("oxin.shortcuts_inhibit = 1").expect_err("a number is not a switch");
        assert!(err.contains("true or false"), "{err}");
    }

    #[test]
    fn a_wrong_type_says_what_it_wanted() {
        let err = load("oxin.gap = 'wide'").expect_err("gap is a number");
        assert!(err.contains("whole number"), "{err}");
    }

    #[test]
    fn out_of_range_values_are_refused() {
        assert!(load("oxin.window_opacity = 1.5").is_err());
        assert!(load("oxin.corner_radius = 9000").is_err());
        assert!(load("oxin.border_width = -1").is_err());
        assert!(load("oxin.border_width = 51").is_err());
        assert!(load("oxin.border_color_focused = { 1, 0 }").is_err());
        assert!(load("oxin.gap = -1").is_err());
        assert!(load("oxin.float_size = { 0, 60 }").is_err());
    }

    #[test]
    fn reassignment_is_guarded_too() {
        // `set_intercept_all_writes` is what makes this work: stock Lua fires
        // __newindex only for absent keys, so the second write would slip past.
        let err = load("oxin.gap = 4\noxin.gap = 'wide'\n").expect_err("second write is checked");
        assert!(err.contains("whole number"), "{err}");
    }

    #[test]
    fn a_setting_can_be_read_back_before_it_is_written() {
        let cfg = load("oxin.gap = oxin.gap + 10").expect("reads the default then adds");
        assert_eq!(cfg.gap, Config::default().gap + 10);
    }

    #[test]
    fn a_config_that_raises_applies_nothing_at_all() {
        let err = load("oxin.gap = 40\noxin.corner_radius = 12\nerror('nope')\n")
            .expect_err("the chunk raises");
        assert!(err.contains("nope"), "{err}");
        // The caller falls back to defaults; nothing partial escapes, which is
        // the whole point of staging.
    }

    #[test]
    fn a_config_may_branch_and_loop() {
        // The reason the file returns nothing: it is a list of statements, so
        // it can compute. A returned table cannot.
        let cfg = load(
            r#"
                local total = 0
                for i = 1, 4 do total = total + i end
                oxin.gap = total
                if oxin.gap > 5 then oxin.corner_radius = 20 end
            "#,
        )
        .expect("loads");
        assert_eq!(cfg.gap, 10);
        assert_eq!(cfg.corner_radius, 20);
    }

    #[test]
    fn a_runaway_config_is_stopped_and_reported() {
        let err = load("while true do end").expect_err("must not hang startup");
        assert!(err.contains("did not finish"), "{err}");
    }

    #[test]
    fn the_config_cannot_reach_the_filesystem_or_kill_the_session() {
        // os.exit would take the compositor down mid-session and os.execute
        // would freeze it while bypassing reset_signals, so neither is loaded;
        // dofile/loadfile/load are removed so chunk loading stays the host's.
        for probe in [
            "os.exit(1)",
            "os.execute('true')",
            "io.open('/etc/passwd')",
            "dofile('/etc/passwd')",
            "loadfile('/etc/passwd')",
            "load('return 1')",
        ] {
            let err = load(probe).unwrap_err();
            assert!(
                err.contains("nil value") || err.contains("nil"),
                "{probe} should not be reachable, got: {err}",
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Session startup: what the compositor actually calls
// ---------------------------------------------------------------------------

/// These share one test because they drive process-wide environment
/// variables, which cannot be set independently from parallel tests.
#[test]
fn session_startup_loads_a_config_and_survives_a_broken_one() {
    use crate::config::Config;
    use crate::lua::session;

    let dir = std::env::temp_dir().join(format!("0xin-lua-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("init.lua");

    // A config that loads.
    std::fs::write(&path, b"oxin.gap = 11\n").unwrap();
    std::env::set_var("OXIN_CONFIG", &path);
    assert_eq!(session::start().config.gap, 11);

    // A config that raises: defaults, and the reason is kept for 0xinctl.
    std::fs::write(&path, b"oxin.gap = 11\noxin.nonsense = 1\n").unwrap();
    let broken = session::start();
    assert_eq!(
        broken.config.gap,
        Config::default().gap,
        "a broken config must not leave the earlier assignments applied",
    );
    // ...but it keeps every built-in binding: a typo at login must not leave
    // a session with no way to open a terminal or quit.
    assert_eq!(
        broken.config.binds.len(),
        crate::config::defaults::default_binds(broken.config.modifier).len(),
        "a broken config must still start with the default keymap",
    );
    let reported = broken
        .registry
        .config_error
        .as_deref()
        .expect("the failure must be recorded, not just printed");
    assert!(reported.contains("nonsense"), "{reported}");

    // Reloading a broken config is an error, never a fall back to defaults:
    // the running session still has a config that works.
    let err = session::reload()
        .err()
        .expect("a broken config must not reload");
    assert!(err.contains("nonsense"), "{err}");

    // Reloading a good one hands back the new config, with no error kept.
    std::fs::write(&path, b"oxin.gap = 13\n").unwrap();
    // `Session` holds a VM, which has no `Debug`, so no `.expect()` here.
    let Ok(reloaded) = session::reload() else {
        panic!("a good config reloads");
    };
    assert_eq!(reloaded.config.gap, 13);
    assert!(reloaded.registry.config_error.is_none());

    // A config that is not there at all: defaults, and no error.
    std::fs::remove_file(&path).unwrap();
    let missing = session::start();
    assert_eq!(missing.config.gap, Config::default().gap);
    assert!(missing.registry.config_error.is_none());

    // ...but on reload, a missing file is a refusal. An editor that saves by
    // delete-and-rename must not read as "the user wants no config".
    let gone = session::reload()
        .err()
        .expect("a missing file must not reload");
    assert!(gone.contains("init.lua"), "{gone}");

    std::env::remove_var("OXIN_CONFIG");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The system config is a fallback, not an override: a machine that ships one
/// (the NixOS module writes `/etc/xdg/0xin/init.lua`) must not take the file
/// out of the user's hands. No environment variables here — `pick` is the
/// ordering on its own, so this can run in parallel with everything else.
#[test]
fn a_users_config_wins_over_the_system_one() {
    use crate::lua::session::pick;

    let dir = std::env::temp_dir().join(format!("0xin-pick-test-{}", std::process::id()));
    let user = dir.join("user/init.lua");
    let system = dir.join("etc/init.lua");
    std::fs::create_dir_all(user.parent().unwrap()).expect("temp dir");
    std::fs::create_dir_all(system.parent().unwrap()).expect("temp dir");

    // Neither exists: the user's path, so the "no config" message names it.
    assert_eq!(pick(Some(user.clone()), system.clone()), Some(user.clone()));

    // Only the system's: that one, which is the whole point of the fallback.
    std::fs::write(&system, b"oxin.gap = 1\n").unwrap();
    assert_eq!(
        pick(Some(user.clone()), system.clone()),
        Some(system.clone())
    );

    // Both: the user's.
    std::fs::write(&user, b"oxin.gap = 2\n").unwrap();
    assert_eq!(pick(Some(user.clone()), system.clone()), Some(user.clone()));

    // No home at all, and a system file: still found.
    assert_eq!(pick(None, system.clone()), Some(system));

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// Registrars: keys, hold, gestures, monitors
// ---------------------------------------------------------------------------

mod registrars {
    use std::path::Path;

    use crate::config::names::keysym_from_name;
    use crate::config::{
        Action, Config, Direction, GestureTrigger, MOD_ALT, MOD_CTRL, MOD_LOGO, MOD_SHIFT,
    };
    use crate::lua::{config, vm};

    fn load(source: &str) -> Result<Config, String> {
        let mut lua = vm::build();
        config::load_all(
            &mut lua,
            Some((Path::new("init.lua"), source.as_bytes().to_vec())),
            &[],
        )
        .map(|f| f.config)
    }

    fn key(name: &str) -> u32 {
        keysym_from_name(name).expect("xkb should know this key")
    }

    fn bind_for<'a>(cfg: &'a Config, mods: u32, name: &str) -> Option<&'a Action> {
        let sym = key(name);
        cfg.binds
            .iter()
            .find(|b| b.mods == mods && b.keysym == sym)
            .map(|b| &b.action)
    }

    #[test]
    fn a_chord_binds_a_built_in_action() {
        let cfg = load(r#"oxin.keys["MOD+Return"] = oxin.action.spawn("kitty")"#).unwrap();
        assert_eq!(
            bind_for(&cfg, MOD_LOGO, "Return"),
            Some(&Action::Spawn("kitty".into())),
        );
    }

    #[test]
    fn modifier_order_does_not_matter() {
        // If the two spellings landed on different entries the table would not
        // really be keyed, and one would silently shadow the other.
        let a = load(r#"oxin.keys["MOD+SHIFT+q"] = oxin.action.quit"#).unwrap();
        let b = load(r#"oxin.keys["SHIFT+MOD+q"] = oxin.action.quit"#).unwrap();
        let mods = MOD_LOGO | MOD_SHIFT;
        assert_eq!(bind_for(&a, mods, "q"), Some(&Action::Quit));
        assert_eq!(bind_for(&a, mods, "q"), bind_for(&b, mods, "q"));
    }

    #[test]
    fn binding_the_same_chord_twice_replaces_rather_than_duplicates() {
        let cfg = load(
            r#"
                oxin.keys["MOD+t"] = oxin.action.spawn("one")
                oxin.keys["MOD+t"] = oxin.action.spawn("two")
            "#,
        )
        .unwrap();
        let sym = key("t");
        let hits = cfg
            .binds
            .iter()
            .filter(|b| b.mods == MOD_LOGO && b.keysym == sym)
            .count();
        assert_eq!(hits, 1, "a keyed registrar must replace, not append");
        assert_eq!(
            bind_for(&cfg, MOD_LOGO, "t"),
            Some(&Action::Spawn("two".into())),
        );
    }

    #[test]
    fn defaults_fill_in_around_the_config() {
        // docs/design.md: user config merges, never replaces. A one-line config
        // still has the whole built-in keymap.
        let cfg = load(r#"oxin.keys["MOD+t"] = oxin.action.spawn("x")"#).unwrap();
        assert!(
            cfg.binds.len() > 20,
            "expected the built-in keymap alongside the one override, got {}",
            cfg.binds.len(),
        );
        assert_eq!(
            bind_for(&cfg, MOD_LOGO, "Return"),
            Some(&Action::Spawn("kitty".into()))
        );
    }

    #[test]
    fn nil_unbinds_a_default_and_it_stays_unbound() {
        // The .conf format had no way to say this at all.
        let with = load("").unwrap();
        assert!(bind_for(&with, MOD_LOGO, "Return").is_some());

        let without = load(r#"oxin.keys["MOD+Return"] = nil"#).unwrap();
        assert!(
            bind_for(&without, MOD_LOGO, "Return").is_none(),
            "an unbound default must not be restored when the built-ins are filled in",
        );
    }

    #[test]
    fn a_chord_with_no_modifier_works() {
        let cfg = load(r#"oxin.keys["XF86AudioRaiseVolume"] = oxin.action.spawn("up")"#).unwrap();
        assert_eq!(
            bind_for(&cfg, 0, "XF86AudioRaiseVolume"),
            Some(&Action::Spawn("up".into()))
        );
    }

    #[test]
    fn a_lua_function_can_be_bound() {
        let mut lua = vm::build();
        let finished = config::load_all(
            &mut lua,
            Some((
                Path::new("init.lua"),
                br#"oxin.keys["MOD+g"] = function() end"#.to_vec(),
            )),
            &[],
        )
        .unwrap();
        assert_eq!(
            bind_for(&finished.config, MOD_LOGO, "g"),
            Some(&Action::Lua(0))
        );
        assert_eq!(
            finished.functions.len(),
            1,
            "the function must be kept for dispatch",
        );
    }

    #[test]
    fn an_unknown_key_name_is_refused() {
        let err = load(r#"oxin.keys["MOD+Retrun"] = oxin.action.quit"#).unwrap_err();
        assert!(err.contains("Retrun"), "{err}");
        assert!(err.contains("xkb"), "{err}");
    }

    #[test]
    fn a_mistyped_action_is_refused_rather_than_silently_unbinding() {
        // The whole reason oxin.action raises on __index: `nil` is how a config
        // *removes* a binding, so a typo would quietly delete one.
        let err = load(r#"oxin.keys["MOD+q"] = oxin.action.clsoe"#).unwrap_err();
        assert!(err.contains("clsoe"), "{err}");
    }

    #[test]
    fn the_modifier_must_be_set_before_any_mod_chord() {
        let err = load(
            r#"
                oxin.keys["MOD+t"] = oxin.action.quit
                oxin.modifier = "alt"
            "#,
        )
        .unwrap_err();
        assert!(err.contains("before any binding"), "{err}");

        // The other order is fine, and the built-ins follow the new modifier.
        let cfg = load(
            r#"
                oxin.modifier = "alt"
                oxin.keys["MOD+t"] = oxin.action.quit
            "#,
        )
        .unwrap();
        assert_eq!(bind_for(&cfg, MOD_ALT, "t"), Some(&Action::Quit));
        assert_eq!(
            bind_for(&cfg, MOD_ALT, "Return"),
            Some(&Action::Spawn("kitty".into()))
        );
    }

    #[test]
    fn reload_is_a_bindable_action() {
        let cfg = load(r#"oxin.keys["MOD+F5"] = oxin.action.reload"#).unwrap();
        assert_eq!(bind_for(&cfg, cfg.modifier, "F5"), Some(&Action::Reload));
    }

    #[test]
    fn pass_keys_is_bound_by_default_and_rebindable() {
        let cfg = load("").unwrap();
        assert_eq!(
            bind_for(&cfg, MOD_CTRL | MOD_ALT, "Escape"),
            Some(&Action::PassKeys),
            "a built-in way back out of a remote desktop"
        );
        let cfg = load(r#"oxin.keys["MOD+Pause"] = oxin.action.pass_keys"#).unwrap();
        assert_eq!(
            bind_for(&cfg, cfg.modifier, "Pause"),
            Some(&Action::PassKeys)
        );
    }

    #[test]
    fn super_alt_up_and_down_go_from_monitor_to_monitor() {
        let cfg = load("").unwrap();
        let mods = cfg.modifier | MOD_ALT;
        assert_eq!(
            bind_for(&cfg, mods, "Down"),
            Some(&Action::FocusMonitorNext)
        );
        assert_eq!(
            bind_for(&cfg, mods, "Up"),
            Some(&Action::FocusMonitorPrevious)
        );
        // Named like the rest, so a config can put them elsewhere.
        let cfg = load(
            r#"
                oxin.keys["MOD+period"] = oxin.action.focus_monitor_next
                oxin.keys["MOD+comma"]  = oxin.action.focus_monitor_prev
            "#,
        )
        .unwrap();
        assert_eq!(
            bind_for(&cfg, cfg.modifier, "period"),
            Some(&Action::FocusMonitorNext)
        );
        assert_eq!(
            bind_for(&cfg, cfg.modifier, "comma"),
            Some(&Action::FocusMonitorPrevious)
        );
    }

    #[test]
    fn directional_and_workspace_actions_carry_their_argument() {
        let cfg = load(
            r#"
                oxin.keys["MOD+h"] = oxin.action.focus("left")
                oxin.keys["MOD+j"] = oxin.action.move("down")
                oxin.keys["MOD+k"] = oxin.action.resize("up")
                oxin.keys["MOD+3"] = oxin.action.workspace(3)
            "#,
        )
        .unwrap();
        assert_eq!(
            bind_for(&cfg, MOD_LOGO, "h"),
            Some(&Action::MoveFocus(Direction::Left))
        );
        assert_eq!(
            bind_for(&cfg, MOD_LOGO, "j"),
            Some(&Action::MoveWindow(Direction::Down))
        );
        assert_eq!(
            bind_for(&cfg, MOD_LOGO, "k"),
            Some(&Action::ResizeWindow(Direction::Up))
        );
        // Workspaces are 1-based in a config and 0-based in the enum.
        assert_eq!(bind_for(&cfg, MOD_LOGO, "3"), Some(&Action::Workspace(2)));
    }

    #[test]
    fn workspace_numbers_are_range_checked() {
        assert!(load("oxin.keys['MOD+z'] = oxin.action.workspace(0)").is_err());
        assert!(load("oxin.keys['MOD+z'] = oxin.action.workspace(-1)").is_err());
        // No upper bound to speak of: workspaces are made on demand.
        assert!(load("oxin.keys['MOD+z'] = oxin.action.workspace(99)").is_ok());
        assert!(load("oxin.keys['MOD+z'] = oxin.action.workspace(4294967296)").is_err());
    }

    #[test]
    fn hold_binds_take_a_duration() {
        let cfg = load(r#"oxin.hold["XF86PowerOff"] = { ms = 2000, action = oxin.action.quit }"#)
            .unwrap();
        assert_eq!(cfg.hold_binds.len(), 1);
        let h = &cfg.hold_binds[0];
        assert_eq!(h.duration_ms, 2000);
        assert_eq!(h.action, Action::Quit);
        assert_eq!(h.keysym, key("XF86PowerOff"));
    }

    #[test]
    fn a_chord_can_have_both_a_press_and_a_hold() {
        // keys and hold are separate tables, so the same chord in both is not
        // a conflict — it is a short press and a long press.
        let cfg = load(
            r#"
                oxin.keys["XF86PowerOff"] = oxin.action.spawn("lock")
                oxin.hold["XF86PowerOff"] = { ms = 2000, action = oxin.action.spawn("menu") }
            "#,
        )
        .unwrap();
        assert_eq!(
            bind_for(&cfg, 0, "XF86PowerOff"),
            Some(&Action::Spawn("lock".into()))
        );
        assert_eq!(cfg.hold_binds.len(), 1);
    }

    #[test]
    fn gestures_bind_by_trigger_name() {
        let cfg = load(
            r#"
                oxin.gestures["bottom-up"]   = oxin.action.keyboard_show
                oxin.gestures["three-left"]  = oxin.action.move_to_workspace_prev
                oxin.gestures["double-tap"]  = oxin.action.solo
            "#,
        )
        .unwrap();
        assert_eq!(cfg.gestures.len(), 3);
        let find = |t| {
            cfg.gestures
                .iter()
                .find(|g| g.trigger == t)
                .map(|g| &g.action)
        };
        assert_eq!(find(GestureTrigger::BottomUp), Some(&Action::KeyboardShow));
        assert_eq!(
            find(GestureTrigger::ThreeLeft),
            Some(&Action::MoveToWorkspacePrevious { follow: true })
        );
        assert_eq!(find(GestureTrigger::DoubleTap), Some(&Action::ToggleSolo));
    }

    /// Touchpad triggers live in their own `pad-` namespace, and their bits
    /// have to stay clear of the touchscreen ones — `gesture_mask` is a u32
    /// and the recognizers test it with `1 << trigger`, so an overlap would make one
    /// device silently fire the other's binding.
    #[test]
    fn touchpad_gestures_bind_and_get_their_own_bits() {
        let cfg = load(
            r#"
                oxin.gestures["pad-three-left"]  = oxin.action.workspace_prev
                oxin.gestures["pad-three-right"] = oxin.action.workspace_next
                oxin.gestures["pad-pinch-in"]    = oxin.action.solo
            "#,
        )
        .unwrap();
        assert_eq!(cfg.gestures.len(), 3);
        let find = |t| {
            cfg.gestures
                .iter()
                .find(|g| g.trigger == t)
                .map(|g| &g.action)
        };
        assert_eq!(
            find(GestureTrigger::PadThreeLeft),
            Some(&Action::WorkspacePrevious)
        );
        assert_eq!(
            find(GestureTrigger::PadThreeRight),
            Some(&Action::WorkspaceNext)
        );
        assert_eq!(find(GestureTrigger::PadPinchIn), Some(&Action::ToggleSolo));

        // Distinct bits, and none of them collides with a touchscreen trigger.
        let mask = cfg.gesture_mask();
        assert_eq!(mask.count_ones(), 3, "each pad trigger needs its own bit");
        assert_eq!(
            mask & ((1 << GestureTrigger::ThreeLeft as u32)
                | (1 << GestureTrigger::ThreeRight as u32)
                | (1 << GestureTrigger::DoubleTap as u32)),
            0,
            "pad triggers must not share bits with touchscreen ones",
        );
    }

    /// Every trigger has to fit the u32 mask `gesture_mask` builds with
    /// `1 << trigger`. Adding a 33rd would wrap silently in release and panic
    /// in debug, and the symptom would look like "that one gesture is broken".
    #[test]
    fn every_gesture_trigger_fits_the_mask() {
        assert!(
            (GestureTrigger::PadPinchOut as u32) < 32,
            "highest trigger is {}, which no longer fits a u32 mask",
            GestureTrigger::PadPinchOut as u32,
        );
    }

    #[test]
    fn an_unknown_gesture_is_refused() {
        let err = load(r#"oxin.gestures["sideways-wiggle"] = oxin.action.quit"#).unwrap_err();
        assert!(err.contains("sideways-wiggle"), "{err}");
    }

    #[test]
    fn monitors_are_keyed_by_connector_name() {
        let cfg = load(
            r#"
                oxin.monitors["DP-1"]  = { x = 0, y = 0, scale = 1.0 }
                oxin.monitors["DP-2"]  = { x = 1920 }
                oxin.monitors["DP-1"]  = { x = 0, y = -1080, scale = 2.0 }
                oxin.monitors["eDP-1"] = { scale = 1.5 }
            "#,
        )
        .unwrap();
        assert_eq!(
            cfg.monitors.len(),
            3,
            "the repeat must replace, not duplicate"
        );
        let get = |name: &str| cfg.monitors.iter().find(|m| m.name == name).unwrap();
        let dp1 = get("DP-1");
        assert_eq!((dp1.position, dp1.scale), (Some((0, -1080)), 2.0));
        // Omitted members take sensible defaults rather than failing.
        let dp2 = get("DP-2");
        assert_eq!((dp2.position, dp2.scale), (Some((1920, 0)), 1.0));
        // Without x and y, oxin.monitor_layout places it.
        assert_eq!(get("eDP-1").position, None);
    }

    #[test]
    fn monitors_sit_to_the_right_unless_told_to_stack() {
        use crate::config::MonitorLayout;
        let cfg = load("").expect("loads");
        assert_eq!(cfg.monitor_layout, MonitorLayout::Right);
        let cfg = load(
            r#"
                assert(oxin.monitor_layout == "right")
                oxin.monitor_layout = "above"
                assert(oxin.monitor_layout == "above")
            "#,
        )
        .expect("loads");
        assert_eq!(cfg.monitor_layout, MonitorLayout::Above);
        let err = load(r#"oxin.monitor_layout = "abve""#).expect_err("a typo");
        assert!(err.contains(r#""right" or "above""#), "{err}");
    }

    #[test]
    fn the_monitor_layout_is_switched_by_an_action() {
        use crate::config::MonitorLayout;
        let cfg = load(
            r#"
                oxin.keys["MOD+ALT+m"] = oxin.action.monitor_layout("toggle")
                oxin.keys["MOD+ALT+r"] = oxin.action.monitor_layout("right")
                oxin.keys["MOD+ALT+a"] = oxin.action.monitor_layout("above")
            "#,
        )
        .expect("loads");
        let mods = cfg.modifier | MOD_ALT;
        assert_eq!(
            bind_for(&cfg, mods, "m"),
            Some(&Action::MonitorLayout(None))
        );
        assert_eq!(
            bind_for(&cfg, mods, "r"),
            Some(&Action::MonitorLayout(Some(MonitorLayout::Right)))
        );
        assert_eq!(
            bind_for(&cfg, mods, "a"),
            Some(&Action::MonitorLayout(Some(MonitorLayout::Above)))
        );
        let err = load(r#"oxin.keys["MOD+m"] = oxin.action.monitor_layout("left")"#)
            .expect_err("no such layout");
        assert!(err.contains("toggle"), "{err}");
        // No key of its own until a config gives it one.
        let cfg = load("").unwrap();
        assert!(!cfg
            .binds
            .iter()
            .any(|b| matches!(b.action, Action::MonitorLayout(_))));
    }

    #[test]
    fn scratchpads_are_keyed_by_name_with_defaults_for_what_is_left_out() {
        use crate::config::{ScratchpadConfig, ScratchpadPosition};
        let cfg = load(
            r#"
                oxin.scratchpads["term"] = { cmd = "kitty --class term" }
                oxin.scratchpads["tool"] = {
                  cmd = "kitty --class mytool -e ~/bin/tool",
                  app_id = "mytool",
                  position = "top",
                  size = { 100, 35 },
                }
                oxin.scratchpads["gone"] = { cmd = "foot" }
                oxin.scratchpads["gone"] = nil
                oxin.scratchpads["term"] = { cmd = "foot --app-id term" }
                oxin.keys["MOD+grave"] = oxin.action.scratchpad("term")
            "#,
        )
        .unwrap();
        assert_eq!(
            cfg.scratchpads,
            vec![
                // Replaced in place, not appended; app_id is the name.
                ScratchpadConfig {
                    name: "term".into(),
                    cmd: "foot --app-id term".into(),
                    app_id: "term".into(),
                    position: ScratchpadPosition::Center,
                    size: None,
                },
                ScratchpadConfig {
                    name: "tool".into(),
                    cmd: "kitty --class mytool -e ~/bin/tool".into(),
                    app_id: "mytool".into(),
                    position: ScratchpadPosition::Top,
                    size: Some((100, 35)),
                },
            ]
        );
        assert_eq!(
            bind_for(&cfg, MOD_LOGO, "grave"),
            Some(&Action::Scratchpad("term".into()))
        );
        // Unsized: float_size centered, a wide strip as a drop-down.
        assert_eq!(cfg.scratchpads[0].size_percent((60, 50)), (60, 50));
        let top = ScratchpadConfig {
            size: None,
            ..cfg.scratchpads[1].clone()
        };
        assert_eq!(top.size_percent((60, 50)), (100, 40));
    }

    #[test]
    fn a_scratchpad_entry_is_checked_where_it_is_written() {
        for (src, expect) in [
            (r#"oxin.scratchpads.t = {}"#, "cmd is required"),
            (r#"oxin.scratchpads.t = { cmd = 1 }"#, "expected a string"),
            (
                r#"oxin.scratchpads.t = { cmd = "x", position = "left" }"#,
                "\"center\" or \"top\"",
            ),
            (
                r#"oxin.scratchpads.t = { cmd = "x", size = { 0, 50 } }"#,
                "between 1 and 100",
            ),
            (
                r#"oxin.scratchpads.t = { cmd = "x", size = 50 }"#,
                "expected a table",
            ),
            (
                r#"oxin.scratchpads.t = { cmd = "x", sise = {1, 1} }"#,
                "has no \"sise\"",
            ),
            (r#"oxin.scratchpads.t = "kitty""#, "oxin.scratchpads takes"),
            (r#"oxin.scratchpads = {}"#, "index"),
        ] {
            let err = load(src).unwrap_err();
            assert!(err.contains(expect), "{src}: {err}");
        }
    }

    #[test]
    fn a_registrar_cannot_be_assigned_over() {
        let err = load("oxin.keys = {}").unwrap_err();
        assert!(err.contains("index"), "{err}");
    }

    #[test]
    fn a_config_can_loop_over_the_workspaces() {
        // This is what the .conf format could never do: nine bindings from two
        // lines, because the config is statements rather than a returned table.
        let cfg = load(
            r#"
                for i = 1, 9 do
                  oxin.keys["MOD+" .. i]       = oxin.action.workspace(i)
                  oxin.keys["MOD+SHIFT+" .. i] = oxin.action.move_to_workspace(i)
                end
            "#,
        )
        .unwrap();
        for i in 1..=9 {
            let name = i.to_string();
            assert_eq!(
                bind_for(&cfg, MOD_LOGO, &name),
                Some(&Action::Workspace(i - 1)),
                "workspace {i}",
            );
            assert_eq!(
                bind_for(&cfg, MOD_LOGO | MOD_SHIFT, &name),
                Some(&Action::MoveToWorkspace {
                    workspace: i - 1,
                    follow: true,
                }),
                "move to workspace {i}",
            );
        }
    }

    #[test]
    fn moving_a_window_follows_it_unless_told_not_to() {
        let cfg = load(
            r#"
                oxin.keys["MOD+a"] = oxin.action.move_to_workspace(12)
                oxin.keys["MOD+b"] = oxin.action.move_to_workspace(12, { follow = false })
                oxin.keys["MOD+c"] = oxin.action.move_to_workspace(12, { follow = true })
            "#,
        )
        .unwrap();
        let moving = |follow| {
            Some(Action::MoveToWorkspace {
                workspace: 11,
                follow,
            })
        };
        assert_eq!(bind_for(&cfg, MOD_LOGO, "a").cloned(), moving(true));
        assert_eq!(bind_for(&cfg, MOD_LOGO, "b").cloned(), moving(false));
        assert_eq!(bind_for(&cfg, MOD_LOGO, "c").cloned(), moving(true));
    }

    #[test]
    fn the_special_workspace_has_its_keys_and_a_move_that_can_stay_put() {
        let cfg = load(
            r#"
                oxin.keys["MOD+x"] = oxin.action.special
                oxin.keys["MOD+y"] = oxin.action.move_to_special
                oxin.keys["MOD+z"] = oxin.action.move_to_special({ follow = false })
            "#,
        )
        .unwrap();
        assert_eq!(
            bind_for(&cfg, MOD_LOGO, "x").cloned(),
            Some(Action::ToggleSpecial)
        );
        assert_eq!(
            bind_for(&cfg, MOD_LOGO, "y").cloned(),
            Some(Action::MoveToSpecial { follow: true })
        );
        assert_eq!(
            bind_for(&cfg, MOD_LOGO, "z").cloned(),
            Some(Action::MoveToSpecial { follow: false })
        );
        // Built in: Mod+A opens it, Mod+Shift+A moves the window.
        let cfg = load("").unwrap();
        assert_eq!(
            bind_for(&cfg, MOD_LOGO, "a").cloned(),
            Some(Action::ToggleSpecial)
        );
        assert_eq!(
            bind_for(&cfg, MOD_LOGO | MOD_SHIFT, "a").cloned(),
            Some(Action::MoveToSpecial { follow: true })
        );
        let err = load(r#"oxin.keys["MOD+a"] = oxin.action.move_to_special({ folow = false })"#)
            .unwrap_err();
        assert!(err.contains("unknown option"), "{err}");
    }

    #[test]
    fn moving_to_the_next_or_previous_workspace_can_stay_put_too() {
        let cfg = load(
            r#"
                oxin.keys["MOD+a"] = oxin.action.move_to_workspace_next
                oxin.keys["MOD+b"] = oxin.action.move_to_workspace_next({ follow = false })
                oxin.keys["MOD+c"] = oxin.action.move_to_workspace_prev({ follow = false })
                oxin.gestures["three-left"] = oxin.action.move_to_workspace_prev({ follow = false })
            "#,
        )
        .unwrap();
        assert_eq!(
            bind_for(&cfg, MOD_LOGO, "a").cloned(),
            Some(Action::MoveToWorkspaceNext { follow: true })
        );
        assert_eq!(
            bind_for(&cfg, MOD_LOGO, "b").cloned(),
            Some(Action::MoveToWorkspaceNext { follow: false })
        );
        assert_eq!(
            bind_for(&cfg, MOD_LOGO, "c").cloned(),
            Some(Action::MoveToWorkspacePrevious { follow: false })
        );
        assert_eq!(
            cfg.gestures[0].action,
            Action::MoveToWorkspacePrevious { follow: false }
        );
    }

    #[test]
    fn a_misspelt_move_option_is_refused() {
        let err =
            load(r#"oxin.keys["MOD+a"] = oxin.action.move_to_workspace(2, { folow = false })"#)
                .unwrap_err();
        assert!(
            err.contains("unknown option") && err.contains("follow"),
            "{err}"
        );
        let err =
            load(r#"oxin.keys["MOD+a"] = oxin.action.move_to_workspace(2, { follow = "no" })"#)
                .unwrap_err();
        assert!(err.contains("true or false"), "{err}");
    }

    #[test]
    fn workspaces_past_nine_exist_on_demand() {
        let cfg = load(r#"oxin.keys["MOD+F1"] = oxin.action.workspace(42)"#).unwrap();
        assert_eq!(bind_for(&cfg, MOD_LOGO, "F1"), Some(&Action::Workspace(41)));
        // The built-in keymap reaches 10 with MOD+0, as Hyprland's does.
        let defaults = load("").unwrap();
        assert_eq!(
            bind_for(&defaults, MOD_LOGO, "0"),
            Some(&Action::Workspace(9))
        );
    }
}

#[test]
fn the_module_exposes_its_functions_and_namespaces() {
    // A missing entry here shows up in a config as "could not call a nil
    // value", which says nothing about which name was wrong.
    use crate::lua::{config, vm};
    let mut lua = vm::build();
    for name in [
        "keys",
        "hold",
        "gestures",
        "monitors",
        "scratchpads",
        "action",
        "on",
        "spawn",
        "workspace",
        "workspaces",
    ] {
        let src = format!("if oxin.{name} == nil then error('oxin.{name} is missing') end");
        config::load_all(
            &mut lua,
            Some((std::path::Path::new("probe.lua"), src.as_bytes().to_vec())),
            &[],
        )
        .unwrap_or_else(|e| panic!("{e}"));
    }
}

#[test]
fn the_shipped_example_config_loads() {
    // A broken example is worse than none: it is the first thing anyone copies.
    use crate::lua::{config, vm};
    let source = include_bytes!("../../init.lua.example");
    let mut lua = vm::build();
    let finished = config::load_all(
        &mut lua,
        Some((std::path::Path::new("init.lua.example"), source.to_vec())),
        &[],
    )
    .unwrap_or_else(|e| panic!("the shipped example must load: {e}"));
    // It writes out the default keymap explicitly, so the result should match
    // the built-ins rather than adding to them.
    assert!(
        finished.config.binds.len() >= 30,
        "{}",
        finished.config.binds.len()
    );
}

// ---------------------------------------------------------------------------
// Plugins
// ---------------------------------------------------------------------------

mod plugins {
    use std::fs;
    use std::path::{Path, PathBuf};

    use crate::config::names::keysym_from_name;
    use crate::config::{Action, MOD_LOGO};
    use crate::lua::{config, plugins, vm};

    /// Build a runtimepath root on disk and return it.
    fn root(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("0xin-plug-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for (rel, body) in files {
            let path = dir.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        dir
    }

    fn bind(cfg: &crate::config::Config, name: &str) -> Option<Action> {
        let sym = keysym_from_name(name)?;
        cfg.binds
            .iter()
            .find(|b| b.mods == MOD_LOGO && b.keysym == sym)
            .map(|b| b.action.clone())
    }

    #[test]
    fn plugin_files_are_ordered_alphabetically_with_after_last() {
        let dir = root(
            "order",
            &[
                ("plugin/b.lua", ""),
                ("plugin/a.lua", ""),
                ("plugin/nested/z.lua", ""),
                ("after/plugin/late.lua", ""),
                ("pack/vendor/start/demo/plugin/p.lua", ""),
                ("lua/helper.lua", "return {}"),
            ],
        );
        let files = plugins::plugin_files(std::slice::from_ref(&dir));
        let names: Vec<String> = files
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec![
                // Packages join the path before the root's own plugin dir.
                "pack/vendor/start/demo/plugin/p.lua",
                // Alphabetical within a directory, files before subdirectories.
                "plugin/a.lua",
                "plugin/b.lua",
                "plugin/nested/z.lua",
                // `after` is always last.
                "after/plugin/late.lua",
            ],
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lua_directories_join_the_require_path_but_do_not_auto_run() {
        let dir = root(
            "luadir",
            &[("lua/helper.lua", "return {}"), ("plugin/p.lua", "")],
        );
        let path = plugins::lua_path(std::slice::from_ref(&dir));
        assert!(path.contains("lua/?.lua"), "{path}");
        assert!(path.contains("lua/?/init.lua"), "{path}");

        // The split that matters: `plugin/` runs, `lua/` only answers require.
        let files = plugins::plugin_files(std::slice::from_ref(&dir));
        assert!(
            files.iter().all(|f| !f.to_string_lossy().contains("/lua/")),
            "a lua/ file must never be auto-run: {files:?}",
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plugin_registers_and_after_overrides_it() {
        let dir = root(
            "override",
            &[
                (
                    "plugin/a.lua",
                    r#"oxin.keys["MOD+t"] = oxin.action.spawn("plugin")"#,
                ),
                (
                    "after/plugin/z.lua",
                    r#"oxin.keys["MOD+t"] = oxin.action.spawn("after")"#,
                ),
            ],
        );
        let files = plugins::plugin_files(std::slice::from_ref(&dir));
        let mut lua = vm::build();
        let finished = config::load_all(
            &mut lua,
            Some((
                Path::new("init.lua"),
                br#"oxin.keys["MOD+t"] = oxin.action.spawn("init")"#.to_vec(),
            )),
            &files,
        )
        .unwrap();

        // neovim's order: init.lua, then plugin/, then after/. So `after` wins,
        // which is exactly why it is the seam for overriding a plugin.
        assert_eq!(
            bind(&finished.config, "t"),
            Some(Action::Spawn("after".into())),
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_broken_plugin_does_not_stop_the_others() {
        // Deliberately unlike init.lua, where a raise is fatal to the load: a
        // plugin failing is one of several, and taking the compositor's whole
        // config down with it is worse than doing without it.
        let dir = root(
            "broken",
            &[
                ("plugin/a.lua", "oxin.gap = 11"),
                ("plugin/b.lua", "error('broken on purpose')"),
                ("plugin/c.lua", "oxin.corner_radius = 5"),
            ],
        );
        let files = plugins::plugin_files(std::slice::from_ref(&dir));
        let mut lua = vm::build();
        let finished = config::load_all(&mut lua, None, &files).unwrap();
        assert_eq!(finished.config.gap, 11, "the plugin before the failure");
        assert_eq!(finished.config.corner_radius, 5, "the one after it");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_root_is_not_an_error() {
        let missing = PathBuf::from("/nonexistent/0xin");
        assert!(plugins::plugin_files(std::slice::from_ref(&missing)).is_empty());
        assert!(plugins::lua_path(std::slice::from_ref(&missing)).is_empty());
    }

    #[test]
    fn the_watcher_sees_every_directory_a_config_can_load_from() {
        let dir = root(
            "watch",
            &[
                ("init.lua", ""),
                ("plugin/a.lua", ""),
                ("plugin/nested/b.lua", ""),
                ("after/plugin/c.lua", ""),
                ("lua/helper.lua", ""),
                ("pack/x/start/p/plugin/d.lua", ""),
            ],
        );
        let missing = PathBuf::from("/nonexistent/0xin");
        let dirs = plugins::watch_dirs(Some(&dir.join("init.lua")), &[missing, dir.clone()]);
        let rel: Vec<_> = dirs
            .iter()
            .map(|d| d.strip_prefix(&dir).unwrap().to_string_lossy().into_owned())
            .collect();
        // The config's directory is also a root: listed once, not twice.
        assert_eq!(
            rel,
            [
                "",
                "plugin",
                "plugin/nested",
                "after/plugin",
                "lua",
                "pack/x/start/p/plugin",
            ],
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_runtimepath_is_a_list_not_a_single_directory() {
        // A path with one element is still a path; growing one later would be
        // a config break, so the shape is here from the start.
        let roots = plugins::runtimepath();
        assert!(roots.len() >= 2, "{roots:?}");
        assert!(roots[0].starts_with("/etc"), "system root first: {roots:?}");
    }
}
