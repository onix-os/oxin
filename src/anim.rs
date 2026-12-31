//! Animations: windows glide to a new place in the layout instead of
//! jumping there, and open and close in a style (a fade, the rain, a tube
//! switching off and on, burning, dissolving); workspaces slide in and out
//! (`oxin.animations`).
//!
//! Layout code says where a window goes (`place`); this module decides
//! whether it gets there at once or over about `oxin.animations.layout`
//! milliseconds, and `tick`, run before every output frame, moves it along.
//! The target stays in `Toplevel::x/y/w/h`, which is what the rest of 0xin
//! reads (directional focus, tile drags, `0xinctl windows`); only the scene
//! node, the border and the drawn content follow the animation.
//!
//! Windows and workspaces move on springs (`kine::spring::Spring`, from the
//! animation crate 0xin shares with the user's other tools): they speed up over a
//! frame or two rather than jump into motion, slow down gently, and a new
//! target mid-way carries on from where they are, as fast as they go.
//! Opening and closing run on a clock (`Timer`, kine's `Timeline`), and
//! look like the style says (`oxin.animations.style`): a fade and grow, the
//! rain, a tube switching off and on, burning away or dissolving upward,
//! each worked out by kine (`kine::effects`) and drawn by our renderer. Every frame moves things to where they are when the
//! output will show it (`output::frame_time`), not when it is drawn, so the
//! steps stay even however late the frame is handled.
//!
//! The position goes through the window's scene node, so it animates when
//! wlroots draws the frame too. The size can't: a client's buffer is the
//! size it last committed. Our renderer stretches it to the animated box
//! (`render::frame`) and the border follows that box; when wlroots draws,
//! both stay at the client's own size. Opening and closing are our
//! renderer's alone, so while wlroots draws, a window just appears and
//! disappears.
//!
//! A closing window has unmapped by the time anything is drawn, so what
//! goes is a copy of its scene tree made the moment it went
//! (`Closing`): new scene buffers holding the client's last buffers, which
//! keeps them, and their textures, alive until the copy goes.
//!
//! A workspace switch on an output slides the old workspace out and the new
//! one in (`Slide`): both are shown while it runs, every window shifted
//! sideways by its workspace's `shift` on top of where it is drawn, and our
//! renderer cuts them to the output's box so neither shows on the output
//! next to it. wlroots can't cut them, so while it draws the switch is
//! instant. Our renderer cuts a window that opens, closes or glides to its
//! output's box as well (`bounds`): a dissolve lifting off the top of an
//! output, or a window gliding over to another, shows on that output
//! alone, not on the one next to it. A touchpad swipe holds a slide part-way, at wherever the fingers
//! are (`hold_start`, `hold_move`), until they lift.

use std::os::raw::c_void;
use std::time::Instant;

use kine::clock::{Dir, Timeline};
use kine::effects::crt::CrtCollapse;
use kine::effects::fade::{FadeZoom, DEFAULT_MIN_ZOOM};
use kine::effects::rain::Rain;
// Each edge rounds on its own, so it moves smoothly by itself, rather than
// the right edge following two roundings (of `x` and `w`) and wobbling.
use kine::spring::{
    edges_to_rect as rect_of, rect_to_edges as edges, Spring, SpringParams, VelocityTracker,
};

use crate::config::AnimStyle;
use crate::state::{GrabMode, Server, Toplevel};
use crate::wlr;

/// A window's box in layout coordinates: kine's, which its springs and rain
/// work in.
pub(crate) type Rect = kine::spring::RectI32;

/// The spring a window or workspace moves on, set to `ms` milliseconds:
/// critically damped, so from rest it speeds up smoothly, is 99.5% of the
/// way there by then, slows down gently and never goes past. A new target
/// mid-way carries on from where it is and as fast as it goes (speed away
/// from the target dropped, towards it capped at what just gets there), and
/// it has arrived within half a pixel and below 30 px/s, or after four
/// times `ms` whatever it does.
fn spring(ms: u32) -> SpringParams {
    SpringParams::critically_damped_ms(ms)
}

/// A window gliding to its place in the layout: its edges on springs.
type Move = Spring<4>;

/// A window opening (`Dir::In`) or closing (`Dir::Out`): kine's timeline,
/// which also holds a seed of its own, so no two windows rain alike; and
/// the style it started in, which it keeps to the end, whatever a reload
/// sets meanwhile.
#[derive(Clone, Copy)]
struct Timer {
    line: Timeline,
    style: AnimStyle,
}

