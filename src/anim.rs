//! Animations: windows glide to a new place in the layout instead of
//! jumping there, fade and grow in as they open, and fade and shrink out as
//! they close; workspaces slide in and out (`oxin.animations`).
//!
//! Layout code says where a window goes (`place`); this module decides
//! whether it gets there at once or over `oxin.animations.layout`
//! milliseconds, and `tick`, run before every output frame, moves it along.
//! The target stays in `Toplevel::x/y/w/h`, which is what the rest of 0xin
//! reads (directional focus, tile drags, `0xinctl windows`); only the scene
//! node, the border and the drawn content follow the animation.
//!
//! The position goes through the window's scene node, so it animates when
//! wlroots draws the frame too. The size can't: a client's buffer is the
//! size it last committed. Our renderer stretches it to the animated box
//! (`render::frame`) and the border follows that box; when wlroots draws,
//! both stay at the client's own size. Fading and scaling are our
//! renderer's alone, so while wlroots draws, a window just appears and
//! disappears.
//!
//! A closing window has unmapped by the time anything is drawn, so what
//! fades out is a copy of its scene tree made the moment it went
//! (`Closing`): new scene buffers holding the client's last buffers, which
//! keeps them, and their textures, alive until the copy goes.
//!
//! A workspace switch on an output slides the old workspace out and the new
//! one in (`Slide`): both are shown while it runs, every window shifted
//! sideways by its workspace's `shift` on top of where it is drawn, and our
//! renderer cuts them to the output's box so neither shows on the output
//! next to it. wlroots can't cut them, so while it draws the switch is
//! instant. A touchpad swipe holds a slide part-way, at wherever the fingers
//! are (`hold_start`, `hold_move`), until they lift.

use std::os::raw::c_void;
use std::time::Instant;

use crate::state::{GrabMode, Server, Toplevel};
use crate::wlr;

/// A window's box in layout coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rect {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) w: i32,
    pub(crate) h: i32,
}

/// The curve every animation follows: quick at first, settling gently
/// (cubic ease-out). `t` and the result run from 0 to 1.
pub(crate) fn ease_out(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// How far along, eased, an animation of `ms` milliseconds that started at
/// `start` is at `now`: 1 once it is over.
fn progress(start: Instant, ms: u32, now: Instant) -> f64 {
    if ms == 0 {
        return 1.0;
    }
    let elapsed = now.saturating_duration_since(start).as_secs_f64() * 1000.0;
    ease_out(elapsed / f64::from(ms))
}

/// The box `e` of the way from `a` to `b`.
pub(crate) fn lerp_rect(a: Rect, b: Rect, e: f64) -> Rect {
    let lerp = |a: i32, b: i32| (f64::from(a) + (f64::from(b) - f64::from(a)) * e).round() as i32;
    Rect {
        x: lerp(a.x, b.x),
        y: lerp(a.y, b.y),
        w: lerp(a.w, b.w),
        h: lerp(a.h, b.h),
    }
}

/// A window gliding from `from` to its target, whatever that is by the time
/// a frame is drawn.
#[derive(Clone, Copy)]
struct Move {
    from: Rect,
    start: Instant,
    ms: u32,
}

impl Move {
    /// Where the window is at `now` on its way to `to`, and whether it has
    /// arrived.
    fn at(&self, to: Rect, now: Instant) -> (Rect, bool) {
        let e = progress(self.start, self.ms, now);
        (lerp_rect(self.from, to, e), e >= 1.0)
    }
}

/// An animation that isn't a move: when it started and how long it takes.
#[derive(Clone, Copy)]
struct Timer {
    start: Instant,
    ms: u32,
}

/// How a window is drawn, besides where: at `alpha`, and scaled by `zoom`
/// about the centre of its box, border and menus included. Our renderer's
/// alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub(crate) alpha: f32,
    pub(crate) zoom: f64,
}

/// How small an opening window starts.
const OPEN_ZOOM: f64 = 0.9;

