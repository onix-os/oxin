//! Output (monitor) lifecycle: creation, destroy, VT-resume repaint, framing.

use crate::session_lock;
use crate::state::*;
use crate::tiling::{arrange_layers, refresh};
use crate::wallpaper;
use crate::workspaces;
use crate::{scene, wl, wlr};
use std::ffi::CStr;
use std::mem::MaybeUninit;
use std::os::raw::c_void;
use std::ptr;
use std::time::{Duration, Instant};

/// How dark what an output shows gets while its special workspace is open
/// over it: the dim rect's alpha.
const SPECIAL_DIM: f32 = 0.3;

/// The connector name (e.g. "eDP-1", "HDMI-A-1").
unsafe fn output_name(output: *mut wlr::wlr_output) -> String {
    CStr::from_ptr((*output).name)
        .to_string_lossy()
        .into_owned()
}

/// Commit a change to `output`: `change` fills in the new state.
unsafe fn commit(output: *mut wlr::wlr_output, change: impl FnOnce(*mut wlr::wlr_output_state)) {
    let mut state = MaybeUninit::<wlr::wlr_output_state>::uninit();
    wlr::wlr_output_state_init(state.as_mut_ptr());
    change(state.as_mut_ptr());
    wlr::wlr_output_commit_state(output, state.as_ptr());
    wlr::wlr_output_state_finish(state.as_mut_ptr());
}

/// Turn the output on at `scale`, in its preferred mode. Windowed backends
/// (nested Wayland/X11) have no modes; only real displays do.
unsafe fn enable(output: *mut wlr::wlr_output, scale: f32) {
    commit(output, |state| {
        wlr::wlr_output_state_set_enabled(state, true);
        let mode = wlr::wlr_output_preferred_mode(output);
        if !mode.is_null() {
            wlr::wlr_output_state_set_mode(state, mode);
        }
        wlr::wlr_output_state_set_scale(state, scale);
    });
}

/// Turn the display on or off (DPMS), leaving mode and scale alone.
pub(crate) unsafe fn set_powered(output: *mut wlr::wlr_output, on: bool) {
    commit(output, |state| wlr::wlr_output_state_set_enabled(state, on));
}

/// Rotate/flip: `transform` is a `WL_OUTPUT_TRANSFORM_*` value. For 90/270
/// the output's width and height swap, which the layout box picks up.
unsafe fn set_transform(output: *mut wlr::wlr_output, transform: u32) {
    commit(output, |state| {
        wlr::wlr_output_state_set_transform(state, transform)
    });
}

/// The output's box in layout coordinates: x, y, width, height.
pub(crate) unsafe fn layout_box(
    server: &Server,
    output: *mut wlr::wlr_output,
) -> (i32, i32, i32, i32) {
    let mut b = MaybeUninit::<wlr::wlr_box>::zeroed();
    wlr::wlr_output_layout_get_box(server.output_layout, output, b.as_mut_ptr());
    let b = b.assume_init();
    (b.x, b.y, b.width, b.height)
}