/// How a window is drawn, besides where: at `alpha`; scaled by `zoom`
/// (across, down) about the centre of its box, border and menus included;
/// at a brightness (`bright`) with `scanlines` over it; cut to what the
/// `rain` over it has uncovered; or burning or dissolving (`effect`). Our
/// renderer's alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub(crate) alpha: f32,
    pub(crate) zoom: (f64, f64),
    /// 1 as it is; below that darker; above it washed towards white, all
    /// white at 2, like an overdriven tube.
    pub(crate) bright: f32,
    /// How much every other line of pixels is darkened, 0 to 1: a tube's.
    pub(crate) scanlines: f32,
    pub(crate) rain: Option<Rain>,
    /// Drawn whole into a texture of its own first, and from there burnt
    /// or taken apart. The rest of the look is then a fade, for a renderer
    /// that can't (`render::frame`).
    pub(crate) effect: Option<Effect>,
}

/// What a window drawn into a texture of its own (`Look::effect`) has done
/// to it, `t` of the way (0 whole, 1 gone; opening plays it backwards):
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Effect {
    /// burning away like paper from the bottom up, a glowing rim eating
    /// into it and the ash drifting up (`kine::effects::ember`, kine's
    /// GLSL, per pixel);
    Burn { t: f32, seed: u32 },
    /// coming apart in cells that lift off column by column, shimmer into
    /// glyphs and evaporate, leaving a wake (`kine::effects::dissolve`).
    Lift { t: f32, seed: u64 },
}

impl Look {
    /// As it is: opaque, full size, nothing over it.
    pub(crate) const PLAIN: Look = Look {
        alpha: 1.0,
        zoom: (1.0, 1.0),
        bright: 1.0,
        scanlines: 0.0,
        rain: None,
        effect: None,
    };

    /// Whether it is scaled at all.
    pub(crate) fn zoomed(&self) -> bool {
        self.zoom != (1.0, 1.0)
    }

    /// Whether its colours change (`bright`, `scanlines`).
    pub(crate) fn toned(&self) -> bool {
        self.bright != 1.0 || self.scanlines > 0.0
    }
}

/// How `t` has a window look at `now`, in its style. kine works each out:
/// - `fade` fades and grows it in, fades and shrinks it out, on an ease-out
///   curve (`FadeZoom`);
/// - `rain` has glyphs fall down it on hexe's curves, quick-then-settling in,
///   slow-quick-slow out (`Rain`);
/// - `crt` squashes it to a bright line and the line to a dot that fades, as
///   a tube switching off, and plays that backwards to switch it on
///   (`CrtCollapse`, which eases each half itself);
/// - `ember` burns it away, `dissolve` lifts it off in cells (`Effect`),
///   both evenly over the time, and backwards to bring it in; with a fade
///   for a renderer that can't draw them.
fn look_at(t: &Timer, now: Instant) -> Look {
    match t.style {
        AnimStyle::Rain => Look {
            rain: Some(Rain::from_timeline(&t.line, now)),
            ..Look::PLAIN
        },
        AnimStyle::Crt => {
            let f = CrtCollapse::default().frame(t.line.t_out(now));
            Look {
                alpha: f.alpha,
                zoom: (f64::from(f.scale_x), f64::from(f.scale_y)),
                bright: f.brightness,
                scanlines: f.scanline_intensity,
                ..Look::PLAIN
            }
        }
        // The config only takes the styles 0xin draws
        // (`config::DRAWN_STYLES`); anything else fades.
        style => {
            let f = FadeZoom::from_timeline(&t.line, now, DEFAULT_MIN_ZOOM);
            let at = t.line.t_out(now);
            Look {
                alpha: f.alpha,
                zoom: (f.zoom, f.zoom),
                effect: match style {
                    AnimStyle::Ember => Some(Effect::Burn {
                        t: at,
                        seed: t.line.seed32(),
                    }),
                    AnimStyle::Dissolve => Some(Effect::Lift {
                        t: at,
                        seed: t.line.seed,
                    }),
                    _ => None,
                },
                ..Look::PLAIN
            }
        }
    }
}

/// The timer for a window starting to open (`Dir::In`) or close over `ms`,
/// in the configured style.
fn start_timer(server: &Server, dir: Dir, ms: u32) -> Timer {
    Timer {
        line: Timeline::start(dir, ms, Instant::now()),
        style: server.config.animations.style,
    }
}