/// An opening window `e` of the way in.
fn open_look(e: f64) -> Look {
    Look {
        alpha: e as f32,
        zoom: OPEN_ZOOM + (1.0 - OPEN_ZOOM) * e,
    }
}

/// How small a closing window ends.
const CLOSE_ZOOM: f64 = 0.9;

/// A closing window `e` of the way out.
fn close_look(e: f64) -> Look {
    Look {
        alpha: (1.0 - e) as f32,
        zoom: 1.0 - (1.0 - CLOSE_ZOOM) * e,
    }
}

/// A window that has closed, still drawn while it fades and shrinks out: a
/// flat copy of its scene tree as it was when it went (`close`).
pub(crate) struct Closing {
    tree: *mut wlr::wlr_scene_tree,
    /// Its window box's size, to round and scale it by.
    size: (i32, i32),
    /// Whether its corners were rounded (not when fullscreen).
    round: bool,
    timer: Timer,
    look: Look,
}

/// What a copied buffer's `node.data` points at when it shows one of the
/// window's own surfaces, which keep their rounded corners. Nothing else
/// reads a scene buffer's `data`.
static OWN_SURFACE: u8 = 0;

fn own_surface_mark() -> *mut c_void {
    &OWN_SURFACE as *const u8 as *mut c_void
}

/// Whether `sb`, in a closing window's copy, shows one of its own surfaces.
pub(crate) unsafe fn is_own_surface_copy(sb: *mut wlr::wlr_scene_buffer) -> bool {
    (*sb).node.data == own_surface_mark()
}

/// The closing windows, for the renderer: each copy's tree, box size,
/// whether it is rounded, and look.
pub(crate) fn closing(
    server: &Server,
) -> impl Iterator<Item = (*mut wlr::wlr_scene_tree, (i32, i32), bool, Look)> + '_ {
    server
        .closing
        .iter()
        .map(|c| (c.tree, c.size, c.round, c.look))
}

/// A copy is only drawn: the pointer goes through it to what is below.
unsafe extern "C" fn no_input(_: *mut wlr::wlr_scene_buffer, _: *mut f64, _: *mut f64) -> bool {
    false
}

/// A workspace switch on one output: `from` slides out as `to` slides in.
pub(crate) struct Slide {
    output: *mut wlr::wlr_output,
    from: usize,
    to: usize,
    /// The output's box, which both are cut to.
    bounds: Rect,
    timer: Timer,
    /// How far right `from` and `to` are shifted at the start, at the end,
    /// and now.
    start: (i32, i32),
    end: (i32, i32),
    shift: (i32, i32),
    /// Held by a swipe: `from` is what it drags into view, `to` what the
    /// output still shows, and `shift` follows the fingers, not the clock.
    held: bool,
}

/// Which side workspace `other` comes in from on an output showing
/// `shown`: the right (1) when its number is higher, the left (-1) when
/// lower.
fn side(shown: usize, other: usize) -> i32 {
    if other > shown {
        1
    } else {
        -1
    }
}

/// The shifts of a workspace dragged in from `side`, `p` of the way, and of
/// the one it is pushing out, on an output `w` wide.
fn held_shift(side: i32, p: f64, w: i32) -> (i32, i32) {
    let at = |f: f64| (f64::from(side * w) * f).round() as i32;
    (at(1.0 - p), at(-p))
}

/// `ms` for all of an output `w` wide, cut down to the `distance` left to
/// go: what is half-way there already takes half as long.
fn for_distance(ms: u32, distance: i32, w: i32) -> u32 {
    if w <= 0 {
        return ms;
    }
    let part = (f64::from(distance.abs()) / f64::from(w)).min(1.0);
    (f64::from(ms) * part).round() as u32
}