/// The backend produced an output (a monitor, or a window when nested).
pub(crate) unsafe extern "C" fn handle_new_output(userdata: *mut c_void, data: *mut c_void) {
    let (_held, server) = Server::enter(userdata as *mut Server);
    let output = data as *mut wlr::wlr_output;

    // Give the output our renderer + allocator so it can produce buffers.
    wlr::wlr_output_init_render(output, server.allocator, server.renderer);

    // An `oxin.monitors` entry for this connector name (e.g. "HDMI-A-1")
    // gives it a scale; where it goes is `monitors::arrange`'s, below.
    let name = output_name(output);
    let monitor_cfg = server
        .config
        .monitors
        .iter()
        .find(|m| m.name == name)
        .cloned();
    let scale = monitor_cfg.as_ref().map_or(1.0, |m| m.scale);

    enable(output, scale);

    // Into the layout for now to the right of the others, and tie that
    // layout slot to a scene output so the scene knows where this output
    // sits and what to repaint. `monitors::arrange` moves it to its place
    // once it is in the list.
    let layout_output = wlr::wlr_output_layout_add_auto(server.output_layout, output);
    let scene_output = wlr::wlr_scene_output_create(server.scene, output);
    wlr::wlr_scene_output_layout_add_output(server.scene_layout, layout_output, scene_output);

    // Read this output's box (position + size) in layout coords for tiling.
    let (x, y, w, h) = layout_box(server, output);

    // Background node for this output, placed at its layout origin.
    let (r, g, b) = server.config.background;
    let background = scene::add_rect(
        server.tree_bg_fallback,
        x,
        y,
        (*output).width,
        (*output).height,
        [r, g, b, 1.0],
    );
    // Off until the output's special workspace opens.
    let dim = scene::add_rect(
        server.tree_special_dim,
        x,
        y,
        w,
        h,
        [0.0, 0.0, 0.0, SPECIAL_DIM],
    );
    scene::set_rect_enabled(dim, false);
    // Phone profiles opt into a small compositor-owned handle. Its larger
    // invisible touch target is in src/touch.rs.
    let gesture_handle = if server.config.has_keyboard_handle() {
        add_gesture_handle(server, x, y, w, h)
    } else {
        ptr::null_mut()
    };

    // Render through the scene on every frame. The frame callback needs to find
    // this output (for repaint_frames), so hand it a heap FrameCtx. Track the
    // frame + destroy listeners so we can remove them when the output dies.
    let frame_ctx = Box::into_raw(Box::new(FrameCtx {
        server: userdata as *mut Server,
        scene_output,
        wlr_output: output,
        presented: std::cell::Cell::new(None),
    }));
    let frame_listener = wl::listen(
        &mut (*output).events.frame,
        handle_frame,
        frame_ctx as *mut c_void,
    );
    let present_listener = wl::listen(
        &mut (*output).events.present,
        handle_present,
        frame_ctx as *mut c_void,
    );
    let destroy_listener = wl::listen(
        &mut (*output).events.destroy,
        handle_output_destroy,
        userdata,
    );

    server.outputs.push(Output {
        wlr_output: output,
        name: name.clone(),
        x,
        y,
        w,
        h,
        transform: 0,
        // No layer surfaces yet; usable area starts as the full box.
        ux: x,
        uy: y,
        uw: w,
        uh: h,
        // Chosen by `output_connected` below, which needs this output in the
        // list to hand workspaces to it.
        workspace: usize::MAX,
        special_shown: false,
        dim,
        frame_listener,
        present_listener,
        destroy_listener,
        background,
        // Made in the background, once it is in the list (below).
        wallpaper: ptr::null_mut(),
        gesture_handle,
        lock_fallback: std::ptr::null_mut(),
        frame_ctx,
        repaint_frames: REPAINT_FRAMES,
    });
    let idx = server.outputs.len() - 1;
    workspaces::output_connected(server, idx);
    if server.locked {
        session_lock::ensure_output_fallback(server, idx);
    }

    // Any layer surface that arrived before an output existed is pending (see
    // layer_shell.rs) — either because it had no output request at all, or
    // because it named this exact output before we started tracking it.
    // Attach the pending ones now and (re-)arrange every layer targeting this
    // output, so tiling below accounts for their exclusive zones.
    for &ls in &server.layers {
        if (*ls).wlr_output.is_null() {
            (*ls).wlr_output = output;
            (*(*ls).wlr_layer_surface).output = output;
        }
    }
    arrange_layers(server, idx);
    crate::monitors::arrange(server);
    // The background colour shows until the picture for this output is
    // ready; the others are made again too, and look the same.
    wallpaper::request(server);

    refresh(server); // tile any windows already belonging to this workspace
                     // The first output after none at all (startup, or every monitor having
                     // been unplugged): keyboard focus has nowhere else to come from.
    if server.outputs.len() == 1 {
        let ws = server.outputs[idx].workspace;
        workspaces::focus_windows_of(server, ws);
    }

    // Kick the first paint via a scheduled frame rather than rendering now: the
    // output may not be ready this instant (esp. on VT resume). The frame handler
    // forces a full repaint for the first few frames, so idle windows reappear.
    wlr::wlr_output_schedule_frame(output);

    let o = &server.outputs[idx];
    eprintln!(
        "0xin: output {name} online @ {},{} {}x{} — workspace {}",
        o.x,
        o.y,
        o.w,
        o.h,
        o.workspace + 1
    );
    crate::events::emit(server, "monitoradded", &name);
}

