//! Animations: windows glide to a new place in the layout instead of
//! jumping there, fade and grow in as they open, and fade and shrink out as
//! they close (`oxin.animations`).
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

/// Stop drawing every closing window now (their copies would go stale
/// across the VT switch that rebuilds every window's tree).
pub(crate) unsafe fn drop_closing(server: &mut Server) {
    for c in server.closing.drain(..) {
        wlr::wlr_scene_node_destroy(&mut (*c.tree).node);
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
                x: node.x,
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
    crate::scene::set_tree_position((*tl).scene_tree, (*tl).x, (*tl).y);
    if was_gliding {
        crate::toplevel::apply_border(server, tl);
    }
}

/// `tl` is hidden, or about to be shown from a rebuilt scene tree: the
/// next time it is placed it appears there.
pub(crate) unsafe fn forget(tl: *mut Toplevel) {
    (*tl).anim = WindowAnim::default();
}

/// Whether any window is gliding, opening or closing.
pub(crate) unsafe fn running(server: &Server) -> bool {
    !server.closing.is_empty()
        || server.workspaces.values().any(|ws| {
            ws.windows
                .iter()
                .any(|&tl| (*tl).anim.moving.is_some() || (*tl).anim.opening.is_some())
        })
}

/// Move every gliding window along to where it is at `now`, every opening
/// one in and every closing one out. Run before each output frame. While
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
            crate::scene::set_tree_position((*tl).scene_tree, r.x, r.y);
            crate::toplevel::apply_border(server, tl);
        }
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