/// A window's animation state.
#[derive(Default)]
pub(crate) struct WindowAnim {
    moving: Option<Move>,
    opening: Option<Timer>,
    /// How it is drawn while it opens; None once it is drawn as it is.
    look: Option<Look>,
    /// Whether the window is on screen where its target says, so a new
    /// target can be glided to: not before it is first placed, and not after
    /// it was hidden or its scene tree rebuilt. Those just appear.
    placed: bool,
    /// Where `tick` drew it last, while it is gliding.
    drawn: Option<Rect>,
}

unsafe fn target(tl: *mut Toplevel) -> Rect {
    Rect {
        x: (*tl).x,
        y: (*tl).y,
        w: (*tl).w,
        h: (*tl).h,
    }
}

/// The size `tl` is drawn at while it glides, for the renderer to stretch
/// its content and the border to follow. None when it isn't gliding.
pub(crate) unsafe fn drawn_size(tl: *mut Toplevel) -> Option<(i32, i32)> {
    (*tl).anim.drawn.map(|r| (r.w, r.h))
}

/// How `tl` is drawn while it opens, for the renderer. None when as it is.
pub(crate) unsafe fn look(tl: *mut Toplevel) -> Option<Look> {
    (*tl).anim.look
}

/// `tl` has just been shown for the first time: fade and grow it in. Only
/// our renderer can draw that.
pub(crate) unsafe fn open(server: &Server, tl: *mut Toplevel) {
    let ms = server.config.animations.open;
    if ms == 0 || !server.own_render.active() {
        return;
    }
    (*tl).anim.opening = Some(Timer {
        start: Instant::now(),
        ms,
    });
    // Not drawn at all until the first tick has worked out how.
    (*tl).anim.look = Some(open_look(0.0));
    redraw_all(server);
}

/// `tl` is about to unmap: keep drawing it as it is now, fading and
/// shrinking out. Only for a window on screen, and only our renderer can
/// draw it.
pub(crate) unsafe fn close(server: &mut Server, tl: *mut Toplevel) {
    let ms = server.config.animations.close;
    let node: *mut wlr::wlr_scene_node = &mut (*(*tl).scene_tree).node;
    if ms == 0 || !server.own_render.active() || !(*node).enabled {
        return;
    }
    let Some(size) = crate::xdg_shell::window_box((*tl).xdg_toplevel) else {
        return;
    };
    let tree = wlr::wlr_scene_tree_create((*node).parent);
    if tree.is_null() {
        return;
    }
    // In the window's place: same layer, just above it, where it is drawn.
    wlr::wlr_scene_node_set_position(&mut (*tree).node, (*node).x, (*node).y);
    wlr::wlr_scene_node_place_above(&mut (*tree).node, node);
    let surface = crate::xdg_shell::surface((*tl).xdg_toplevel);
    copy_children((*tl).scene_tree, tree, (0, 0), true, surface);
    let round = server.config.corner_radius > 0 && !(*tl).fullscreen;
    server.closing.push(Closing {
        tree,
        size,
        round,
        timer: Timer {
            start: Instant::now(),
            ms,
        },
        look: close_look(0.0),
    });
    redraw_all(server);
}

