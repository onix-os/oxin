//! Output (monitor) lifecycle: creation, destroy, VT-resume repaint, framing.

use crate::ffi::*;
use crate::session_lock;
use crate::state::*;
use crate::tiling::{arrange_layers, refresh};
use crate::wallpaper;
use crate::wlr;
use crate::workspaces;
use std::ffi::CStr;
use std::os::raw::c_void;

/// Called by the shim when the backend produces an output (one window, here).
pub(crate) unsafe extern "C" fn handle_new_output(userdata: *mut c_void, data: *mut c_void) {
    let server = &mut *(userdata as *mut Server);
    let output = data as *mut wlr::wlr_output;

    // Give the output our renderer + allocator so it can produce buffers.
    wlr::wlr_output_init_render(output, server.allocator, server.renderer);

    // A `monitor = NAME, XxY[, SCALE]` config entry for this connector name
    // (e.g. "HDMI-A-1") gives it an explicit position/scale; otherwise it
    // keeps the default auto-placement/scale below.
    let name = CStr::from_ptr(oxide_output_name(output))
        .to_string_lossy()
        .into_owned();
    let monitor_cfg = server
        .config
        .monitors
        .iter()
        .find(|m| m.name == name)
        .cloned();
    let scale = monitor_cfg.as_ref().map_or(1.0, |m| m.scale);

    oxide_output_enable(output, scale);

    // Place the output in the layout — explicit position if configured,
    // else auto (to the right of existing ones) — and tie that layout slot
    // to a scene output so the scene knows where this output sits and what
    // to repaint.
    let layout_output = match &monitor_cfg {
        Some(m) => wlr::wlr_output_layout_add(server.output_layout, output, m.x, m.y),
        None => wlr::wlr_output_layout_add_auto(server.output_layout, output),
    };
    let scene_output = wlr::wlr_scene_output_create(server.scene, output);
    wlr::wlr_scene_output_layout_add_output(server.scene_layout, layout_output, scene_output);

    // Read this output's box (position + size) in layout coords for tiling.
    let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
    oxide_output_layout_get_box(server.output_layout, output, &mut x, &mut y, &mut w, &mut h);

    // Background node for this output, placed at its layout origin.
    let (r, g, b) = server.config.background;
    let background =
        oxide_scene_add_output_background(server.tree_bg_fallback, output, x, y, r, g, b);
    let wallpaper = wallpaper::create_for_output(server, x, y, w, h);
    // Phone profiles opt into a small compositor-owned handle. Its larger
    // invisible touch target is implemented in the input shim.
    let gesture_handle = if server.config.has_keyboard_handle() {
        add_gesture_handle(server, x, y, w, h)
    } else {
        std::ptr::null_mut()
    };

    // Render through the scene on every frame. The frame callback needs to find
    // this output (for repaint_frames), so hand it a heap FrameCtx. Track the
    // frame + destroy listeners so we can remove them when the output dies.
    let frame_ctx = Box::into_raw(Box::new(FrameCtx {
        server: userdata as *mut Server,
        scene_output,
        wlr_output: output,
    }));
    let frame_listener = oxide_output_add_frame(output, handle_frame, frame_ctx as *mut c_void);
    let destroy_listener = oxide_output_add_destroy(output, handle_output_destroy, userdata);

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
        frame_listener,
        destroy_listener,
        background,
        wallpaper,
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
            oxide_layer_surface_set_output((*ls).wlr_layer_surface, output);
        }
    }
    arrange_layers(server, idx);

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
    oxide_output_schedule_frame(output);

    eprintln!(
        "0xin: output {name} online @ {x},{y} {w}x{h} — workspace {}",
        server.outputs[idx].workspace + 1
    );
    crate::events::emit(server, "monitoradded", &name);
}

