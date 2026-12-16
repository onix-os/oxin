//! Animations: windows glide to a new place in the layout instead of
//! jumping there, fade and grow in as they open, and fade and shrink out as
//! they close; workspaces slide in and out (`oxin.animations`).
//!
//! Layout code says where a window goes (`place`); this module decides
//! whether it gets there at once or over about `oxin.animations.layout`
//! milliseconds, and `tick`, run before every output frame, moves it along.
//! The target stays in `Toplevel::x/y/w/h`, which is what the rest of 0xin
//! reads (directional focus, tile drags, `0xinctl windows`); only the scene
//! node, the border and the drawn content follow the animation.
//!
//! Windows and workspaces move on springs (`Motion`): they speed up over a
//! frame or two rather than jump into motion, slow down gently, and a new
//! target mid-way carries on from where they are, as fast as they go.
//! Opening and closing, which only fade and scale or rain (`rain`), run on
//! a clock and a curve (`Timer`). Every frame moves things to where they are when the
//! output will show it (`output::frame_time`), not when it is drawn, so the
//! steps stay even however late the frame is handled.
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

use crate::config::AnimStyle;
use crate::rain::Rain;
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

/// The curve opening and closing follow: quick at first, settling gently
/// (cubic ease-out). `t` and the result run from 0 to 1.
pub(crate) fn ease_out(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// How far along, eased by `curve`, an animation of `ms` milliseconds that
/// started at `start` is at `now`: 1 once it is over.
fn progress(start: Instant, ms: u32, now: Instant, curve: fn(f64) -> f64) -> f64 {
    if ms == 0 {
        return 1.0;
    }
    let elapsed = now.saturating_duration_since(start).as_secs_f64() * 1000.0;
    curve(elapsed / f64::from(ms))
}

/// How quickly a spring set to `ms` milliseconds pulls (per second): from
/// rest it is 99.5% of the way there by then, half-way and nine-tenths of
/// the way about when the cubic ease-out it replaced was, but it speeds up
/// over a frame or two instead of starting at full speed.
fn rate(ms: u32) -> f64 {
    7.43 * 1000.0 / f64::from(ms.max(1))
}

/// Below this speed (pixels a second), and within half a pixel of where it
/// is going, a spring has arrived.
const STILL: f64 = 30.0;

/// How many times its set time a spring may run at most, whatever it does:
/// one from rest settles within about 1.6 times, however far it goes.
const LONGEST: u32 = 4;

/// Values (a window's edges, a workspace's shifts) on their way to `to`,
/// each pulled there by a critically damped spring: from rest it speeds up
/// smoothly, slows down gently, and never goes past. A new target mid-way
/// (`retarget`) carries on from where they are and as fast as they go
/// towards it, so nothing jumps or jerks.
#[derive(Clone, Copy, Debug)]
struct Motion<const N: usize> {
    to: [f64; N],
    /// How far from `to` each one was at `start`, and how fast it went
    /// (per second).
    offset: [f64; N],
    speed: [f64; N],
    start: Instant,
    rate: f64,
    ms: u32,
}

impl<const N: usize> Motion<N> {
    /// From `from`, going `speed`, to `to`, from `start` on, on a spring set
    /// to `ms`. Speed away from `to` is dropped: what changes course stops
    /// and comes back, rather than carry on past where it belongs. Speed
    /// towards it is capped at what takes it just all the way there.
    fn new(from: [f64; N], speed: [f64; N], to: [f64; N], start: Instant, ms: u32) -> Self {
        let rate = rate(ms);
        let mut offset = [0.0; N];
        let mut towards = [0.0; N];
        for i in 0..N {
            offset[i] = from[i] - to[i];
            if offset[i] * speed[i] < 0.0 {
                // Faster than `rate * offset` would cross `to` before
                // settling.
                let most = rate * offset[i].abs();
                towards[i] = speed[i].clamp(-most, most);
            }
        }
        Motion {
            to,
            offset,
            speed: towards,
            start,
            rate,
            ms,
        }
    }

    /// Where each one is at `now`, and how fast it goes.
    fn at(&self, now: Instant) -> ([f64; N], [f64; N]) {
        let t = now.saturating_duration_since(self.start).as_secs_f64();
        let decay = (-self.rate * t).exp();
        let (mut pos, mut speed) = (self.to, [0.0; N]);
        for i in 0..N {
            let (d, v) = (self.offset[i], self.speed[i]);
            let b = v + self.rate * d;
            pos[i] += (d + b * t) * decay;
            speed[i] = (v - self.rate * b * t) * decay;
        }
        (pos, speed)
    }

    /// Whether at `now` every one is where it is going, all but still, or
    /// has had all the time it gets.
    fn arrived(&self, now: Instant) -> bool {
        let longest = std::time::Duration::from_millis(u64::from(self.ms) * u64::from(LONGEST));
        if now.saturating_duration_since(self.start) >= longest {
            return true;
        }
        let (pos, speed) = self.at(now);
        (0..N).all(|i| (pos[i] - self.to[i]).abs() < 0.5 && speed[i].abs() < STILL)
    }

    /// Heading for `to` from `now` on, on a spring set to `ms`: from where
    /// each one is then, and as fast as it goes.
    fn retarget(&self, to: [f64; N], now: Instant, ms: u32) -> Self {
        let (pos, speed) = self.at(now);
        Self::new(pos, speed, to, now, ms)
    }
}

/// A box as its edges: left, top, right, bottom.
fn edges(r: Rect) -> [f64; 4] {
    [r.x, r.y, r.x + r.w, r.y + r.h].map(f64::from)
}

/// The box those edges, rounded, make. Each edge is rounded on its own, so
/// it moves smoothly by itself, rather than the right edge following two
/// roundings (of `x` and `w`) and wobbling.
fn rect_of(e: [f64; 4]) -> Rect {
    let [x1, y1, x2, y2] = e.map(|v| v.round() as i32);
    Rect {
        x: x1,
        y: y1,
        w: (x2 - x1).max(1),
        h: (y2 - y1).max(1),
    }
}

/// A window gliding to its place in the layout: its edges on springs.
type Move = Motion<4>;

/// An animation that isn't a move: when it started and how long it takes,
/// and for a window opening or closing in the rain, which rain.
#[derive(Clone, Copy)]
struct Timer {
    start: Instant,
    ms: u32,
    rain: Option<u32>,
}

/// How a window is drawn, besides where: at `alpha`, and scaled by `zoom`
/// about the centre of its box, border and menus included; or cut to what
/// the `rain` over it has uncovered. Our renderer's alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub(crate) alpha: f32,
    pub(crate) zoom: f64,
    pub(crate) rain: Option<Rain>,
}

