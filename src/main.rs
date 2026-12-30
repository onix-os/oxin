//! 0xin — a dynamic tiling Wayland compositor on wlroots.
//!
//! `main()` brings up the wlroots backend, renderer, scene graph and every
//! protocol global, then wires their signals to the handlers in the other
//! modules and blocks in the event loop. Everything else — tiling policy,
//! per-protocol lifecycle handling — lives in its own module; this file is
//! just the setup and wiring.

// The bindgen output is C-shaped; silence Rust's naming lints for that module.
mod wlr {
    #![allow(
        non_upper_case_globals,
        non_camel_case_types,
        non_snake_case,
        dead_code,
        unnecessary_transmutes,
        clippy::all
    )]
    include!(concat!(env!("OUT_DIR"), "/wlr_bindings.rs"));
}

mod anim;
mod border;
mod config;
mod config_watch;
mod control;
mod cursor;
mod decoration;
mod dnd;
mod events;
mod input;
mod keybindings;
mod later;
mod layer_shell;
mod layout;
mod libinput;
mod lua;
mod monitors;
mod output;
mod output_power;
mod reload;
mod remote_access;
mod render;
mod sandbox;
mod scene;
mod scratchpad;
mod seat;
mod session_env;
mod session_lock;
mod shortcuts_inhibit;
mod state;
mod text_input;
mod tile_drag;
mod tile_resize;
mod tiling;
mod toplevel;
mod touch;
mod touchpad;
mod wallpaper;
mod window;
mod window_capture;
mod wl;
mod workspaces;
mod xdg_shell;
mod xwayland;

use input::handle_new_input;
use layer_shell::handle_new_layer_surface;
use lua::link::LuaLink;
use output::{handle_new_output, handle_session_active};
use state::{GrabMode, Server, Workspaces};
use std::collections::HashMap;
use std::env;
use std::ffi::CStr;
use std::os::raw::c_void;
use std::process::Command;
use std::ptr;
use toplevel::{handle_keyboard_focus_change, handle_new_toplevel};

/// SIGINT/SIGTERM end the session cleanly: delivered through the event
/// loop's signalfd, so the handler is ordinary code, not a signal handler.
/// The kernel reaps the clients we spawn, which we never wait() for.
unsafe fn setup_signals(event_loop: *mut wlr::wl_event_loop, display: *mut wlr::wl_display) {
    unsafe extern "C" fn terminate(
        _signal: std::os::raw::c_int,
        data: *mut c_void,
    ) -> std::os::raw::c_int {
        wlr::wl_display_terminate(data as *mut wlr::wl_display);
        0
    }
    for signal in [wlr::SIGINT, wlr::SIGTERM] {
        wlr::wl_event_loop_add_signal(
            event_loop,
            signal as i32,
            Some(terminate),
            display as *mut c_void,
        );
    }
    // SA_NOCLDWAIT reaps them, with SIGCHLD left at its default. Ignoring
    // SIGCHLD would reap them as well, but an ignored signal survives exec
    // and a flag doesn't: Xwayland, which wlroots starts, waits for the
    // xkbcomp it runs to compile keymaps, and with SIGCHLD ignored that wait
    // fails and Xwayland gives up (dwl reaps by hand for the same reason).
    let mut action = std::mem::MaybeUninit::<wlr::sigaction>::zeroed().assume_init();
    action.sa_flags = wlr::SA_NOCLDWAIT as std::os::raw::c_int;
    wlr::sigemptyset(&mut action.sa_mask);
    wlr::sigaction(wlr::SIGCHLD as i32, &action, ptr::null_mut());
}