/// An output was removed (monitor unplugged, or logind disabled the seat on a VT
/// switch). Its workspaces go to the first remaining output (or wait for the
/// next one), the cursor and keyboard focus follow, as in Hyprland. Remove
/// its listeners + background before wlroots finishes it (else it asserts a
/// non-empty frame listener list), then drop it from our list.
unsafe extern "C" fn handle_output_destroy(userdata: *mut c_void, data: *mut c_void) {
    let server = &mut *(userdata as *mut Server);
    let output = data as *mut wlr::wlr_output;
    let Some(pos) = server.outputs.iter().position(|o| o.wlr_output == output) else {
        return;
    };
    workspaces::output_disconnecting(server, pos);
    let o = &server.outputs[pos];
    // Remove the frame listener first (so no more frame callbacks), then it's
    // safe to free the FrameCtx it referenced.
    oxide_listener_remove(o.frame_listener);
    oxide_listener_remove(o.destroy_listener);
    oxide_scene_rect_destroy(o.background);
    if !o.wallpaper.is_null() {
        oxide_scene_wallpaper_destroy(o.wallpaper);
    }
    if !o.gesture_handle.is_null() {
        oxide_scene_rect_destroy(o.gesture_handle);
    }
    if !o.lock_fallback.is_null() {
        oxide_scene_rect_destroy(o.lock_fallback);
    }
    let frame_ctx = o.frame_ctx;
    let name = std::mem::take(&mut server.outputs[pos].name);
    server.outputs.remove(pos);
    drop(Box::from_raw(frame_ctx));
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

/// Called by the shim on every session active change (VT switch away/back).
/// On a VT switch the outputs aren't destroyed — they're re-modeset to black —
/// and idle clients never redraw, so on regaining the VT we schedule a frame on
/// each output to force a full repaint (the post-modeset swapchain is fresh, so
/// the scene paints everything, not just damaged regions).
pub(crate) unsafe extern "C" fn handle_session_active(userdata: *mut c_void, _data: *mut c_void) {
    let server = &mut *(userdata as *mut Server);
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
    let windows: Vec<*mut Toplevel> = server
        .workspaces
        .values()
        .flat_map(|ws| ws.windows.iter().copied())
        .chain(server.scratchpad_hidden.iter().copied())
        .collect();
    for tl in windows {
        oxide_scene_tree_destroy((*tl).scene_tree);
        // Rebuild into the layer matching the window's state, so a
        // fullscreen window comes back above the bars (and a floating
        // one above the tiles), not under them.
        let tree = match ((*tl).fullscreen, (*tl).floating) {
            (true, _) => server.tree_fullscreen,
            (false, true) => server.tree_floating,
            (false, false) => server.tree_normal,
        };
        (*tl).scene_tree = oxide_scene_add_xdg_toplevel(tree, (*tl).xdg_toplevel);
        // The fresh tree's wlroots listeners now sit behind ours; masking
        // only works with ours last.
        crate::toplevel::reorder_listeners_after_scene_rebuild(tl);
        // refresh() skips floating windows, so restore their position
        // here (the fresh node starts at 0,0).
        if (*tl).floating && !(*tl).fullscreen {
            oxide_scene_tree_set_position((*tl).scene_tree, (*tl).x, (*tl).y);
        }
    }
    // A fresh tree starts enabled, and refresh() below only shows and hides
    // windows on a workspace.
    for &tl in &server.scratchpad_hidden {
        oxide_scene_tree_set_enabled((*tl).scene_tree, false);
    }

    // Re-tile (enable + position + size the fresh nodes) and arm a few forced
    // repaints per output so the rebuilt scene is presented once the output is
    // back (handle_frame only runs after the async resume modeset).
    refresh(server);
    for o in &mut server.outputs {
        o.repaint_frames = REPAINT_FRAMES;
        oxide_output_schedule_frame(o.wlr_output);
    }
    eprintln!(
        "0xin: session active — repainting {} output(s)",
        server.outputs.len()
    );
}

/// Called by the shim each time the output is ready for a new frame. For the
/// first few frames after the output comes up / the VT resumes, force a full
/// repaint (toggle the full-screen background to damage the whole output) so
/// idle windows — which generate no damage of their own — are re-presented.
unsafe extern "C" fn handle_frame(userdata: *mut c_void, _data: *mut c_void) {
    let ctx = &*(userdata as *mut FrameCtx);
    let server = &mut *ctx.server;
    if let Some(pos) = server
        .outputs
        .iter()
        .position(|o| o.wlr_output == ctx.wlr_output)
    {
        if server.outputs[pos].repaint_frames > 0 {
            let bg = server.outputs[pos].background;
            oxide_scene_rect_set_enabled(bg, false);
            oxide_scene_rect_set_enabled(bg, true);
            server.outputs[pos].repaint_frames -= 1;
            eprintln!(
                "0xin: forced repaint (output {}, {} left)",
                pos, server.outputs[pos].repaint_frames
            );
            crate::render::render_output(server, ctx.scene_output);
            // Keep the loop alive until we've forced the full set of repaints.
            if server.outputs[pos].repaint_frames > 0 {
                oxide_output_schedule_frame(ctx.wlr_output);
            }
            return;
        }
    }
    crate::render::render_output(server, ctx.scene_output);
}

/// Size of the phone-profile gesture handle drawn at an output's bottom edge.
const HANDLE_W: i32 = 120;
const HANDLE_H: i32 = 5;

/// Where the handle sits on an output with this box: centred, 10px up.
fn gesture_handle_position(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    (x + (w - HANDLE_W) / 2, y + h - 10)
}

/// Draw the gesture handle for an output with this box.
unsafe fn add_gesture_handle(server: &Server, x: i32, y: i32, w: i32, h: i32) -> *mut c_void {
    let (hx, hy) = gesture_handle_position(x, y, w, h);
    oxide_scene_add_rect(
        server.tree_layer_overlay,
        hx,
        hy,
        HANDLE_W,
        HANDLE_H,
        0.85,
        0.85,
        0.88,
        1.0,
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
        oxide_scene_rect_set_color(o.background, r, g, b, 1.0);
        if want_handle && o.gesture_handle.is_null() {
            let handle = add_gesture_handle(server, o.x, o.y, o.w, o.h);
            server.outputs[i].gesture_handle = handle;
        } else if !want_handle && !o.gesture_handle.is_null() {
            oxide_scene_rect_destroy(o.gesture_handle);
            server.outputs[i].gesture_handle = std::ptr::null_mut();
        }
        // An open keyboard lifts the handle by its configured height, which
        // may just have changed. `tiling::refresh` then snaps it to the
        // keyboard's real exclusive zone, as it does on every re-tile.
        let o = &server.outputs[i];
        if server.keyboard_visible && !o.gesture_handle.is_null() {
            let (hx, _) = gesture_handle_position(o.x, o.y, o.w, o.h);
            let hy = o.y + o.h - (server.config.virtual_keyboard_height + 8);
            oxide_scene_rect_set_position(o.gesture_handle, hx, hy);
        }
        oxide_output_schedule_frame(server.outputs[i].wlr_output);
    }
}

/// Rotate/flip an output at runtime — driven by `0xinctl rotate NAME
/// TRANSFORM` (`control.rs`), in turn driven by the phone's accelerometer
/// watcher script. `transform` is a raw WL_OUTPUT_TRANSFORM_* value.
pub(crate) unsafe fn rotate(server: &mut Server, name: &str, transform: u32) -> Result<(), String> {
    let idx = server
        .outputs
        .iter()
        .position(|o| CStr::from_ptr(oxide_output_name(o.wlr_output)).to_string_lossy() == name)
        .ok_or_else(|| format!("no output named {name}"))?;

    if server.outputs[idx].transform == transform {
        return Ok(());
    }

    let wlr_output = server.outputs[idx].wlr_output;
    oxide_output_set_transform(wlr_output, transform);

    // wlroots recomputes the layout box from the output's new effective
    // (transform-swapped, for 90/270) size once the commit above lands.
    let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
    oxide_output_layout_get_box(
        server.output_layout,
        wlr_output,
        &mut x,
        &mut y,
        &mut w,
        &mut h,
    );

    {
        let o = &mut server.outputs[idx];
        o.x = x;
        o.y = y;
        o.w = w;
        o.h = h;
        o.transform = transform;
        oxide_scene_rect_set_size(o.background, w, h);
        oxide_scene_rect_set_position(o.background, x, y);
        if !o.gesture_handle.is_null() {
            let (hx, hy) = gesture_handle_position(x, y, w, h);
            oxide_scene_rect_set_position(o.gesture_handle, hx, hy);
        }
    }

    // Re-derive exclusive-zone usable area against the new box.
    arrange_layers(server, idx);

    // Re-decode the wallpaper at the new size for every output (reuses the
    // same per-output sizing `wallpaper::set` already does).
    if let Some(path) = server.config.wallpaper.clone() {
        wallpaper::set(server, Some(&path))?;
    }

    // Re-tile every window into the new box.
    refresh(server);

    let o = &mut server.outputs[idx];
    o.repaint_frames = REPAINT_FRAMES;
    oxide_output_schedule_frame(o.wlr_output);

    eprintln!("0xin: output {name} rotated (transform {transform}) — now {w}x{h}");
    Ok(())
}

/// Minimal transform-only update for use while the session is locked: the
/// lock's opaque fallback already covers the whole output, so none of
/// `rotate`'s wallpaper-reload/re-tile/repaint-forcing work is visible or
/// needed — this only updates the output's transform/box and (if present)
/// the lock fallback rect's size/position, so a lock surface created
/// afterward is sized correctly. No synchronous wallpaper decode, no
/// re-tile, so no risk of stalling the lock handshake.
pub(crate) unsafe fn set_transform_for_lock(server: &mut Server, idx: usize, transform: u32) {
    if server.outputs[idx].transform == transform {
        return;
    }

    let wlr_output = server.outputs[idx].wlr_output;
    oxide_output_set_transform(wlr_output, transform);

    let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
    oxide_output_layout_get_box(
        server.output_layout,
        wlr_output,
        &mut x,
        &mut y,
        &mut w,
        &mut h,
    );

    let o = &mut server.outputs[idx];
    o.x = x;
    o.y = y;
    o.w = w;
    o.h = h;
    o.transform = transform;
    if !o.lock_fallback.is_null() {
        oxide_scene_rect_set_size(o.lock_fallback, w, h);
        oxide_scene_rect_set_position(o.lock_fallback, x, y);
    }
}