/// Copy what `from` shows into `to`, flattened: `at` is `from`'s offset in
/// the window, `shown` whether it and every tree above it are enabled.
/// Rects are the border's edges; buffers its corners, menus, and the
/// window's own surfaces. Those last ones wlroots has already hidden by the
/// time it tells us the window unmapped, but they still hold its last
/// frame.
unsafe fn copy_children(
    from: *mut wlr::wlr_scene_tree,
    to: *mut wlr::wlr_scene_tree,
    at: (i32, i32),
    shown: bool,
    surface: *mut wlr::wlr_surface,
) {
    let link = std::mem::offset_of!(wlr::wlr_scene_node, link);
    for node in crate::wl::items::<wlr::wlr_scene_node>(&mut (*from).children, link) {
        let (x, y) = (at.0 + (*node).x, at.1 + (*node).y);
        let shown = shown && (*node).enabled;
        match (*node).type_ {
            wlr::wlr_scene_node_type_WLR_SCENE_NODE_TREE => {
                copy_children(node as *mut wlr::wlr_scene_tree, to, (x, y), shown, surface);
            }
            wlr::wlr_scene_node_type_WLR_SCENE_NODE_RECT if shown => {
                let rect = node as *mut wlr::wlr_scene_rect;
                let copy = wlr::wlr_scene_rect_create(
                    to,
                    (*rect).width,
                    (*rect).height,
                    (*rect).color.as_ptr(),
                );
                if !copy.is_null() {
                    wlr::wlr_scene_node_set_position(&mut (*copy).node, x, y);
                }
            }
            wlr::wlr_scene_node_type_WLR_SCENE_NODE_BUFFER => {
                let sb = node as *mut wlr::wlr_scene_buffer;
                let ss = wlr::wlr_scene_surface_try_from_buffer(sb);
                let own =
                    !ss.is_null() && wlr::wlr_surface_get_root_surface((*ss).surface) == surface;
                if (*sb).buffer.is_null() || !(shown || own) {
                    continue;
                }
                let copy = wlr::wlr_scene_buffer_create(to, (*sb).buffer);
                if copy.is_null() {
                    continue;
                }
                wlr::wlr_scene_node_set_position(&mut (*copy).node, x, y);
                wlr::wlr_scene_buffer_set_dest_size(copy, (*sb).dst_width, (*sb).dst_height);
                wlr::wlr_scene_buffer_set_source_box(copy, &(*sb).src_box);
                wlr::wlr_scene_buffer_set_transform(copy, (*sb).transform);
                wlr::wlr_scene_buffer_set_opacity(copy, (*sb).opacity);
                wlr::wlr_scene_buffer_set_filter_mode(copy, (*sb).filter_mode);
                (*copy).point_accepts_input = Some(no_input);
                if own {
                    (*copy).node.data = own_surface_mark();
                }
            }
            _ => {}
        }
    }
}

/// Stop drawing every closing window, and end every slide where it is
/// (the VT switch that rebuilds every window's tree would leave the copies
/// stale, and `refresh` places the new trees).
pub(crate) unsafe fn drop_all(server: &mut Server) {
    for c in server.closing.drain(..) {
        wlr::wlr_scene_node_destroy(&mut (*c.tree).node);
    }
    server.slides.clear();
}

/// Output `out` now shows workspace `to` instead of `from`: slide `from`
/// out and `to` in, towards the left when `to` has the higher number. Run
/// between changing what the output shows and `refresh`, which keeps `from`
/// shown while it slides. A switch on the same output still sliding goes on
/// from where it is.
pub(crate) unsafe fn slide(server: &mut Server, out: usize, from: usize, to: usize) {
    if from == to {
        return;
    }
    let output = server.outputs[out].wlr_output;
    let before = server.slides.iter().position(|s| s.output == output);
    let before = before.map(|i| server.slides.remove(i));
    if let Some(b) = &before {
        // Back to where they rest; `refresh` hides what is no longer shown.
        shift_windows(server, b.from, 0);
        shift_windows(server, b.to, 0);
    }
    let ms = server.config.animations.workspace;
    if ms == 0 || !server.own_render.active() {
        return;
    }
    let o = &server.outputs[out];
    let bounds = Rect {
        x: o.x,
        y: o.y,
        w: o.w,
        h: o.h,
    };
    let dir = if to > from { 1 } else { -1 };
    let mut start = (0, dir * bounds.w);
    // Going on from the switch before: whichever of these was on its way
    // in or out starts where it is.
    if let Some(b) = before {
        for (ws, shift) in [(b.from, b.shift.0), (b.to, b.shift.1)] {
            if ws == from {
                start.0 = shift;
            } else if ws == to {
                start.1 = shift;
            }
        }
    }
    server.slides.push(Slide {
        output,
        from,
        to,
        bounds,
        timer: Timer {
            start: Instant::now(),
            ms: for_distance(ms, start.1, bounds.w),
        },
        start,
        end: (-dir * bounds.w, 0),
        shift: start,
        held: false,
    });
    redraw_all(server);
}