fn main() {
    // Answered before anything else is touched. A version query must not need a
    // seat, a GPU or a display — `0xin --version` used to fall through to the
    // compositor proper and die with a libseat error, which left a script no way
    // to ask what is installed before comparing it against the latest release.
    if let Some(flag) = env::args().nth(1) {
        if flag == "--version" || flag == "-V" {
            println!("0xin {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        if flag == "--help" || flag == "-h" {
            println!(
                "0xin — a dynamic tiling Wayland compositor.\n\n\
                 usage: 0xin [--version|-V] [--help|-h]\n\n\
                 Runtime control (reload, quit, wallpaper, workspaces, rotate, headless\n\
                 outputs) goes through `0xinctl`, not flags on this binary."
            );
            return;
        }
    }

    unsafe {
        // Debug verbosity, to stderr.
        wlr::wlr_log_init(wlr::wlr_log_importance_WLR_DEBUG, None);

        // The display owns the event loop and (later) the client socket.
        let display = wlr::wl_display_create();
        let event_loop = wlr::wl_display_get_event_loop(display);

        // Quit gracefully on Ctrl-C / SIGTERM (via the loop's signalfd).
        setup_signals(event_loop, display);

        // Autocreate picks a backend from the environment: a nested Wayland
        // window when we're inside a session, or DRM/KMS on a bare TTY. On DRM it
        // also sets up a login session (libseat); we capture it for VT switching.
        // It stays NULL for the nested backend, which has no session.
        let mut session: *mut wlr::wlr_session = ptr::null_mut();
        let backend = wlr::wlr_backend_autocreate(event_loop, &mut session);
        assert!(!backend.is_null(), "failed to create wlr_backend");
        // A headless backend next to the real one, with no outputs until
        // `0xinctl headless-output add` asks: a virtual monitor that only a
        // remote viewer sees. Added before the renderer, like sway does.
        if output::headless_ensure(backend, event_loop) {
            eprintln!("0xin: headless backend ready for virtual outputs");
        }

        let renderer = wlr::wlr_renderer_autocreate(backend);
        assert!(!renderer.is_null(), "failed to create wlr_renderer");

        let allocator = wlr::wlr_allocator_autocreate(backend, renderer);
        assert!(!allocator.is_null(), "failed to create wlr_allocator");

        // Sandboxed apps (Flatpaks) see only some of what follows.
        sandbox::setup(display);

        // Buffer-factory globals: wl_shm + linux-dmabuf. Clients need these to
        // hand us pixel buffers; without them no app can show anything.
        wlr::wlr_renderer_init_wl_display(renderer, display);

        // Core client-facing globals: surfaces/regions, subsurfaces, clipboard.
        let compositor = wlr::wlr_compositor_create(display, 6, renderer);
        wlr::wlr_subcompositor_create(display);
        wlr::wlr_data_device_manager_create(display);
        // Middle-click paste. The seat already confirms a client's request
        // to own the primary selection (src/seat.rs); without this
        // global no client could make one.
        wlr::wlr_primary_selection_v1_device_manager_create(display);
        // Fractional-scale clients use a viewport to submit integer-sized
        // buffers for a non-integer logical output scale (2.4 on the FP5).
        // The scene graph applies viewport source/destination state and sends
        // each visible surface its preferred fractional scale.
        wlr::wlr_viewporter_create(display);
        wlr::wlr_fractional_scale_manager_v1_create(display, 1);
        // Touchpad swipe/pinch/hold for clients (a browser's pinch-to-zoom).
        // wlroots forwards nothing on its own: src/touchpad.rs sends through
        // this global any gesture the config doesn't claim.
        let pointer_gestures = wlr::wlr_pointer_gestures_v1_create(display);

        // Create the seat (wl_seat global). We wire input devices into it below.
        let seat = seat::create(display);

        // The scene graph holds everything that gets drawn; the output layout
        // arranges outputs in space. Attaching them lets the scene keep each
        // scene-output positioned to match its layout slot.
        let scene = wlr::wlr_scene_create();
        let output_layout = wlr::wlr_output_layout_create(display);
        let scene_layout = wlr::wlr_scene_attach_output_layout(scene, output_layout);

        // Ordered z-layers for the scene: each is a direct child of the scene
        // root, and creation order is paint order (later = on top). Layer-shell
        // surfaces (bars, panels, wallpaper) slot in around our own content.
        let tree_bg_fallback = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        let tree_layer_bg = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        let tree_layer_bottom = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        let tree_normal = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        // Floating windows paint over tiled ones but under bars (layer top).
        let tree_floating = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        let tree_layer_top = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        // Fullscreen windows paint over bars (layer top) but under overlay.
        let tree_fullscreen = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        // Special workspaces over all of that, still under overlay.
        let tree_special_dim = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        let tree_special_normal = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        let tree_special_floating = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        // An output's bars while its special workspace is open: over that,
        // under its fullscreen windows.
        let tree_special_top = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        let tree_special_fullscreen = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        // X11 apps' menus and tooltips (`xwayland`), over any window they
        // open from, a fullscreen game's included.
        let tree_x11_popups = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        let tree_layer_overlay = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        // What an app drags (`dnd`) shows over everything, bar the lock.
        let tree_drag_icons = wlr::wlr_scene_tree_create(&mut (*scene).tree);
        // Always last: compositor fallback + ext-session-lock surfaces must
        // cover applications and every shell layer while the session is locked.
        let tree_session_lock = wlr::wlr_scene_tree_create(&mut (*scene).tree);

        // Cursor over the layout; its events are routed through scene
        // hit-testing to the seat (src/cursor.rs). Pointer devices get
        // attached in new_input.
        let cursor = cursor::setup(output_layout, scene, seat, event_loop);
        // Drag-and-drop between and within apps: a browser tab, a file.
        dnd::setup(cursor, tree_drag_icons);

        // Load user config (modifier, gap, background, keybindings). Falls back
        // to built-in defaults; `OXIN_MOD=alt` overrides the modifier for
        // nested dev (a nesting host like Hyprland grabs Super-chords before us).
        // Read `init.lua`. A config that cannot be loaded is reported and the
        // built-in defaults are used instead — 0xin always starts, because a
        // compositor that refuses to is a black screen with nowhere to read
        // the error.
        let lua_session = lua::session::start();
        let config = lua_session.config;
        let (mut lua_vm, mut lua_registry) = (lua_session.vm, lua_session.registry);

        // `server` lives for the whole of main(), which blocks in wl_display_run
        // below, so the pointer listeners get as userdata stays valid.
        let monitor_layout = config.monitor_layout;
        let mut server = Server {
            display,
            session,
            scene,
            output_layout,
            scene_layout,
            seat,
            cursor,
            renderer,
            allocator,
            own_render: render::OwnRenderer::new(renderer),
            tree_bg_fallback,
            tree_layer_bg,
            tree_layer_bottom,
            tree_normal,
            tree_floating,
            tree_layer_top,
            tree_fullscreen,
            tree_special_dim,
            tree_special_normal,
            tree_special_floating,
            tree_special_top,
            tree_special_fullscreen,
            tree_x11_popups,
            tree_layer_overlay,
            tree_session_lock,
            layers: Vec::new(),
            lock_surfaces: Vec::new(),
            locked: false,
            active_lock: std::ptr::null_mut(),
            lock_new_surface_listener: std::ptr::null_mut(),
            lock_unlock_listener: std::ptr::null_mut(),
            lock_destroy_listener: std::ptr::null_mut(),
            // None until the first output arrives and asks for one: like
            // Hyprland's, workspaces are made on demand (src/workspaces.rs).
            workspaces: Workspaces::default(),
            remembered_workspace: HashMap::new(),
            outputs: Vec::new(),
            config,
            lua: LuaLink::disabled(),
            event_loop,
            backend,
            hold_source: std::ptr::null_mut(),
            held_keysym: 0,
            held_modifiers: 0,
            held_action: None,
            control_listener: None,
            control_path: None,
            event_listener: None,
            event_path: None,
            event_subscribers: Vec::new(),
            watch_fd: None,
            watch_timer: std::ptr::null_mut(),
            wallpaper: Default::default(),
            monitor_layout,
            keyboard_visible: false,
            grab: GrabMode::None,
            grab_tl: std::ptr::null_mut(),
            grab_cx: 0.0,
            grab_cy: 0.0,
            grab_x: 0,
            grab_y: 0,
            grab_w: 0,
            grab_h: 0,
            focused_tl: std::ptr::null_mut(),
            scratchpad_hidden: Vec::new(),
            scratchpad_spawning: Vec::new(),
            later: ptr::null_mut(),
            xwayland: ptr::null_mut(),
            window_list: ptr::null_mut(),
            shortcuts_inhibit: std::ptr::null_mut(),
            pass_keys_reported: false,
            closing: Vec::new(),
            slides: Vec::new(),
            tile_resize: state::TileResizeGrab::default(),
            drag_preview: std::ptr::null_mut(),
        };
        // The VM and its registry are `main` locals, not `Server` fields:
        // `Server`'s address is every listener's userdata, and every handler
        // rebuilds `&mut Server` from it, so a `lua.enter(...)` borrow through
        // a field would invalidate that pointer's provenance. Three disjoint
        // allocations, and `Server` holds only raw pointers to two of them.
        // SAFETY: both are `main` locals held across `wl_display_run` below,
        // so they outlive every use of the link.
        server.lua = LuaLink::new(&mut lua_vm as *mut _, &mut lua_registry as *mut _);

        let server_ptr = &mut server as *mut Server as *mut c_void;
        // What handlers wlroots calls in the middle of our own code leave for
        // once the current event is done.
        let later = later::new(server_ptr as *mut Server, server.event_loop);
        server.later = later;
        // Focused clients use the standard text-input-v3 protocol to request
        // whichever OSK the profile configured (wvkbd today, replaceable later).
        text_input::setup(display, seat, later);
        // On-screen keyboards (e.g. wvkbd) and remote-desktop servers create
        // virtual keyboards for this seat. Their keys go to seat focus, and
        // trigger bindings only with `oxin.virtual_keyboard_binds`.
        seat::setup_virtual_keyboards(display, server_ptr as *mut Server);
        // keyboard-shortcuts-inhibit-v1: a remote-desktop viewer or VM window
        // asks for every key while focused (`oxin.action.pass_keys` is the
        // way back out).
        server.shortcuts_inhibit = shortcuts_inhibit::setup(display, server_ptr);
        wl::listen(
            &mut (*backend).events.new_output,
            handle_new_output,
            server_ptr,
        );
        wl::listen(
            &mut (*backend).events.new_input,
            handle_new_input,
            server_ptr,
        );
        // From here clicks, taps and hovers move the policy's focus too, and
        // pointer grabs and gestures run (input::click_focus, grab_button,
        // gesture, double_tap).
        cursor::connect(cursor, server_ptr as *mut Server);
        cursor::set_focus_follows_mouse(cursor, server.config.focus_follows_mouse);
        cursor::set_touchpad(cursor, &server.config.touchpad);
        // Before anything is started, so apps get the same cursor theme.
        cursor::set_theme(
            cursor,
            server.config.cursor_theme.as_deref(),
            server.config.cursor_size,
        );
        cursor::set_hide_after(cursor, server.config.cursor_hide_after);
        // Border colors follow keyboard focus, whichever way it moves. Never
        // removed: the seat lives as long as the process (wl_display_destroy
        // is skipped at exit, see the end of main).
        wl::listen(
            &mut (*seat).keyboard_state.events.focus_change,
            handle_keyboard_focus_change,
            later as *mut c_void,
        );
        cursor::set_gestures(
            cursor,
            server.config.gesture_mask(),
            server.config.virtual_keyboard_height,
        );
        // Touchpad gestures no binding claims go to the focused client.
        touchpad::set_global(cursor, pointer_gestures);
        // Repaint outputs when we regain the VT (no-op when nested / no session).
        if !session.is_null() {
            wl::listen(
                &mut (*session).events.active,
                handle_session_active,
                server_ptr,
            );
        }

        // ext-session-lock-v1: a locker receives exclusive input and renders
        // above the compositor-owned opaque fallback on every output.
        session_lock::setup(display, server_ptr);

        // xdg-shell: the xdg_wm_base global apps bind to create windows. We hook
        // its new_toplevel signal so each app window enters our scene graph.
        let xdg_shell = wlr::wlr_xdg_shell_create(display, 6);
        wl::listen(
            &mut (*xdg_shell).events.new_toplevel,
            handle_new_toplevel,
            server_ptr,
        );
        xdg_shell::setup_popups(xdg_shell, output_layout);

        // xdg-decoration: force server-side mode on every toplevel so clients
        // skip drawing their own CSD title bar. We draw nothing in its place.
        decoration::setup(display);

        // wlr-layer-shell-unstable-v1: the global bars/panels/wallpaper (e.g.
        // quickshell, hyprpaper) bind to place themselves in a z-layer above
        // or below our app windows. Version 5 adds set_exclusive_edge; we
        // don't act on it (arrange_layers treats exclusive zones uniformly),
        // but wlroots handles that request at the wire level regardless, and
        // some clients (hyprpaper) refuse to bind below v5.
        let layer_shell = wlr::wlr_layer_shell_v1_create(display, 5);
        wl::listen(
            &mut (*layer_shell).events.new_surface,
            handle_new_layer_surface,
            server_ptr,
        );

        // wlr-output-power-management-unstable-v1: lets a client (e.g.
        // patin-lock) request a real DPMS on/off per output, distinct from
        // the opaque lock-fallback cover. wlroots handles the wire protocol;
        // we just apply the on/off it reports (src/output_power.rs).
        output_power::setup(display, server_ptr);

        // wlr-screencopy-unstable-v1: lets clients (grim, wf-recorder) capture
        // our own composited output. wlroots does all the work internally
        // once the global exists — no signals to hook on our side.
        wlr::wlr_screencopy_manager_v1_create(display);

        // cursor-shape-v1: a client names the pointer it wants over its
        // surfaces ("default", "pointer", "text") and we draw it from our own
        // cursor theme. Some clients (morf, slurp) set one only this way.
        let cursor_shape = wlr::wlr_cursor_shape_manager_v1_create(display, 1);
        cursor::listen_cursor_shape(cursor, cursor_shape);

        // For programs that drive the session from outside — a remote-desktop
        // server, a clipboard manager, wl-clipboard: a virtual pointer, the
        // clipboard without focus (data-control), and ext-image-copy-capture.
        remote_access::setup(display, cursor);
        // And of one window at a time, which needs the windows listed.
        server.window_list = window_capture::setup(&server);

        // xdg-output: without this, screenshot tools can't learn each
        // output's logical position/size (grim fails with a 0x0 capture) —
        // wlroots tracks it automatically from our existing output_layout.
        wlr::wlr_xdg_output_manager_v1_create(display, output_layout);

        // Open the Unix socket clients connect through (e.g. "wayland-2").
        let socket_ptr = wlr::wl_display_add_socket_auto(display);
        assert!(!socket_ptr.is_null(), "failed to open a Wayland socket");
        let socket = CStr::from_ptr(socket_ptr).to_str().unwrap().to_owned();

        assert!(wlr::wlr_backend_start(backend), "failed to start backend");
        eprintln!("0xin: socket ready — WAYLAND_DISPLAY={socket}");

        // Clients we spawn should talk to *us*, not the host compositor. (Our
        // own backend already connected to the host before this point.)
        env::set_var("WAYLAND_DISPLAY", &socket);
        session_env::name_desktop();
        // X11 apps too: an X display of our own, DISPLAY naming it.
        xwayland::setup(&mut server, server_ptr as *mut Server, display, compositor);
        // And what D-Bus and systemd start (the portals screen sharing goes
        // through), when this is the session.
        session_env::pass_on(!session.is_null());

        if let Err(error) = control::setup(&mut server, event_loop, server_ptr) {
            eprintln!("0xin: control socket disabled: {error}");
        }
        if let Err(error) = events::setup(&mut server, event_loop, server_ptr) {
            eprintln!("0xin: events socket disabled: {error}");
        }
        // Saving init.lua (or a plugin) reloads it. Losing this only loses the
        // convenience; `0xinctl reload` still works.
        if let Err(error) = config_watch::setup(&mut server, event_loop, server_ptr) {
            eprintln!("0xin: config watcher disabled: {error}");
        }

        // Declarative session startup: the config's `on.startup` handlers,
        // run after the socket exists and the control socket is up, so
        // anything they launch can connect to us.
        lua::run_startup(&mut server);

        // `cargo nested -- <cmd> [args…]` auto-spawns a test client against us.
        let mut args = env::args().skip(1);
        if let Some(program) = args.next() {
            let mut command = Command::new(&program);
            command.args(args);
            keybindings::reset_signals(&mut command);
            match command.spawn() {
                Ok(_) => println!("0xin: spawned client `{program}`"),
                Err(e) => eprintln!("0xin: failed to spawn `{program}`: {e}"),
            }
        }

        eprintln!("0xin: entering event loop (Ctrl-C to quit)");
        wlr::wl_display_run(display);

        // Xwayland first, as dwl does: its windows go like any client's, and
        // the X server doesn't outlive us.
        let x = std::mem::replace(&mut server.xwayland, ptr::null_mut());
        xwayland::destroy(x);

        // Disconnect clients cleanly (this fires our per-window destroy
        // handlers). We intentionally skip wl_display_destroy: tearing down
        // wlroots globals trips internal asserts about global listeners we
        // don't unregister, and the OS reclaims everything on process exit.
        wlr::wl_display_destroy_clients(display);
        control::cleanup(&server);
        events::cleanup(&server);
        eprintln!("0xin: shut down");
    }
}