/// An output was removed (monitor unplugged, or logind disabled the seat on a VT
/// switch). Its workspaces go to the first remaining output (or wait for the
/// next one), the cursor and keyboard focus follow, as in Hyprland. Remove
/// its listeners + background before wlroots finishes it (else it asserts a
/// non-empty frame listener list), then drop it from our list.
unsafe extern "C" fn handle_output_destroy(userdata: *mut c_void, data: *mut c_void) {
    let output = data as *mut wlr::wlr_output;
    // Its bars and wallpaper go with it. A layer surface belongs to one
    // output for life, and the protocol's `closed` is for exactly this: the
    // client makes a new one for whichever output it wants next. Kept, they
    // would hold a pointer to this output, which a monitor plugged in later
    // can be given again. Each one's unmap and destroy handlers untrack it,
    // borrowing the `Server` as wlroots runs them, so it isn't held here.
    let closing: Vec<*mut LayerSurface> = Server::with(userdata as *mut Server, |server| {
        server
            .layers
            .iter()
            .copied()
            .filter(|&l| (*l).wlr_output == output)
            .collect()
    });
    for l in closing {
        wlr::wlr_layer_surface_v1_destroy((*l).wlr_layer_surface);
    }
    let (_held, server) = Server::enter(userdata as *mut Server);
    let Some(pos) = server.outputs.iter().position(|o| o.wlr_output == output) else {
        return;
    };
    workspaces::output_disconnecting(server, pos);
    let o = &server.outputs[pos];
    // Remove the frame and present listeners first (so no more callbacks),
    // then it's safe to free the FrameCtx they referenced.
    wl::remove(o.frame_listener);
    wl::remove(o.present_listener);
    wl::remove(o.destroy_listener);
    scene::destroy_rect(o.background);
    scene::destroy_rect(o.dim);
    if !o.wallpaper.is_null() {
        scene::destroy_image(o.wallpaper);
    }
    if !o.gesture_handle.is_null() {
        scene::destroy_rect(o.gesture_handle);
    }
    if !o.lock_fallback.is_null() {
        scene::destroy_rect(o.lock_fallback);
    }
    let frame_ctx = o.frame_ctx;
    let name = std::mem::take(&mut server.outputs[pos].name);
    server.outputs.remove(pos);
    drop(Box::from_raw(frame_ctx));
    // The ones after it in the chain close up.
    crate::monitors::arrange(server);
    refresh(server);
    if server.outputs.is_empty() {
        if !server.locked {
            wlr::wlr_seat_keyboard_clear_focus(server.seat);
        }
    } else {
        // The first remaining output took the workspaces; the cursor goes to
        // its middle, which makes it the focused output.
        workspaces::warp_to(server, 0);
        let ws = server.outputs[0].workspace;
        workspaces::focus_windows_of(server, ws);
    }
    eprintln!(
        "0xin: output {name} removed — {} left",
        server.outputs.len()
    );
    crate::events::emit(server, "monitorremoved", &name);
}