/// A swipe starts to drag workspace `other` into view on output `out`, from
/// the side its number puts it on (`hold_move` moves it). Run before
/// `refresh`, which shows `other` and lays it out. What still slides on
/// this output stops where it rests.
pub(crate) unsafe fn hold_start(server: &mut Server, out: usize, other: usize) {
    let output = server.outputs[out].wlr_output;
    if let Some(i) = server.slides.iter().position(|s| s.output == output) {
        let b = server.slides.remove(i);
        shift_windows(server, b.from, 0);
        shift_windows(server, b.to, 0);
    }
    let o = &server.outputs[out];
    let bounds = Rect {
        x: o.x,
        y: o.y,
        w: o.w,
        h: o.h,
    };
    let shown = o.workspace;
    let shift = held_shift(side(shown, other), 0.0, bounds.w);
    server.slides.push(Slide {
        output,
        from: other,
        to: shown,
        bounds,
        timer: Timer {
            start: Instant::now(),
            ms: 0,
        },
        start: shift,
        end: shift,
        shift,
        held: true,
    });
}

/// The swipe has dragged its workspace `p` (0 to 1) of the way in.
pub(crate) unsafe fn hold_move(server: &mut Server, p: f64) {
    let Some(s) = server.slides.iter_mut().find(|s| s.held) else {
        return;
    };
    s.shift = held_shift(side(s.to, s.from), p, s.bounds.w);
    let (from, to, shift) = (s.from, s.to, s.shift);
    shift_windows(server, from, shift.0);
    shift_windows(server, to, shift.1);
    redraw_all(server);
}

/// The output a swipe holds a slide on, and the workspace it drags in.
pub(crate) fn held(server: &Server) -> Option<(usize, usize)> {
    let s = server.slides.iter().find(|s| s.held)?;
    let out = server
        .outputs
        .iter()
        .position(|o| o.wlr_output == s.output)?;
    Some((out, s.from))
}

/// The swipe let go short of switching: what it dragged in slides back out,
/// from where the fingers left it. (Switching is `workspaces::focus`, whose
/// slide goes on from the held one.)
pub(crate) unsafe fn let_go_back(server: &mut Server) {
    let ms = server.config.animations.workspace;
    let Some(s) = server.slides.iter_mut().find(|s| s.held) else {
        return;
    };
    s.held = false;
    s.start = s.shift;
    s.end = (side(s.to, s.from) * s.bounds.w, 0);
    s.timer = Timer {
        start: Instant::now(),
        ms: for_distance(ms, s.end.0 - s.start.0, s.bounds.w),
    };
    redraw_all(server);
}

/// Whether workspace `id` is sliding out of an output, or a swipe drags it
/// in, and so still shown.
pub(crate) fn sliding_out(server: &Server, id: usize) -> bool {
    server.slides.iter().any(|s| s.from == id)
}

/// Those workspaces, each with the output it is shown on, for `refresh` to
/// lay out there.
pub(crate) fn sliding_out_on(server: &Server) -> Vec<(usize, usize)> {
    server
        .slides
        .iter()
        .filter_map(|s| {
            let out = server
                .outputs
                .iter()
                .position(|o| o.wlr_output == s.output)?;
            Some((out, s.from))
        })
        .collect()
}

/// End every slide now, everything where it rests: an output is going, or
/// a workspace moves to another one. `refresh` then hides what slid out.
pub(crate) unsafe fn end_slides(server: &mut Server) {
    for s in std::mem::take(&mut server.slides) {
        shift_windows(server, s.from, 0);
        shift_windows(server, s.to, 0);
    }
}

/// The box the windows of a sliding workspace are cut to, if `tl`'s is
/// one, for the renderer.
pub(crate) unsafe fn slide_bounds(server: &Server, tl: *mut Toplevel) -> Option<Rect> {
    server
        .slides
        .iter()
        .find(|s| on(server, s.from, tl) || on(server, s.to, tl))
        .map(|s| s.bounds)
}