/// How small an opening window starts.
const OPEN_ZOOM: f64 = 0.9;

/// An opening window `e` of the way in.
fn open_look(e: f64) -> Look {
    Look {
        alpha: e as f32,
        zoom: OPEN_ZOOM + (1.0 - OPEN_ZOOM) * e,
        rain: None,
    }
}

/// How small a closing window ends.
const CLOSE_ZOOM: f64 = 0.9;

/// A closing window `e` of the way out.
fn close_look(e: f64) -> Look {
    Look {
        alpha: (1.0 - e) as f32,
        zoom: 1.0 - (1.0 - CLOSE_ZOOM) * e,
        rain: None,
    }
}

/// A window opening (`showing`) or closing in rain `seed`, `t` of the way
/// through: hexe's curves, quick-then-settling in, slow-quick-slow out.
fn rain_look(showing: bool, t: &Timer, now: Instant) -> Look {
    let curve = if showing {
        crate::rain::ease_out_quad
    } else {
        crate::rain::ease_in_out_quad
    };
    let elapsed = now.saturating_duration_since(t.start).as_millis();
    Look {
        alpha: 1.0,
        zoom: 1.0,
        rain: Some(Rain {
            showing,
            p: progress(t.start, t.ms, now, curve) as f32,
            seed: t.rain.unwrap_or(0),
            elapsed_ms: elapsed.min(u128::from(u32::MAX)) as u32,
        }),
    }
}

/// A new rain for each window that opens or closes, so no two fall alike.
fn next_rain() -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    n.wrapping_mul(0x9e37_79b9) ^ nanos
}