/// The session became active or inactive (VT switch away and back).
/// On a VT switch the outputs aren't destroyed — they're re-modeset to black —
/// and idle clients never redraw, so on regaining the VT we schedule a frame on
/// each output to force a full repaint (the post-modeset swapchain is fresh, so
/// the scene paints everything, not just damaged regions).
pub(crate) unsafe extern "C" fn handle_session_active(userdata: *mut c_void, _data: *mut c_void) {
    let (_held, server) = Server::enter(userdata as *mut Server);
    if server.session.is_null() || !(*server.session).active {
        eprintln!("0xin: session inactive (VT switched away)");
        return;
    }
    // Rebuild every window's scene node. After the outputs are torn down and
    // recreated on a VT switch, the original scene nodes stop presenting their
    // surfaces (the client still has a valid buffer — confirmed — but the node
    // never draws it). Recreating the node, exactly like a freshly-mapped
    // window, makes it present the surface's current buffer again. Hidden
    // scratchpads too: they are on no workspace, but their trees went stale
    // all the same.
    crate::anim::drop_all(server);
    let windows: Vec<*mut Toplevel> = server
        .workspaces
        .values()
        .flat_map(|ws| ws.windows.iter().copied())
        .chain(server.scratchpad_hidden.iter().copied())
        .collect();
    for tl in windows {
        // Its open menus would be left pointing into the tree destroyed
        // here (see `close_popups`); the app reopens one when asked.
        crate::xdg_shell::close_popups((*(*tl).xdg_toplevel).base);
        crate::scene::destroy_tree((*tl).scene_tree);
        // Rebuild into the layer matching the window's state, so a
        // fullscreen window comes back above the bars (and a floating
        // one above the tiles), not under them.
        let tree = crate::toplevel::layer(server, tl);
        (*tl).scene_tree = crate::xdg_shell::add_toplevel_tree(tree, (*tl).xdg_toplevel);
        // A fresh tree starts at 0,0: nothing to glide from.
        crate::anim::forget(tl);
        // The fresh tree's wlroots listeners now sit behind ours; masking
        // only works with ours last.
        crate::toplevel::reorder_listeners_after_scene_rebuild(tl);
        // refresh() skips floating windows, so restore their position
        // here (the fresh node starts at 0,0).
        if (*tl).floating && !(*tl).fullscreen {
            crate::scene::set_tree_position((*tl).scene_tree, (*tl).x, (*tl).y);
        }
    }
    // A fresh tree starts enabled, and refresh() below only shows and hides
    // windows on a workspace.
    for &tl in &server.scratchpad_hidden {
        crate::scene::set_tree_enabled((*tl).scene_tree, false);
    }

    // Re-tile (enable + position + size the fresh nodes) and arm a few forced
    // repaints per output so the rebuilt scene is presented once the output is
    // back (handle_frame only runs after the async resume modeset).
    refresh(server);
    for o in &mut server.outputs {
        o.repaint_frames = REPAINT_FRAMES;
        wlr::wlr_output_schedule_frame(o.wlr_output);
    }
    eprintln!(
        "0xin: session active — repainting {} output(s)",
        server.outputs.len()
    );
}

/// The output is ready for a new frame. For the
/// first few frames after the output comes up / the VT resumes, force a full
/// repaint (toggle the full-screen background to damage the whole output) so
/// idle windows — which generate no damage of their own — are re-presented.
unsafe extern "C" fn handle_frame(userdata: *mut c_void, _data: *mut c_void) {
    let ctx = &*(userdata as *mut FrameCtx);
    let (_held, server) = Server::enter(ctx.server);
    // Windows on their way somewhere move along first, to where they are
    // when this frame is seen.
    crate::anim::tick(server, frame_time(ctx.presented.get(), Instant::now()));
    if let Some(pos) = server
        .outputs
        .iter()
        .position(|o| o.wlr_output == ctx.wlr_output)
    {
        if server.outputs[pos].repaint_frames > 0 {
            let bg = server.outputs[pos].background;
            scene::set_rect_enabled(bg, false);
            scene::set_rect_enabled(bg, true);
            server.outputs[pos].repaint_frames -= 1;
            eprintln!(
                "0xin: forced repaint (output {}, {} left)",
                pos, server.outputs[pos].repaint_frames
            );
            crate::render::render_output(server, ctx.scene_output);
            // Keep the loop alive until we've forced the full set of repaints.
            if server.outputs[pos].repaint_frames > 0 {
                wlr::wlr_output_schedule_frame(ctx.wlr_output);
            }
            return;
        }
    }
    crate::render::render_output(server, ctx.scene_output);
}