/// Whether `tl` is on workspace `id`.
unsafe fn on(server: &Server, id: usize, tl: *mut Toplevel) -> bool {
    server
        .workspaces
        .get(id)
        .is_some_and(|ws| ws.windows.contains(&tl))
}

/// How far right the slide of `tl`'s workspace shifts it now.
unsafe fn shift_of(server: &Server, tl: *mut Toplevel) -> i32 {
    for s in &server.slides {
        if on(server, s.from, tl) {
            return s.shift.0;
        }
        if on(server, s.to, tl) {
            return s.shift.1;
        }
    }
    0
}

/// Put `tl`'s scene node where it is drawn: `at`, shifted by its
/// workspace's slide.
unsafe fn set_scene_position(server: &Server, tl: *mut Toplevel, at: Rect) {
    let shift = shift_of(server, tl);
    crate::scene::set_tree_position((*tl).scene_tree, at.x + shift, at.y);
}

/// Shift every window of workspace `id` by `shift`, on top of where it is
/// drawn.
unsafe fn shift_windows(server: &Server, id: usize, shift: i32) {
    let Some(ws) = server.workspaces.get(id) else {
        return;
    };
    for &tl in &ws.windows {
        let at = (*tl).anim.drawn.unwrap_or_else(|| target(tl));
        crate::scene::set_tree_position((*tl).scene_tree, at.x + shift, at.y);
    }
}

/// Put `tl` at `to`, the box its place in the layout gives it: glide there
/// from wherever it is drawn now, or appear there when it can't (see
/// `WindowAnim::placed`, and a pointer grab, which the window must follow
/// exactly). For a window being shown.
pub(crate) unsafe fn place(server: &Server, tl: *mut Toplevel, to: Rect) {
    let ms = server.config.animations.layout;
    let glide = (*tl).anim.placed && ms > 0 && server.grab == GrabMode::None;
    (*tl).anim.placed = true;
    if !glide {
        set_target(tl, to);
        stop(server, tl);
        return;
    }
    let before = target(tl);
    let now = Instant::now();
    let from = match (*tl).anim.moving {
        // On its way: where it is drawn now.
        Some(_) if to == before => return,
        Some(m) => m.at(before, now).0,
        // Where its node is: code that moves a window between outputs
        // changes its target without touching the scene.
        None => {
            let node = &(*(*tl).scene_tree).node;
            Rect {
                x: node.x - shift_of(server, tl),
                y: node.y,
                ..before
            }
        }
    };
    if from == to {
        set_target(tl, to);
        return;
    }
    (*tl).anim.moving = Some(Move {
        from,
        start: now,
        ms,
    });
    set_target(tl, to);
    redraw_all(server);
}

unsafe fn set_target(tl: *mut Toplevel, to: Rect) {
    ((*tl).x, (*tl).y, (*tl).w, (*tl).h) = (to.x, to.y, to.w, to.h);
}

/// End any glide: the window is at its target, as drawn.
unsafe fn stop(server: &Server, tl: *mut Toplevel) {
    let was_gliding = (*tl).anim.moving.take().is_some();
    (*tl).anim.drawn = None;
    set_scene_position(server, tl, target(tl));
    if was_gliding {
        crate::toplevel::apply_border(server, tl);
    }
}

/// `tl` is hidden, or about to be shown from a rebuilt scene tree: the
/// next time it is placed it appears there.
pub(crate) unsafe fn forget(tl: *mut Toplevel) {
    (*tl).anim = WindowAnim::default();
}

/// Whether any window is gliding, opening or closing, or a workspace
/// sliding.
pub(crate) unsafe fn running(server: &Server) -> bool {
    !server.closing.is_empty()
        || !server.slides.is_empty()
        || server.workspaces.values().any(|ws| {
            ws.windows
                .iter()
                .any(|&tl| (*tl).anim.moving.is_some() || (*tl).anim.opening.is_some())
        })
}