/// The timer for a window starting to open or close over `ms`, raining if
/// that is the style.
fn start_timer(server: &Server, ms: u32) -> Timer {
    Timer {
        start: Instant::now(),
        ms,
        rain: (server.config.animations.style == AnimStyle::Rain).then(next_rain),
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
    /// How far right `from` and `to` are shifted, on their way to where
    /// they end up: `from` off the output, `to` at 0.
    motion: Motion<2>,
    /// Those shifts as drawn now.
    shift: (i32, i32),
    /// Held by a swipe: `from` is what it drags into view, `to` what the
    /// output still shows, and the shifts follow the fingers, not the
    /// spring.
    held: Option<Held>,
}

impl Slide {
    /// Its shifts at `now`, exactly, and how fast they go: the fingers'
    /// while held.
    fn state(&self, now: Instant) -> ([f64; 2], [f64; 2]) {
        match self.held {
            Some(h) => (h.shift, h.speed_at(now)),
            None => self.motion.at(now),
        }
    }
}

/// Where the fingers hold a slide's shifts, when they last moved them, and
/// how fast (per second), so letting go carries on at their speed.
#[derive(Clone, Copy)]
struct Held {
    shift: [f64; 2],
    at: Instant,
    speed: [f64; 2],
}

/// Fingers that haven't moved for this long let go at rest.
const FINGERS_STILL: std::time::Duration = std::time::Duration::from_millis(100);

/// Over about how long (seconds) the fingers' speed is smoothed, against
/// the unevenness of touchpad events.
const FINGERS_SMOOTH: f64 = 0.03;

impl Held {
    fn new(shift: [f64; 2], now: Instant) -> Self {
        Held {
            shift,
            at: now,
            speed: [0.0; 2],
        }
    }

    /// The fingers have the shifts at `shift` at `now`.
    fn follow(&mut self, shift: [f64; 2], now: Instant) {
        let dt = now.saturating_duration_since(self.at).as_secs_f64();
        if dt > 0.0 {
            let k = 1.0 - (-dt / FINGERS_SMOOTH).exp();
            for ((speed, to), from) in self.speed.iter_mut().zip(shift).zip(self.shift) {
                *speed += k * ((to - from) / dt - *speed);
            }
            self.at = now;
        }
        self.shift = shift;
    }

    /// How fast they go at `now`: still, once they haven't moved for a bit.
    fn speed_at(&self, now: Instant) -> [f64; 2] {
        if now.saturating_duration_since(self.at) > FINGERS_STILL {
            [0.0; 2]
        } else {
            self.speed
        }
    }
}

/// Shifts as drawn: to whole pixels.
fn rounded(s: [f64; 2]) -> (i32, i32) {
    (s[0].round() as i32, s[1].round() as i32)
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
fn held_shift(side: i32, p: f64, w: i32) -> [f64; 2] {
    let at = |f: f64| f64::from(side * w) * f;
    [at(1.0 - p), at(-p)]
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

/// `tl` has just been shown for the first time, or a scratchpad shown
/// again: fade and grow it in, or let the rain uncover it. Only our
/// renderer can draw that.
pub(crate) unsafe fn open(server: &Server, tl: *mut Toplevel) {
    let ms = server.config.animations.open;
    if ms == 0 || !server.own_render.active() {
        return;
    }
    let timer = start_timer(server, ms);
    (*tl).anim.opening = Some(timer);
    // Not drawn at all until the first tick has worked out how.
    (*tl).anim.look = Some(match timer.rain {
        Some(_) => rain_look(true, &timer, timer.start),
        None => open_look(0.0),
    });
    redraw_all(server);
}

/// `tl` is about to unmap, or a scratchpad to hide: keep drawing it as it
/// is now, fading and shrinking out, or wiped away by the rain. Only for a
/// window on screen, and only our renderer can draw it.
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
    let timer = start_timer(server, ms);
    server.closing.push(Closing {
        tree,
        size,
        round,
        timer,
        look: match timer.rain {
            Some(_) => rain_look(false, &timer, timer.start),
            None => close_look(0.0),
        },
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
    let now = Instant::now();
    let mut start = [0.0, f64::from(dir * bounds.w)];
    let mut speed = [0.0; 2];
    // Going on from the switch before, or the swipe that held it: whichever
    // of these was on its way in or out starts where it is, as fast as it
    // went.
    if let Some(b) = before {
        let (at, going) = b.state(now);
        for (i, ws) in [b.from, b.to].into_iter().enumerate() {
            if ws == from {
                (start[0], speed[0]) = (at[i], going[i]);
            } else if ws == to {
                (start[1], speed[1]) = (at[i], going[i]);
            }
        }
    }
    let end = [f64::from(-dir * bounds.w), 0.0];
    let ms = for_distance(ms, start[1].round() as i32, bounds.w);
    server.slides.push(Slide {
        output,
        from,
        to,
        bounds,
        motion: Motion::new(start, speed, end, now, ms),
        shift: rounded(start),
        held: None,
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
    let at = held_shift(side(shown, other), 0.0, bounds.w);
    let now = Instant::now();
    server.slides.push(Slide {
        output,
        from: other,
        to: shown,
        bounds,
        motion: Motion::new(at, [0.0; 2], at, now, 0),
        shift: rounded(at),
        held: Some(Held::new(at, now)),
    });
}

/// The swipe has dragged its workspace `p` (0 to 1) of the way in.
pub(crate) unsafe fn hold_move(server: &mut Server, p: f64) {
    let Some(s) = server.slides.iter_mut().find(|s| s.held.is_some()) else {
        return;
    };
    let at = held_shift(side(s.to, s.from), p, s.bounds.w);
    if let Some(h) = &mut s.held {
        h.follow(at, Instant::now());
    }
    s.shift = rounded(at);
    let (from, to, shift) = (s.from, s.to, s.shift);
    shift_windows(server, from, shift.0);
    shift_windows(server, to, shift.1);
    redraw_all(server);
}

/// The output a swipe holds a slide on, and the workspace it drags in.
pub(crate) fn held(server: &Server) -> Option<(usize, usize)> {
    let s = server.slides.iter().find(|s| s.held.is_some())?;
    let out = server
        .outputs
        .iter()
        .position(|o| o.wlr_output == s.output)?;
    Some((out, s.from))
}

/// The swipe let go short of switching: what it dragged in slides back out,
/// from where the fingers left it and as fast as they went. (Switching is
/// `workspaces::focus`, whose slide goes on from the held one.)
pub(crate) unsafe fn let_go_back(server: &mut Server) {
    let ms = server.config.animations.workspace;
    let Some(s) = server.slides.iter_mut().find(|s| s.held.is_some()) else {
        return;
    };
    let now = Instant::now();
    let (at, going) = s.state(now);
    s.held = None;
    let end = [f64::from(side(s.to, s.from) * s.bounds.w), 0.0];
    let ms = for_distance(ms, (end[0] - at[0]).round() as i32, s.bounds.w);
    s.motion = Motion::new(at, going, end, now, ms);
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
    let now = Instant::now();
    let m = match (*tl).anim.moving {
        // On its way there already.
        Some(m) if m.to == edges(to) => {
            set_target(tl, to);
            return;
        }
        // On its way elsewhere: on from where it is, as fast as it goes.
        Some(m) => m.retarget(edges(to), now, ms),
        // From rest where its node is: code that moves a window between
        // outputs changes its target without touching the scene.
        None => {
            let node = &(*(*tl).scene_tree).node;
            let from = Rect {
                x: node.x - shift_of(server, tl),
                y: node.y,
                ..target(tl)
            };
            if from == to {
                set_target(tl, to);
                return;
            }
            Move::new(edges(from), [0.0; 4], edges(to), now, ms)
        }
    };
    (*tl).anim.moving = Some(m);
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

/// `tl`'s output moved: the next time it is placed it is just there, not
/// gliding over from where the output was.
pub(crate) unsafe fn jump(tl: *mut Toplevel) {
    (*tl).anim.placed = false;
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
/// before each output frame, with `now` when the output will show it
/// (`output::frame_time`). While anything moves, every output redraws in
/// full: a stretched or scaled window covers other pixels than its scene
/// node says.
pub(crate) unsafe fn tick(server: &mut Server, now: Instant) {
    let (mut moved, mut arrived_any) = (false, false);
    let layout_ms = server.config.animations.layout;
    for ws in server.workspaces.values() {
        for &tl in &ws.windows {
            if let Some(t) = (*tl).anim.opening {
                moved = true;
                let e = progress(t.start, t.ms, now, ease_out);
                if e >= 1.0 {
                    (*tl).anim.opening = None;
                    (*tl).anim.look = None;
                } else if t.rain.is_some() {
                    (*tl).anim.look = Some(rain_look(true, &t, now));
                } else {
                    (*tl).anim.look = Some(open_look(e));
                }
            }
            let Some(mut m) = (*tl).anim.moving else {
                continue;
            };
            moved = true;
            // Its target changed without `place` (code that moves a window
            // to another output): head there from where it is.
            let to = edges(target(tl));
            if m.to != to {
                m = m.retarget(to, Instant::now(), layout_ms);
            }
            let r = if m.arrived(now) {
                (*tl).anim.moving = None;
                (*tl).anim.drawn = None;
                arrived_any = true;
                target(tl)
            } else {
                let r = rect_of(m.at(now).0);
                (*tl).anim.moving = Some(m);
                (*tl).anim.drawn = Some(r);
                r
            };
            set_scene_position(server, tl, r);
            crate::toplevel::apply_border(server, tl);
        }
    }
    let mut slid_out = Vec::new();
    let slides = std::mem::take(&mut server.slides);
    for mut s in slides {
        // Moved by the fingers instead (`hold_move`).
        if s.held.is_some() {
            server.slides.push(s);
            continue;
        }
        moved = true;
        if s.motion.arrived(now) {
            shift_windows(server, s.from, 0);
            shift_windows(server, s.to, 0);
            slid_out.push(s.from);
            continue;
        }
        s.shift = rounded(s.motion.at(now).0);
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
        let e = progress(c.timer.start, c.timer.ms, now, ease_out);
        if e >= 1.0 {
            wlr::wlr_scene_node_destroy(&mut (*c.tree).node);
            return false;
        }
        c.look = if c.timer.rain.is_some() {
            rain_look(false, &c.timer, now)
        } else {
            close_look(e)
        };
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

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Whether `a` and `b` are the same but for float rounding.
    fn same(a: [f64; 4], b: [f64; 4]) -> bool {
        (0..4).all(|i| (a[i] - b[i]).abs() < 1e-6)
    }

    /// How far along from `a` to `b` a value at `v` is.
    fn part(a: f64, b: f64, v: f64) -> f64 {
        (v - a) / (b - a)
    }

    #[test]
    fn a_box_is_its_edges() {
        assert_eq!(edges(B), [200.0, 100.0, 500.0, 250.0]);
        assert_eq!(rect_of(edges(A)), A);
        assert_eq!(rect_of(edges(B)), B);
        // Each edge rounds on its own: the right one is where it would be.
        assert_eq!(
            rect_of([10.4, 0.0, 110.6, 50.0]),
            Rect {
                x: 10,
                y: 0,
                w: 101,
                h: 50
            }
        );
    }

    #[test]
    fn a_move_eases_in_and_settles_about_on_time() {
        let start = Instant::now();
        let m = Move::new(edges(A), [0.0; 4], edges(B), start, 200);
        assert_eq!(rect_of(m.at(start).0), A);
        assert!(!m.arrived(start));
        let x = |t: u64| part(0.0, 200.0, m.at(start + ms(t)).0[0]);
        // Out of rest gently: a 60 Hz frame in, less than the cubic
        // ease-out's 22%; then faster, so the second frame moves further.
        assert!(x(17) > 0.05 && x(17) < 0.15, "{}", x(17));
        assert!(x(33) - x(17) > x(17));
        // About where the cubic ease-out was half-way and nine-tenths.
        assert!(x(45) > 0.45 && x(45) < 0.55, "{}", x(45));
        assert!(x(105) > 0.85 && x(105) < 0.95, "{}", x(105));
        // 99.5% at its time, and it never goes past.
        assert!((x(200) - 0.995).abs() < 0.001, "{}", x(200));
        for t in 0..1000 {
            assert!(x(t) <= 1.0);
        }
        // There within half a pixel soon after, however far: here 300.
        let gone = (200..800).find(|&t| m.arrived(start + ms(t))).unwrap();
        assert!(gone < 320, "arrived at {gone}ms");
        assert_eq!(rect_of(m.at(start + ms(gone)).0), B);
    }

    #[test]
    fn a_new_target_mid_way_carries_on_without_a_jerk() {
        let start = Instant::now();
        let m = Move::new(edges(A), [0.0; 4], edges(B), start, 200);
        let now = start + ms(50);
        let (here, speed) = m.at(now);
        // Further the same way: from where it is, as fast as it goes.
        let further = Rect { x: 400, ..B };
        let next = m.retarget(edges(further), now, 200);
        let (there, going) = next.at(now);
        assert!(same(there, here), "no jump: {there:?} {here:?}");
        assert!((going[0] - speed[0]).abs() < 1e-6, "no jerk");
        assert!(going[0] > 0.0);
        // Back the other way: it stops and comes back, rather than carry on
        // past where it now belongs.
        let back = m.retarget(edges(A), now, 200);
        assert!(same(back.at(now).0, here));
        assert_eq!(back.at(now).1, [0.0; 4]);
        for t in 1..1000 {
            let x = back.at(now + ms(t)).0[0];
            assert!(x <= here[0] + 1e-6 && x >= 0.0, "{x} at {t}ms");
        }
    }

    #[test]
    fn speed_that_would_go_past_is_capped() {
        let start = Instant::now();
        // 10 px to go at 100 000 px/s: on its own it would fly past.
        let m = Motion::new([0.0], [100_000.0], [10.0], start, 200);
        for t in 0..1000 {
            let x = m.at(start + ms(t)).0[0];
            assert!(x <= 10.0 + 1e-9, "{x} at {t}ms");
        }
        assert!(m.arrived(start + ms(300)));
    }

    #[test]
    fn a_motion_gets_only_so_long() {
        let start = Instant::now();
        let m = Motion::new([0.0], [0.0], [1e12], start, 100);
        assert!(!m.arrived(start + ms(399)));
        assert!(m.arrived(start + ms(400)));
    }

    #[test]
    fn fingers_let_go_at_their_speed_unless_they_stopped() {
        let start = Instant::now();
        let mut h = Held::new([1000.0, 0.0], start);
        // 10 px every 10 ms: 1000 px a second.
        for i in 1..=20u32 {
            let d = f64::from(i) * 10.0;
            h.follow([1000.0 - d, -d], start + ms(u64::from(i) * 10));
        }
        let now = start + ms(200);
        let v = h.speed_at(now);
        assert!(
            (v[0] + 1000.0).abs() < 10.0 && (v[1] + 1000.0).abs() < 10.0,
            "{v:?}"
        );
        assert_eq!(h.speed_at(now + ms(150)), [0.0; 2]);
    }

    #[test]
    fn an_opening_window_comes_from_nothing_to_as_it_is() {
        assert_eq!(
            open_look(0.0),
            Look {
                alpha: 0.0,
                zoom: OPEN_ZOOM,
                rain: None
            }
        );
        assert_eq!(
            open_look(1.0),
            Look {
                alpha: 1.0,
                zoom: 1.0,
                rain: None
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
                zoom: 1.0,
                rain: None
            }
        );
        assert_eq!(
            close_look(1.0),
            Look {
                alpha: 0.0,
                zoom: CLOSE_ZOOM,
                rain: None
            }
        );
    }

    #[test]
    fn a_window_rains_in_and_out_on_hexes_curves() {
        let start = Instant::now();
        let t = Timer {
            start,
            ms: 400,
            rain: Some(3),
        };
        let at = |showing, ms| {
            let look = rain_look(showing, &t, start + Duration::from_millis(ms));
            (look.alpha, look.zoom, look.rain.expect("raining"))
        };
        let (alpha, zoom, first) = at(true, 0);
        assert_eq!((alpha, zoom, first.p, first.seed), (1.0, 1.0, 0.0, 3));
        assert!(first.showing);
        assert_eq!(at(true, 400).2.p, 1.0);
        // In settles quickly; out starts slowly.
        assert!(at(true, 100).2.p > 0.25);
        assert!(at(false, 100).2.p < 0.25);
        assert!(!at(false, 100).2.showing);
        assert_eq!(at(false, 250).2.elapsed_ms, 250);
    }

    #[test]
    fn a_held_workspace_follows_the_fingers_in_from_its_side() {
        // Coming in from the right: off screen, then half-way, then in.
        assert_eq!(rounded(held_shift(1, 0.0, 1000)), (1000, 0));
        assert_eq!(rounded(held_shift(1, 0.5, 1000)), (500, -500));
        assert_eq!(rounded(held_shift(1, 1.0, 1000)), (0, -1000));
        // From the left, pushing the shown one right.
        assert_eq!(rounded(held_shift(-1, 0.25, 1000)), (-750, 250));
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
        let m = Move::new(edges(A), [0.0; 4], edges(B), start, 0);
        assert!(m.arrived(start));
    }
}