/// The output showed a frame: note when, and its refresh period, for
/// `frame_time`. Only the output's own `FrameCtx` is touched, so the
/// `Server` isn't borrowed.
unsafe extern "C" fn handle_present(userdata: *mut c_void, data: *mut c_void) {
    let ctx = &*(userdata as *mut FrameCtx);
    let event = &*(data as *const wlr::wlr_output_event_present);
    if !event.presented {
        return;
    }
    // The backend's own prediction; else the mode's rate (mHz), which is
    // all the headless and nested backends give.
    let period = if event.refresh > 0 {
        Duration::from_nanos(event.refresh as u64)
    } else if (*ctx.wlr_output).refresh > 0 {
        Duration::from_nanos(1_000_000_000_000 / (*ctx.wlr_output).refresh as u64)
    } else {
        ctx.presented.set(None);
        return;
    };
    ctx.presented.set(Some((instant_of(&event.when), period)));
}

/// `ts`, a time on the monotonic clock, as an `Instant` (which on Linux is
/// that clock, but can't be made from it directly).
unsafe fn instant_of(ts: &wlr::timespec) -> Instant {
    let (now, mut cur) = (Instant::now(), MaybeUninit::<wlr::timespec>::zeroed());
    wlr::clock_gettime(wlr::CLOCK_MONOTONIC as _, cur.as_mut_ptr());
    let nanos = |t: &wlr::timespec| t.tv_sec as i128 * 1_000_000_000 + t.tv_nsec as i128;
    let ago = nanos(cur.assume_init_ref()) - nanos(ts);
    if ago >= 0 {
        now.checked_sub(Duration::from_nanos(ago as u64))
            .unwrap_or(now)
    } else {
        now + Duration::from_nanos((-ago) as u64)
    }
}

/// When a frame drawn at `now` will be seen: the next refresh after it,
/// counting on from the last frame the output showed (`presented`). Moving
/// animations to then rather than to `now` keeps their steps as even as
/// the refreshes, however late a frame event is handled. `now` when the
/// output hasn't shown one yet.
fn frame_time(presented: Option<(Instant, Duration)>, now: Instant) -> Instant {
    let Some((when, period)) = presented else {
        return now;
    };
    let period_ns = period.as_nanos();
    if period_ns == 0 {
        return now;
    }
    let refreshes = now.saturating_duration_since(when).as_nanos() / period_ns + 1;
    match u64::try_from(refreshes * period_ns) {
        Ok(ns) => when + Duration::from_nanos(ns),
        Err(_) => now,
    }
}

/// Size of the phone-profile gesture handle drawn at an output's bottom edge.
const HANDLE_W: i32 = 120;
const HANDLE_H: i32 = 5;

/// Where the handle sits on an output with this box: centred, 10px up.
fn gesture_handle_position(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    (x + (w - HANDLE_W) / 2, y + h - 10)
}