/// Move every gliding window along to where it is at `now`, every opening
/// one in, every closing one out, and every sliding workspace across. Run
/// before each output frame. While
/// anything moves, every output redraws in full: a stretched or scaled
/// window covers other pixels than its scene node says.
pub(crate) unsafe fn tick(server: &mut Server, now: Instant) {
    let (mut moved, mut arrived_any) = (false, false);
    for ws in server.workspaces.values() {
        for &tl in &ws.windows {
            if let Some(t) = (*tl).anim.opening {
                moved = true;
                let e = progress(t.start, t.ms, now);
                if e >= 1.0 {
                    (*tl).anim.opening = None;
                    (*tl).anim.look = None;
                } else {
                    (*tl).anim.look = Some(open_look(e));
                }
            }
            let Some(m) = (*tl).anim.moving else {
                continue;
            };
            moved = true;
            let (r, arrived) = m.at(target(tl), now);
            if arrived {
                (*tl).anim.moving = None;
                (*tl).anim.drawn = None;
                arrived_any = true;
            } else {
                (*tl).anim.drawn = Some(r);
            }
            set_scene_position(server, tl, r);
            crate::toplevel::apply_border(server, tl);
        }
    }
    let mut slid_out = Vec::new();
    let slides = std::mem::take(&mut server.slides);
    for mut s in slides {
        // Moved by the fingers instead (`hold_move`).
        if s.held {
            server.slides.push(s);
            continue;
        }
        moved = true;
        let e = progress(s.timer.start, s.timer.ms, now);
        if e >= 1.0 {
            shift_windows(server, s.from, 0);
            shift_windows(server, s.to, 0);
            slid_out.push(s.from);
            continue;
        }
        let lerp = |a: i32, b: i32| (f64::from(a) + f64::from(b - a) * e).round() as i32;
        s.shift = (lerp(s.start.0, s.end.0), lerp(s.start.1, s.end.1));
        shift_windows(server, s.from, s.shift.0);
        shift_windows(server, s.to, s.shift.1);
        server.slides.push(s);
    }
    // What slid out all the way is hidden, as `refresh` hides a workspace
    // no output shows.
    for id in slid_out {
        let shown = server.outputs.iter().any(|o| o.workspace == id) || sliding_out(server, id);
        let Some(ws) = server.workspaces.get(id) else {
            continue;
        };
        if shown {
            continue;
        }
        for &tl in &ws.windows {
            crate::scene::set_tree_enabled((*tl).scene_tree, false);
            forget(tl);
        }
        arrived_any = true;
    }
    server.closing.retain_mut(|c| {
        moved = true;
        let e = progress(c.timer.start, c.timer.ms, now);
        if e >= 1.0 {
            wlr::wlr_scene_node_destroy(&mut (*c.tree).node);
            return false;
        }
        c.look = close_look(e);
        true
    });
    // Once more after the last step too, which puts the content back at its
    // own size.
    if moved {
        redraw_all(server);
    }
    // What is under a resting cursor was worked out when the layout changed,
    // with every window still where it started: look again now they are
    // where they were going (as `refresh` does, and not during a grab).
    if arrived_any && server.grab == GrabMode::None {
        crate::cursor::rebase(server.cursor);
    }
}