/// A window that has closed, still drawn while it goes: a
/// flat copy of its scene tree as it was when it went (`close`).
pub(crate) struct Closing {
    tree: *mut wlr::wlr_scene_tree,
    /// Its window box's size, to round and scale it by.
    size: (i32, i32),
    /// Whether its corners were rounded (not when fullscreen).
    round: bool,
    timer: Timer,
    look: Look,
    /// The box of the output it closed on, which it is cut to (`bounds`).
    bounds: Option<Rect>,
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
/// whether it is rounded, look, and the box it is cut to.
#[allow(clippy::type_complexity)]
pub(crate) fn closing(
    server: &Server,
) -> impl Iterator<
    Item = (
        *mut wlr::wlr_scene_tree,
        (i32, i32),
        bool,
        Look,
        Option<Rect>,
    ),
> + '_ {
    server
        .closing
        .iter()
        .map(|c| (c.tree, c.size, c.round, c.look, c.bounds))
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
    motion: Spring<2>,
    /// Those shifts as drawn now.
    shift: (i32, i32),
    /// Held by a swipe: `from` is what it drags into view, `to` what the
    /// output still shows, and the shifts follow the fingers, not the
    /// spring.
    held: Option<VelocityTracker<2>>,
}

impl Slide {
    /// Its shifts at `now`, exactly, and how fast they go: the fingers'
    /// while held.
    fn state(&self, now: Instant) -> ([f64; 2], [f64; 2]) {
        match self.held {
            Some(h) => (h.position(), h.velocity_at(now)),
            None => self.motion.at(now),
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
/// again: bring it in, in the configured style. Only our renderer can draw
/// that.
pub(crate) unsafe fn open(server: &Server, tl: *mut Toplevel) {
    let ms = server.config.animations.open;
    if ms == 0 || !server.own_render.active() {
        return;
    }
    let timer = start_timer(server, Dir::In, ms);
    (*tl).anim.opening = Some(timer);
    // As it starts, until the first tick has moved it on.
    (*tl).anim.look = Some(look_at(&timer, timer.line.start));
    redraw_all(server);
}

/// `tl` is about to unmap, or a scratchpad to hide: keep drawing it as it
/// is now while it goes, in the configured style. Only for a window on
/// screen, and only our renderer can draw it.
pub(crate) unsafe fn close(server: &mut Server, tl: *mut Toplevel) {
    let ms = server.config.animations.close;
    let node: *mut wlr::wlr_scene_node = &mut (*(*tl).scene_tree).node;
    if ms == 0 || !server.own_render.active() || !(*node).enabled {
        return;
    }
    let Some(size) = crate::window::window_box(tl) else {
        return;
    };
    let tree = wlr::wlr_scene_tree_create((*node).parent);
    if tree.is_null() {
        return;
    }
    // In the window's place: same layer, just above it, where it is drawn.
    wlr::wlr_scene_node_set_position(&mut (*tree).node, (*node).x, (*node).y);
    wlr::wlr_scene_node_place_above(&mut (*tree).node, node);
    let surface = crate::window::surface(tl);
    copy_children((*tl).scene_tree, tree, (0, 0), true, surface);
    let round = server.config.corner_radius > 0 && !(*tl).fullscreen;
    let timer = start_timer(server, Dir::Out, ms);
    server.closing.push(Closing {
        tree,
        size,
        round,
        timer,
        look: look_at(&timer, timer.line.start),
        bounds: output_box_at(server, target(tl)),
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
    let slide = Slide {
        output,
        from,
        to,
        bounds,
        motion: Spring::new(start, speed, end, now, spring(ms)),
        shift: rounded(start),
        held: None,
    };
    begin(server, slide);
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
    let slide = Slide {
        output,
        from: other,
        to: shown,
        bounds,
        motion: Spring::new(at, [0.0; 2], at, now, spring(0)),
        shift: rounded(at),
        // The fingers' speed, smoothed over 30 ms against uneven touchpad
        // events, and none once they have been still for 100 ms.
        held: Some(VelocityTracker::new(at, now)),
    };
    begin(server, slide);
}

/// Add `slide`, with its windows' scene nodes where it says they are drawn.
/// `place` works out where a window rests from its node and the slide's
/// shift: were they to disagree, the `refresh` that follows would take the
/// difference for a move, and glide the window across the slide.
unsafe fn begin(server: &mut Server, slide: Slide) {
    let (from, to, shift) = (slide.from, slide.to, slide.shift);
    server.slides.push(slide);
    shift_windows(server, from, shift.0);
    shift_windows(server, to, shift.1);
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
    s.motion = Spring::new(at, going, end, now, spring(ms));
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
unsafe fn slide_bounds(server: &Server, tl: *mut Toplevel) -> Option<Rect> {
    server
        .slides
        .iter()
        .find(|s| on(server, s.from, tl) || on(server, s.to, tl))
        .map(|s| s.bounds)
}

/// The box `tl` is cut to, for the renderer: while its workspace slides,
/// that output's; while it opens or glides, that of the output under the
/// middle of where it is going. So an effect that reaches past the edge
/// (a dissolve lifting off the top), or a window gliding over from another
/// output, shows on that output alone. None when it is drawn as it is: a
/// window resting across two outputs shows on both.
pub(crate) unsafe fn bounds(server: &Server, tl: *mut Toplevel) -> Option<Rect> {
    if let Some(b) = slide_bounds(server, tl) {
        return Some(b);
    }
    let a = &(*tl).anim;
    if a.moving.is_none() && a.look.is_none() {
        return None;
    }
    output_box_at(server, target(tl))
}

/// The box, in layout coordinates, of the output under the middle of `r`.
fn output_box_at(server: &Server, r: Rect) -> Option<Rect> {
    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
    server
        .outputs
        .iter()
        .find(|o| x >= o.x && x < o.x + o.w && y >= o.y && y < o.y + o.h)
        .map(|o| Rect {
            x: o.x,
            y: o.y,
            w: o.w,
            h: o.h,
        })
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
        Some(m) if m.target() == edges(to) => {
            set_target(tl, to);
            return;
        }
        // On its way elsewhere: on from where it is, as fast as it goes.
        Some(m) => m.retarget(edges(to), now, spring(ms)),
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
            Move::new(edges(from), [0.0; 4], edges(to), now, spring(ms))
        }
    };
    (*tl).anim.moving = Some(m);
    set_target(tl, to);
    redraw_all(server);
}

unsafe fn set_target(tl: *mut Toplevel, to: Rect) {
    ((*tl).x, (*tl).y, (*tl).w, (*tl).h) = (to.x, to.y, to.w, to.h);
    // Where it is going, not where it is drawn on the way: an X11 app
    // places its menus by it.
    crate::window::placed(tl);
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
                if t.line.is_finished(now) {
                    (*tl).anim.opening = None;
                    (*tl).anim.look = None;
                } else {
                    (*tl).anim.look = Some(look_at(&t, now));
                }
            }
            let Some(mut m) = (*tl).anim.moving else {
                continue;
            };
            moved = true;
            // Its target changed without `place` (code that moves a window
            // to another output): head there from where it is.
            let to = edges(target(tl));
            if m.target() != to {
                m = m.retarget(to, Instant::now(), spring(layout_ms));
            }
            let r = if m.arrived_px(now) {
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
        if s.motion.arrived_px(now) {
            shift_windows(server, s.from, 0);
            shift_windows(server, s.to, 0);
            slid_out.push(s.from);
            // Whatever slid in is where it stays, under a cursor that was
            // pointed at what was there before; even when what slid out was
            // empty, and is gone by now.
            arrived_any = true;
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
        if c.timer.line.is_finished(now) {
            wlr::wlr_scene_node_destroy(&mut (*c.tree).node);
            return false;
        }
        c.look = look_at(&c.timer, now);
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
        // And a window the hand moved the pointer onto while what slid in
        // was away gets focus now (`workspaces::shown_again`).
        crate::cursor::settle(server);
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

    /// A rain's layout, flattened: what shows, and every quad (box, glyph,
    /// colour bits).
    type Laid = (Vec<[i32; 4]>, Vec<([i32; 4], Option<usize>, [u32; 4])>);

    fn laid(r: Rain, w: i32, h: i32, colors: &[[f32; 3]]) -> Laid {
        use kine::effects::rain::{CELL_H, CELL_W};
        let flat = |b: Rect| [b.x, b.y, b.w, b.h];
        (
            r.visible_rects(w, h, CELL_W, CELL_H)
                .into_iter()
                .map(flat)
                .collect(),
            r.pixel_quads(w, h, CELL_W, CELL_H, colors)
                .into_iter()
                .map(|q| (flat(q.rect), q.glyph, q.color.map(f32::to_bits)))
                .collect(),
        )
    }

    /// FNV-1a over a rain's layout.
    fn fnv(hash: &mut u64, laid: &Laid) {
        let mut eat = |v: u64| {
            for byte in v.to_le_bytes() {
                *hash = (*hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        for b in &laid.0 {
            b.iter().for_each(|&v| eat(v as u32 as u64));
        }
        for (b, glyph, color) in &laid.1 {
            b.iter().for_each(|&v| eat(v as u32 as u64));
            eat(glyph.map_or(u64::MAX, |g| g as u64));
            color.iter().for_each(|&c| eat(u64::from(c)));
        }
    }

    /// The rain 0xin draws is kine's, pinned in Cargo.toml. This is what it
    /// hashes to over a fixed sweep (sizes from a pixel to a big monitor,
    /// seeds, how far along, opening and closing, flicker, palettes),
    /// recorded from the rain 0xin had of its own before, which kine's
    /// matched bit for bit. A kine release that rains differently shows up
    /// here when the pin moves: then look, and record the new value if it is
    /// meant.
    #[test]
    fn the_rain_still_falls_as_it_did() {
        const FINGERPRINT: u64 = 0xdf39_34d8_1384_a1a9;
        const PALETTES: [&[[f32; 3]]; 4] = [
            &[[0.35, 0.65, 1.0]],
            &[[0.0, 1.0, 0.4], [1.0, 0.2, 0.6]],
            &[[1.0, 1.0, 1.0], [0.1, 0.1, 0.1], [0.5, 0.25, 0.75]],
            &[
                [0.9, 0.1, 0.1],
                [0.1, 0.9, 0.1],
                [0.1, 0.1, 0.9],
                [0.6, 0.6, 0.0],
            ],
        ];
        let sizes = [
            (1, 1),
            (5, 5),
            (11, 17),
            (12, 18),
            (13, 19),
            (100, 50),
            (333, 217),
            (640, 480),
            (1280, 720),
            (2560, 1440),
        ];
        let seeds = [0, 1, 7, 0xdead_beef, u32::MAX];
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for (w, h) in sizes {
            for (n, seed) in seeds.into_iter().enumerate() {
                for step in 0..=10 {
                    for showing in [true, false] {
                        for elapsed_ms in [0, 1234] {
                            let r = Rain {
                                showing,
                                p: step as f32 / 10.0,
                                seed,
                                elapsed_ms,
                            };
                            fnv(&mut hash, &laid(r, w, h, PALETTES[n % PALETTES.len()]));
                        }
                    }
                }
            }
        }
        assert_eq!(hash, FINGERPRINT, "{hash:#x}");
    }

    #[test]
    fn the_curve_starts_fast_and_lands_on_one() {
        use kine::clock::ease_out_cubic;
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(2.0), 1.0, "past the end stays there");
        assert_eq!(ease_out_cubic(-1.0), 0.0);
        // Ease-out: more than half way at half time.
        assert!(ease_out_cubic(0.5) > 0.8);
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
        let m = Move::new(edges(A), [0.0; 4], edges(B), start, spring(200));
        assert_eq!(rect_of(m.at(start).0), A);
        assert!(!m.arrived_px(start));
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
        let gone = (200..800).find(|&t| m.arrived_px(start + ms(t))).unwrap();
        assert!(gone < 320, "arrived at {gone}ms");
        assert_eq!(rect_of(m.at(start + ms(gone)).0), B);
    }

    #[test]
    fn a_new_target_mid_way_carries_on_without_a_jerk() {
        let start = Instant::now();
        let m = Move::new(edges(A), [0.0; 4], edges(B), start, spring(200));
        let now = start + ms(50);
        let (here, speed) = m.at(now);
        // Further the same way: from where it is, as fast as it goes.
        let further = Rect { x: 400, ..B };
        let next = m.retarget(edges(further), now, spring(200));
        let (there, going) = next.at(now);
        assert!(same(there, here), "no jump: {there:?} {here:?}");
        assert!((going[0] - speed[0]).abs() < 1e-6, "no jerk");
        assert!(going[0] > 0.0);
        // Back the other way: it stops and comes back, rather than carry on
        // past where it now belongs.
        let back = m.retarget(edges(A), now, spring(200));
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
        let m = Spring::new([0.0], [100_000.0], [10.0], start, spring(200));
        for t in 0..1000 {
            let x = m.at(start + ms(t)).0[0];
            assert!(x <= 10.0 + 1e-9, "{x} at {t}ms");
        }
        assert!(m.arrived_px(start + ms(300)));
    }

    #[test]
    fn a_motion_gets_only_so_long() {
        let start = Instant::now();
        let m = Spring::new([0.0], [0.0], [1e12], start, spring(100));
        assert!(!m.arrived_px(start + ms(399)));
        assert!(m.arrived_px(start + ms(400)));
    }

    #[test]
    fn fingers_let_go_at_their_speed_unless_they_stopped() {
        let start = Instant::now();
        let mut h = VelocityTracker::new([1000.0, 0.0], start);
        // 10 px every 10 ms: 1000 px a second.
        for i in 1..=20u32 {
            let d = f64::from(i) * 10.0;
            h.follow([1000.0 - d, -d], start + ms(u64::from(i) * 10));
        }
        let now = start + ms(200);
        let v = h.velocity_at(now);
        assert!(
            (v[0] + 1000.0).abs() < 10.0 && (v[1] + 1000.0).abs() < 10.0,
            "{v:?}"
        );
        assert_eq!(h.velocity_at(now + ms(150)), [0.0; 2]);
    }

    /// A timer in `style` that started at `start` and takes 400 ms.
    fn timer(style: AnimStyle, dir: Dir, start: Instant) -> Timer {
        Timer {
            line: Timeline::with_seed(dir, 400, 3, start),
            style,
        }
    }

    #[test]
    fn a_fading_window_comes_from_nothing_and_goes_to_nothing() {
        let start = Instant::now();
        let open = timer(AnimStyle::Fade, Dir::In, start);
        let at = |t: &Timer, n| look_at(t, start + ms(n));
        assert_eq!(
            at(&open, 0),
            Look {
                alpha: 0.0,
                zoom: (0.9, 0.9),
                ..Look::PLAIN
            }
        );
        assert_eq!(at(&open, 400), Look::PLAIN);
        let half = at(&open, 200);
        // On the ease-out curve: more than half-way at half time.
        assert!(half.alpha > 0.8 && half.alpha < 1.0, "{half:?}");
        assert!(half.zoom.0 > 0.9 && half.zoom.0 < 1.0 && half.zoom.0 == half.zoom.1);

        let close = timer(AnimStyle::Fade, Dir::Out, start);
        assert_eq!(at(&close, 0), Look::PLAIN);
        assert_eq!(
            at(&close, 400),
            Look {
                alpha: 0.0,
                zoom: (0.9, 0.9),
                ..Look::PLAIN
            }
        );
    }

    #[test]
    fn a_window_rains_in_and_out_on_hexes_curves() {
        let start = Instant::now();
        let at = |dir, n| {
            let look = look_at(&timer(AnimStyle::Rain, dir, start), start + ms(n));
            assert_eq!((look.alpha, look.zoom), (1.0, (1.0, 1.0)), "only the rain");
            look.rain.expect("raining")
        };
        let first = at(Dir::In, 0);
        assert_eq!((first.p, first.seed), (0.0, 3));
        assert!(first.showing);
        assert_eq!(at(Dir::In, 400).p, 1.0);
        // In settles quickly; out starts slowly.
        assert!(at(Dir::In, 100).p > 0.25);
        assert!(at(Dir::Out, 100).p < 0.25);
        assert!(!at(Dir::Out, 100).showing);
        assert_eq!(at(Dir::Out, 250).elapsed_ms, 250);
    }

    #[test]
    fn a_tube_squashes_to_a_bright_line_then_a_dot_and_back() {
        let start = Instant::now();
        let close = timer(AnimStyle::Crt, Dir::Out, start);
        let at = |t: &Timer, n| look_at(t, start + ms(n));
        assert_eq!(at(&close, 0), Look::PLAIN);
        // Squashing (kine splits the two halves at 55%): flatter, brighter,
        // scanlines showing, still all there.
        let squash = at(&close, 150);
        assert!(squash.zoom.1 < 0.5 && squash.zoom.0 >= 1.0, "{squash:?}");
        assert!(squash.bright > 1.5 && squash.scanlines > 0.5 && squash.alpha == 1.0);
        // Then a line narrowing to a dot, fading out.
        let dot = at(&close, 370);
        assert!(dot.zoom.1 <= 0.02 && dot.zoom.0 < 0.5, "{dot:?}");
        assert!(dot.alpha > 0.0 && dot.alpha < 1.0);
        assert_eq!(at(&close, 400).alpha, 0.0);
        assert!(at(&close, 150).rain.is_none());

        // Switching on plays the same backwards.
        let open = timer(AnimStyle::Crt, Dir::In, start);
        assert_eq!(at(&open, 0).alpha, 0.0);
        assert_eq!(at(&open, 250), at(&close, 150));
        assert_eq!(at(&open, 400), Look::PLAIN);
    }

    #[test]
    fn a_window_burns_or_lifts_off_evenly_with_a_fade_to_fall_back_on() {
        let start = Instant::now();
        let at = |style, dir, t: u64| look_at(&timer(style, dir, start), start + ms(t));
        let fade = |dir, t| look_at(&timer(AnimStyle::Fade, dir, start), start + ms(t));
        // Evenly, out and back in, on the timer's seed.
        let seed = timer(AnimStyle::Ember, Dir::Out, start).line.seed32();
        assert_eq!(
            at(AnimStyle::Ember, Dir::Out, 100).effect,
            Some(Effect::Burn { t: 0.25, seed })
        );
        assert_eq!(
            at(AnimStyle::Dissolve, Dir::In, 100).effect,
            Some(Effect::Lift { t: 0.75, seed: 3 })
        );
        for style in [AnimStyle::Ember, AnimStyle::Dissolve] {
            for (dir, t) in [(Dir::Out, 150), (Dir::In, 300)] {
                let look = at(style, dir, t);
                assert_eq!(
                    (look.alpha, look.zoom),
                    (fade(dir, t).alpha, fade(dir, t).zoom)
                );
                assert!(look.rain.is_none() && !look.toned());
            }
        }
        assert_eq!(fade(Dir::Out, 150).effect, None);
    }

    #[test]
    fn the_look_follows_the_style_its_timer_started_in() {
        // What a timer started in, not what the config says now.
        let start = Instant::now();
        let t = timer(AnimStyle::Crt, Dir::Out, start);
        assert!(look_at(&t, start + ms(150)).toned());
        assert!(!look_at(&timer(AnimStyle::Fade, Dir::Out, start), start + ms(150)).toned());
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

    /// The fingers let go part-way: laying out again, as a switch does, must
    /// not send windows that are where they belong gliding off on their own.
    #[test]
    fn a_switch_from_part_way_moves_no_window_in_its_workspace() {
        unsafe {
            let at = |s: &Server, tl: *mut Toplevel| {
                let node = &(*(*tl).scene_tree).node;
                (node.x - shift_of(s, tl), node.y)
            };
            let scene = wlr::wlr_scene_create();
            let tl = crate::tiling::tests::toplevel_at(10, 20, 100, 50);
            (*tl).scene_tree = wlr::wlr_scene_tree_create(&mut (*scene).tree);
            (*tl).anim.placed = true;
            crate::scene::set_tree_position((*tl).scene_tree, 10, 20);
            let mut server = crate::tiling::tests::server_with(vec![tl]);
            server.config.animations.layout = 200;

            let (now, shift) = (Instant::now(), [-500.0, 500.0]);
            let slide = Slide {
                output: std::ptr::null_mut(),
                from: 0,
                to: 1,
                bounds: A,
                motion: Spring::new(shift, [0.0; 2], [-1000.0, 0.0], now, spring(200)),
                shift: rounded(shift),
                held: None,
            };
            begin(&mut server, slide);
            assert_eq!(
                (*(*tl).scene_tree).node.x,
                -490,
                "drawn where it was let go"
            );
            place(&server, tl, target(tl));
            assert!((*tl).anim.moving.is_none());
            assert_eq!(at(&server, tl), (10, 20));

            wlr::wlr_scene_node_destroy(&mut (*scene).tree.node);
            drop(Box::from_raw(tl));
        }
    }

    #[test]
    fn zero_milliseconds_is_already_there() {
        let start = Instant::now();
        let m = Move::new(edges(A), [0.0; 4], edges(B), start, spring(0));
        assert!(m.arrived_px(start));
    }
}