/// Draw the gesture handle for an output with this box.
unsafe fn add_gesture_handle(
    server: &Server,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> *mut wlr::wlr_scene_rect {
    let (hx, hy) = gesture_handle_position(x, y, w, h);
    scene::add_rect(
        server.tree_layer_overlay,
        hx,
        hy,
        HANDLE_W,
        HANDLE_H,
        [0.85, 0.85, 0.88, 1.0],
    )
}

/// Bring every output's background colour and gesture handle in line with
/// the config. Both are made once per output as it connects, so a config
/// reload that changes them has to come back here.
pub(crate) unsafe fn apply_config(server: &mut Server) {
    let (r, g, b) = server.config.background;
    let want_handle = server.config.has_keyboard_handle();
    for i in 0..server.outputs.len() {
        let o = &server.outputs[i];
        scene::set_rect_color(o.background, [r, g, b, 1.0]);
        if want_handle && o.gesture_handle.is_null() {
            let handle = add_gesture_handle(server, o.x, o.y, o.w, o.h);
            server.outputs[i].gesture_handle = handle;
        } else if !want_handle && !o.gesture_handle.is_null() {
            scene::destroy_rect(o.gesture_handle);
            server.outputs[i].gesture_handle = std::ptr::null_mut();
        }
        // An open keyboard lifts the handle by its configured height, which
        // may just have changed. `tiling::refresh` then snaps it to the
        // keyboard's real exclusive zone, as it does on every re-tile.
        let o = &server.outputs[i];
        if server.keyboard_visible && !o.gesture_handle.is_null() {
            let (hx, _) = gesture_handle_position(o.x, o.y, o.w, o.h);
            let hy = o.y + o.h - (server.config.virtual_keyboard_height + 8);
            scene::set_rect_position(o.gesture_handle, hx, hy);
        }
        wlr::wlr_output_schedule_frame(server.outputs[i].wlr_output);
    }
}

/// Rotate/flip an output at runtime — driven by `0xinctl rotate NAME
/// TRANSFORM` (`control.rs`), in turn driven by the phone's accelerometer
/// watcher script. `transform` is a raw WL_OUTPUT_TRANSFORM_* value.
pub(crate) unsafe fn rotate(server: &mut Server, name: &str, transform: u32) -> Result<(), String> {
    let idx = server
        .outputs
        .iter()
        .position(|o| output_name(o.wlr_output) == name)
        .ok_or_else(|| format!("no output named {name}"))?;

    if server.outputs[idx].transform == transform {
        return Ok(());
    }

    let wlr_output = server.outputs[idx].wlr_output;
    set_transform(wlr_output, transform);
    server.outputs[idx].transform = transform;

    // wlroots has the output's new size (width and height swap at 90 and
    // 270): every output takes its place again, this one at that size, with
    // its background, bars and a wallpaper made for it.
    crate::monitors::arrange(server);

    // Re-tile every window into the new box.
    refresh(server);

    let o = &mut server.outputs[idx];
    o.repaint_frames = REPAINT_FRAMES;
    wlr::wlr_output_schedule_frame(o.wlr_output);

    let (w, h) = (o.w, o.h);
    eprintln!("0xin: output {name} rotated (transform {transform}) — now {w}x{h}");
    Ok(())
}

/// Bring output `idx`'s box, and what 0xin draws at it, in line with the
/// layout after the output moved or changed size: background, dim,
/// wallpaper (the old picture, stretched until one is made at a new size),
/// keyboard handle, lock cover, and the usable area the bars leave. The old
/// box, if it changed.
pub(crate) unsafe fn sync_box(server: &mut Server, idx: usize) -> Option<(i32, i32, i32, i32)> {
    let o = &server.outputs[idx];
    let old = (o.x, o.y, o.w, o.h);
    let (x, y, w, h) = layout_box(server, o.wlr_output);
    if (x, y, w, h) == old {
        return None;
    }
    let o = &mut server.outputs[idx];
    (o.x, o.y, o.w, o.h) = (x, y, w, h);
    for rect in [o.background, o.dim, o.lock_fallback] {
        if !rect.is_null() {
            scene::set_rect_size(rect, w, h);
            scene::set_rect_position(rect, x, y);
        }
    }
    if !o.wallpaper.is_null() {
        scene::place_image(o.wallpaper, x, y, w, h);
    }
    if !o.gesture_handle.is_null() {
        let (hx, hy) = gesture_handle_position(x, y, w, h);
        scene::set_rect_position(o.gesture_handle, hx, hy);
    }
    o.repaint_frames = REPAINT_FRAMES;
    wlr::wlr_output_schedule_frame(o.wlr_output);
    arrange_layers(server, idx);
    Some(old)
}

/// Transform only, for the session lock: the caller then puts the outputs
/// in their places (`monitors::arrange`, which sizes the lock cover too), so
/// a lock surface made afterward fits. True if it changed.
pub(crate) unsafe fn set_transform_for_lock(
    server: &mut Server,
    idx: usize,
    transform: u32,
) -> bool {
    if server.outputs[idx].transform == transform {
        return false;
    }
    set_transform(server.outputs[idx].wlr_output, transform);
    server.outputs[idx].transform = transform;
    true
}

/// Add a headless output (`0xinctl headless-output add`): a monitor to test
/// hotplug with, or one only a remote viewer sees. False when there is no
/// headless backend.
pub(crate) unsafe fn headless_add(backend: *mut wlr::wlr_backend, width: i32, height: i32) -> bool {
    let headless = find_headless(backend);
    !headless.is_null()
        && !wlr::wlr_headless_add_output(headless, width as u32, height as u32).is_null()
}

/// Remove a headless output; false for any other kind. A real one belongs to
/// its backend, which destroys it when the monitor is unplugged.
pub(crate) unsafe fn headless_remove(output: *mut wlr::wlr_output) -> bool {
    if !wlr::wlr_output_is_headless(output) {
        return false;
    }
    wlr::wlr_output_destroy(output);
    true
}

/// Give the backend a headless child if it has none, so headless outputs can
/// be added next to real (DRM) or nested ones. Before the renderer is made.
/// True if one was added.
pub(crate) unsafe fn headless_ensure(
    backend: *mut wlr::wlr_backend,
    event_loop: *mut wlr::wl_event_loop,
) -> bool {
    if !wlr::wlr_backend_is_multi(backend) || !find_headless(backend).is_null() {
        return false; // e.g. WLR_BACKENDS=headless already brought one
    }
    let headless = wlr::wlr_headless_backend_create(event_loop);
    if headless.is_null() || !wlr::wlr_multi_backend_add(backend, headless) {
        eprintln!(
            "0xin: could not add a headless backend; `0xinctl headless-output add` will not work"
        );
        return false;
    }
    true
}

/// The headless backend: `backend` itself, or one inside it (what
/// wlr_backend_autocreate returns is a multi-backend). Null if none.
unsafe fn find_headless(backend: *mut wlr::wlr_backend) -> *mut wlr::wlr_backend {
    unsafe extern "C" fn check(backend: *mut wlr::wlr_backend, data: *mut c_void) {
        let found = data as *mut *mut wlr::wlr_backend;
        if (*found).is_null() && wlr::wlr_backend_is_headless(backend) {
            *found = backend;
        }
    }
    let mut found = ptr::null_mut();
    if wlr::wlr_backend_is_multi(backend) {
        wlr::wlr_multi_for_each_backend(
            backend,
            Some(check),
            &mut found as *mut *mut wlr::wlr_backend as *mut c_void,
        );
    } else if wlr::wlr_backend_is_headless(backend) {
        found = backend;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_timed_at_the_next_refresh() {
        let when = Instant::now();
        let period = Duration::from_micros(16_667);
        let at = |us: u64| frame_time(Some((when, period)), when + Duration::from_micros(us));
        // Handled at once, or 3 ms late: seen at the same refresh.
        assert_eq!(at(0), when + period);
        assert_eq!(at(3_000), when + period);
        // After a refresh with nothing drawn: the one after.
        assert_eq!(at(20_000), when + period * 2);
        // An output that hasn't shown anything yet: now.
        let now = Instant::now();
        assert_eq!(frame_time(None, now), now);
        assert_eq!(frame_time(Some((when, Duration::ZERO)), now), now);
    }

    #[test]
    fn a_monotonic_time_is_the_same_instant() {
        let near = |a: Instant, b: Instant| {
            a.saturating_duration_since(b) < Duration::from_millis(2)
                && b.saturating_duration_since(a) < Duration::from_millis(2)
        };
        unsafe {
            let mut ts = MaybeUninit::<wlr::timespec>::zeroed();
            wlr::clock_gettime(wlr::CLOCK_MONOTONIC as _, ts.as_mut_ptr());
            let mut ts = ts.assume_init();
            let now = Instant::now();
            assert!(near(instant_of(&ts), now));
            // A second earlier, and a second later.
            ts.tv_sec -= 1;
            assert!(near(instant_of(&ts), now - Duration::from_secs(1)));
            ts.tv_sec += 2;
            assert!(near(instant_of(&ts), now + Duration::from_secs(1)));
        }
    }
}