/// Have every output draw its next frame in full.
unsafe fn redraw_all(server: &Server) {
    for o in &server.outputs {
        if o.frame_ctx.is_null() {
            continue;
        }
        let scene_output = (*o.frame_ctx).scene_output;
        crate::wlr::wlr_damage_ring_add_whole(&mut (*scene_output).damage_ring);
        crate::wlr::wlr_output_schedule_frame(o.wlr_output);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const A: Rect = Rect {
        x: 0,
        y: 0,
        w: 100,
        h: 50,
    };
    const B: Rect = Rect {
        x: 200,
        y: 100,
        w: 300,
        h: 150,
    };

    #[test]
    fn the_curve_starts_fast_and_lands_on_one() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        assert_eq!(ease_out(2.0), 1.0, "past the end stays there");
        assert_eq!(ease_out(-1.0), 0.0);
        // Ease-out: more than half way at half time.
        assert!(ease_out(0.5) > 0.8);
    }

    #[test]
    fn a_box_goes_from_one_to_the_other() {
        assert_eq!(lerp_rect(A, B, 0.0), A);
        assert_eq!(lerp_rect(A, B, 1.0), B);
        assert_eq!(
            lerp_rect(A, B, 0.5),
            Rect {
                x: 100,
                y: 50,
                w: 200,
                h: 100
            }
        );
    }

    #[test]
    fn a_move_arrives_when_its_time_is_up() {
        let start = Instant::now();
        let m = Move {
            from: A,
            start,
            ms: 200,
        };
        assert_eq!(m.at(B, start), (A, false));
        let (mid, arrived) = m.at(B, start + Duration::from_millis(100));
        assert!(!arrived);
        assert!(mid.x > 100 && mid.x < 200, "eased past the middle: {mid:?}");
        assert_eq!(m.at(B, start + Duration::from_millis(200)), (B, true));
        assert_eq!(m.at(B, start + Duration::from_secs(5)), (B, true));
    }

    #[test]
    fn a_new_target_mid_way_starts_from_where_it_is_drawn() {
        let start = Instant::now();
        let m = Move {
            from: A,
            start,
            ms: 200,
        };
        let now = start + Duration::from_millis(50);
        let (here, _) = m.at(B, now);
        // `place` restarts from `here`: no jump at the moment of the change.
        let next = Move {
            from: here,
            start: now,
            ms: 200,
        };
        assert_eq!(next.at(A, now).0, here);
    }

    #[test]
    fn an_opening_window_comes_from_nothing_to_as_it_is() {
        assert_eq!(
            open_look(0.0),
            Look {
                alpha: 0.0,
                zoom: OPEN_ZOOM
            }
        );
        assert_eq!(
            open_look(1.0),
            Look {
                alpha: 1.0,
                zoom: 1.0
            }
        );
        let half = open_look(0.5);
        assert!(half.alpha > 0.0 && half.alpha < 1.0);
        assert!(half.zoom > OPEN_ZOOM && half.zoom < 1.0);
    }

    #[test]
    fn a_closing_window_goes_from_as_it_is_to_nothing() {
        assert_eq!(
            close_look(0.0),
            Look {
                alpha: 1.0,
                zoom: 1.0
            }
        );
        assert_eq!(
            close_look(1.0),
            Look {
                alpha: 0.0,
                zoom: CLOSE_ZOOM
            }
        );
    }

    #[test]
    fn a_held_workspace_follows_the_fingers_in_from_its_side() {
        // Coming in from the right: off screen, then half-way, then in.
        assert_eq!(held_shift(1, 0.0, 1000), (1000, 0));
        assert_eq!(held_shift(1, 0.5, 1000), (500, -500));
        assert_eq!(held_shift(1, 1.0, 1000), (0, -1000));
        // From the left, pushing the shown one right.
        assert_eq!(held_shift(-1, 0.25, 1000), (-750, 250));
        assert_eq!(side(2, 4), 1);
        assert_eq!(side(2, 0), -1);
    }

    #[test]
    fn what_is_part_way_there_takes_part_as_long() {
        assert_eq!(for_distance(250, 1000, 1000), 250);
        assert_eq!(for_distance(250, -500, 1000), 125);
        assert_eq!(for_distance(250, 0, 1000), 0);
        assert_eq!(for_distance(250, 3000, 1000), 250);
    }

    #[test]
    fn zero_milliseconds_is_already_there() {
        let start = Instant::now();
        let m = Move {
            from: A,
            start,
            ms: 0,
        };
        assert_eq!(m.at(B, start), (B, true));
    }
}
