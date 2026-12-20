//! One output frame, drawn by 0xin instead of `wlr_scene_output_commit`.
//!
//! The scene graph is still wlroots' (positions, stacking, which surfaces
//! show), and so is its damage ring, which wlroots keeps filling as nodes
//! change. What this replaces is the drawing: the scene is walked into a list
//! of items, hidden parts are culled top-down (as Hyprland's render pass
//! does), and the rest is drawn with our own shaders straight into the
//! output's buffer — no intermediate framebuffer, but for a window that
//! burns or dissolves as it opens or closes: that one is drawn whole into a
//! texture of its own first (`Capture`), and from there onto the output.

use std::collections::HashMap;
use std::mem::{offset_of, MaybeUninit};
use std::ptr;

use super::geom::{box_transform, scale_box, scale_box_inner, Mat3, Rect, Region, Transform};
use super::gl::{self, GlTexture, GlyphQuad, Rounding, TextureDraw, Tone};

use crate::anim::{Effect, Look};
use crate::state::Server;
use crate::wlr;

/// Something to draw, in output-buffer pixels.
enum Kind {
    Rect([f32; 4]),
    Texture(TextureDraw),
    /// The rain over a window: `Rains[i].quads`.
    Glyphs(usize),
    /// A window drawn into a texture of its own, then onto the output.
    Capture(Box<Capture>),
}

/// A window drawn whole into a texture of its own (`gl::Captures`), then
/// from there onto the output as its effect says (`Look::effect`).
struct Capture {
    /// Its texture's key, with the output's: the window's scene tree.
    tree: usize,
    /// The texture's size.
    size: (i32, i32),
    /// What is drawn into it, culled, in its pixels: the window with its
    /// border, upright, at the output's scale.
    items: Vec<Item>,
    effect: Effected,
}

/// How a captured window goes onto the output, in buffer pixels:
enum Effected {
    /// burning, onto `dst` (`gl::draw_ember`, which `burn` and `drift` are
    /// for);
    Burn {
        dst: Rect,
        burn: [f32; 4],
        drift: [f32; 3],
    },
    /// in pieces from its texture, the cells still in place among them,
    /// then glyphs and tints over them (`quads`, from the rain's glyphs).
    Lift {
        pieces: Vec<GlyphQuad>,
        quads: Vec<GlyphQuad>,
    },
}

/// The room above a window that dissolves for its cells to rise into
/// (logical pixels): six of them.
const LIFT_ROOM: i32 = 6 * kine::effects::rain::CELL_H;

struct Item {
    kind: Kind,
    dst: Rect,
    /// What it may cover at most, if less than the output (a window sliding
    /// across it).
    bound: Option<Rect>,
    /// Where it hides everything below it.
    opaque: Vec<Rect>,
    /// What of it is drawn: the damage left once everything above has
    /// covered its part.
    clip: Region,
    /// Part of a window the rain is uncovering or wiping away: cut to what
    /// shows of it, `Rains[i].mask`.
    mask: Option<usize>,
}

/// The rain over one window this frame, in buffer pixels: what of the window
/// shows, and the tints and glyphs drawn over it.
struct RainDraw {
    mask: Region,
    quads: Vec<GlyphQuad>,
}

type Rains = Vec<RainDraw>;

/// How the output maps scene (logical) coordinates onto its buffer.
struct OutputGeom {
    /// The scene output's position in the layout.
    ox: i32,
    oy: i32,
    scale: f32,
    /// The output's transform, and its inverse: logical → buffer.
    out: Transform,
    inv: Transform,
    /// The output's size in its own orientation, buffer pixels.
    trans_w: i32,
    trans_h: i32,
}

impl OutputGeom {
    /// The scene's `transform_output_box`.
    fn to_buffer(&self, r: &Rect) -> Rect {
        box_transform(
            &scale_box(r, self.scale),
            self.inv,
            self.trans_w,
            self.trans_h,
        )
    }

    fn to_buffer_inner(&self, r: &Rect) -> Rect {
        box_transform(
            &scale_box_inner(r, self.scale),
            self.inv,
            self.trans_w,
            self.trans_h,
        )
    }
}

/// A window this frame draws differently from how the scene has it: its
/// root surface (null for a closing window's copy), its own box size, the
/// size it is drawn at (another while it glides, `crate::anim`), whether its
/// corners are rounded, how it looks while it opens or closes, and the box
/// it is cut to while it does any of that, or its workspace slides (layout
/// coordinates, `anim::bounds`).
struct WindowDraw {
    surface: *mut wlr::wlr_surface,
    size: (i32, i32),
    drawn: (i32, i32),
    round: bool,
    look: Look,
    bound: Option<crate::anim::Rect>,
    /// Its rain, if it is raining: an index into `Rains`.
    rain: Option<usize>,
    /// What is done to it once drawn into a texture of its own, if it is
    /// (`look` is then plain: it goes into that texture as it is).
    capture: Option<Effect>,
}

/// Those windows, keyed by scene tree (whose position is the box's
/// top-left).
type Windows = HashMap<usize, WindowDraw>;

/// Inside such a window's scene tree: its root surface, the tree's position
/// in the layout, the box it is drawn in (output-relative logical pixels),
/// how much its own surfaces are stretched to fill that, whether its corners
/// are rounded, how it looks, and what it is cut to (buffer pixels).
#[derive(Clone, Copy)]
struct WindowCtx {
    surface: *mut wlr::wlr_surface,
    origin: (i32, i32),
    logical: Rect,
    stretch: Option<(f64, f64)>,
    round: bool,
    look: Look,
    bound: Option<Rect>,
    rain: Option<usize>,
}

const PLAIN: Look = Look::PLAIN;

impl WindowCtx {
    /// `r`, output-relative logical, scaled with the window about the
    /// centre of its box, across and down.
    fn zoomed(&self, r: Rect) -> Rect {
        if !self.look.zoomed() {
            return r;
        }
        let b = &self.logical;
        let (cx, cy) = (
            f64::from(b.x) + f64::from(b.w) / 2.0,
            f64::from(b.y) + f64::from(b.h) / 2.0,
        );
        let (zx, zy) = self.look.zoom;
        let at = |v: i32, c: f64, z: f64| (c + (f64::from(v) - c) * z).round() as i32;
        let (x1, y1) = (at(r.x, cx, zx), at(r.y, cy, zy));
        Rect::new(
            x1,
            y1,
            at(r.x + r.w, cx, zx) - x1,
            at(r.y + r.h, cy, zy) - y1,
        )
    }

    /// The window's colours changed as its look says (`Look::bright`,
    /// `Look::scanlines`), for its textures; None when they aren't. The
    /// scanlines run across the screen, `scale` buffer pixels each.
    fn tone(&self, geom: &OutputGeom) -> Option<Tone> {
        let look = &self.look;
        look.toned().then(|| Tone {
            bright: look.bright,
            scanlines: look.scanlines,
            line: geom.scale.round().max(1.0),
            // An output turned on its side has the screen's rows running
            // down its buffer.
            upright: !geom.out.swaps_axes(),
            rect: geom.to_buffer(&self.zoomed(self.logical)),
        })
    }
}

/// The context the walk carries into window `w`'s tree, which is at `x`,
/// `y` in the layout, for the output `geom` maps to.
fn window_ctx(w: &WindowDraw, (x, y): (i32, i32), geom: &OutputGeom) -> WindowCtx {
    WindowCtx {
        surface: w.surface,
        origin: (x, y),
        logical: Rect::new(x - geom.ox, y - geom.oy, w.drawn.0, w.drawn.1),
        stretch: (w.drawn != w.size).then(|| {
            (
                f64::from(w.drawn.0) / f64::from(w.size.0),
                f64::from(w.drawn.1) / f64::from(w.size.1),
            )
        }),
        round: w.round,
        look: w.look,
        bound: w
            .bound
            .map(|b| geom.to_buffer(&Rect::new(b.x - geom.ox, b.y - geom.oy, b.w, b.h))),
        rain: w.rain,
    }
}

/// Whether a window that looks like `look` is drawn into a texture of its
/// own for its effect (`Look::effect`), and how it looks in there: as it
/// is. One that would burn where the GPU can't (`burns`) fades instead, as
/// the rest of its look has it.
fn captured(look: Look, burns: bool) -> (Look, Option<Effect>) {
    match look.effect {
        Some(Effect::Burn { .. }) if !burns => (look, None),
        Some(effect) => (PLAIN, Some(effect)),
        None => (look, None),
    }
}

/// Premultiplied `color` at `look`'s brightness: as the texture shader has
/// it (`gl::TEX_FRAG`), but for a solid colour, which has no scanlines.
fn toned(color: [f32; 4], look: &Look) -> [f32; 4] {
    let b = look.bright;
    let [r, g, bl, a] = color;
    if b > 1.0 {
        let w = (b - 1.0).min(1.0);
        let mix = |c: f32| c + (a - c) * w;
        [mix(r), mix(g), mix(bl), a]
    } else {
        [r * b, g * b, bl * b, a]
    }
}

/// The windows this frame rounds (tiled and floating ones, not fullscreen),
/// stretches (gliding ones), fades and scales, rains on, burns or
/// dissolves (opening and closing ones), with a size known, and the rain
/// over those raining. Rounding and stretching are for the window's own
/// surfaces: popups, layers and borders are other scene nodes and never
/// are. `burns`: whether the GPU can burn windows (`captured`).
unsafe fn windows(server: &Server, geom: &OutputGeom, burns: bool) -> (Windows, Rains) {
    let mut windows = HashMap::new();
    let mut rains = Vec::new();
    let rounding = server.config.corner_radius > 0;
    for ws in server.workspaces.values() {
        for &tl in &ws.windows {
            let Some(size) = crate::window::window_box(tl) else {
                continue;
            };
            let drawn = crate::anim::drawn_size(tl).unwrap_or(size);
            let round = rounding && !(*tl).fullscreen;
            let look = crate::anim::look(tl);
            let bound = crate::anim::bounds(server, tl);
            if !round && drawn == size && look.is_none() && bound.is_none() {
                continue;
            }
            let (look, capture) = captured(look.unwrap_or(PLAIN), burns);
            windows.insert(
                (*tl).scene_tree as usize,
                WindowDraw {
                    surface: crate::window::surface(tl),
                    size,
                    drawn,
                    round,
                    look,
                    bound,
                    rain: rain(server, geom, (*tl).scene_tree, drawn, look, &mut rains),
                    capture,
                },
            );
        }
    }
    for (tree, size, round, look, bound) in crate::anim::closing(server) {
        let (look, capture) = captured(look, burns);
        windows.insert(
            tree as usize,
            WindowDraw {
                surface: ptr::null_mut(),
                size,
                drawn: size,
                round,
                look,
                bound,
                rain: rain(server, geom, tree, size, look, &mut rains),
                capture,
            },
        );
    }
    (windows, rains)
}

/// Lay out the rain over the window drawn in `tree` at `size`, if `look`
/// says it is raining, into `rains`; its index there.
unsafe fn rain(
    server: &Server,
    geom: &OutputGeom,
    tree: *mut wlr::wlr_scene_tree,
    size: (i32, i32),
    look: Look,
    rains: &mut Rains,
) -> Option<usize> {
    let rain = look.rain?;
    // Where the window's box is, output-relative: its tree's place in the
    // layout, as the walk adds it up. The rain falls over its border too,
    // which lies around the box (a fullscreen window has none, but what the
    // margin adds is off its output).
    let (mut lx, mut ly) = (0, 0);
    wlr::wlr_scene_node_coords(&mut (*tree).node, &mut lx, &mut ly);
    let bw = server.config.border_width.max(0);
    let (x, y) = (lx - geom.ox - bw, ly - geom.oy - bw);
    let size = (size.0 + 2 * bw, size.1 + 2 * bw);
    let to_buffer = |r: crate::anim::Rect| geom.to_buffer(&Rect::new(x + r.x, y + r.y, r.w, r.h));
    // kine lays the rain out, in cells of its own size.
    use kine::effects::rain::{atlas_box, CELL_H, CELL_W};
    let mask = Region(
        rain.visible_rects(size.0, size.1, CELL_W, CELL_H)
            .into_iter()
            .map(to_buffer)
            .collect(),
    );
    let quads = rain
        .pixel_quads(size.0, size.1, CELL_W, CELL_H, &rain_colors(server))
        .into_iter()
        .map(|q| GlyphQuad {
            dst: to_buffer(q.rect),
            src: atlas_box(q.glyph),
            color: q.color,
        })
        .collect();
    rains.push(RainDraw { mask, quads });
    Some(rains.len() - 1)
}

/// The rain's colours (`oxin.rain_colors`), or else the focused border's;
/// a dissolve is tinted the first.
fn rain_colors(server: &Server) -> Vec<[f32; 3]> {
    if server.config.rain_colors.is_empty() {
        vec![server.config.border_color_focused]
    } else {
        server.config.rain_colors.clone()
    }
    .into_iter()
    .map(|(r, g, b)| [r, g, b])
    .collect()
}

/// Where a window dissolving `t` of the way (`Effect::Lift`) goes on the
/// output `geom` maps to, `logical` being its box with its border
/// (output-relative): the cells still in place and those lifting off, from
/// its texture, with tints, glyphs and the wake over them, all laid out by
/// kine in the rain's cells. And the box that fits all that, with room
/// above the window (`LIFT_ROOM`), in buffer pixels.
fn lift(server: &Server, geom: &OutputGeom, logical: Rect, t: f32, seed: u64) -> (Rect, Effected) {
    use kine::effects::dissolve::{DissolveConfig, DissolveField};
    use kine::effects::rain::{atlas_box, CELL_H, CELL_W};
    let (w, h) = (logical.w, logical.h);
    let field = DissolveField::for_pixels(
        w,
        h,
        LIFT_ROOM,
        CELL_W,
        CELL_H,
        seed,
        DissolveConfig::default(),
    );
    let frame = field.pixel_frame(w, h, CELL_W, CELL_H, t, rain_colors(server)[0]);
    let to_buffer = |r: crate::anim::Rect| {
        geom.to_buffer(&Rect::new(logical.x + r.x, logical.y + r.y, r.w, r.h))
    };
    // Where in the texture, which holds the window and nothing else.
    let src = |r: crate::anim::Rect| {
        let (w, h) = (w as f32, h as f32);
        (
            r.x as f32 / w,
            r.y as f32 / h,
            r.w as f32 / w,
            r.h as f32 / h,
        )
    };
    let mut pieces: Vec<GlyphQuad> = frame
        .unchanged
        .iter()
        .map(|&r| GlyphQuad {
            dst: to_buffer(r),
            src: src(r),
            color: [1.0; 4],
        })
        .collect();
    let mut quads = Vec::new();
    for piece in &frame.pieces {
        let dst = to_buffer(piece.dst_rect);
        pieces.push(GlyphQuad {
            dst,
            src: src(piece.src_rect),
            color: [piece.alpha; 4],
        });
        // Washed with the tint as it goes.
        if piece.tint[3] > 0.0 {
            quads.push(GlyphQuad {
                dst,
                src: atlas_box(None),
                color: piece.tint,
            });
        }
    }
    quads.extend(frame.quads.iter().map(|q| GlyphQuad {
        dst: to_buffer(q.rect),
        src: atlas_box(q.glyph),
        color: q.color,
    }));
    let room = Rect::new(logical.x, logical.y - LIFT_ROOM, w, h + LIFT_ROOM);
    (geom.to_buffer(&room), Effected::Lift { pieces, quads })
}

/// `wl_container_of` for a scene node's `link` in its parent's children.
unsafe fn node_from_link(link: *mut wlr::wl_list) -> *mut wlr::wlr_scene_node {
    (link as *mut u8).sub(offset_of!(wlr::wlr_scene_node, link)) as *mut wlr::wlr_scene_node
}

unsafe fn region_rects(region: *const wlr::pixman_region32_t) -> Vec<Rect> {
    let mut n = 0;
    let boxes = wlr::pixman_region32_rectangles(region, &mut n);
    (0..n as usize)
        .map(|i| {
            let b = &*boxes.add(i);
            Rect::new(b.x1, b.y1, b.x2 - b.x1, b.y2 - b.y1)
        })
        .collect()
}

/// The GL texture a buffer node shows and the buffer's size in pixels, if
/// it has one.
unsafe fn texture_of(
    server: &mut Server,
    sb: *mut wlr::wlr_scene_buffer,
) -> Option<(GlTexture, i32, i32)> {
    let buffer = (*sb).buffer;
    let (texture, size) = if buffer.is_null() {
        // wlroots drew this node itself at some point (a fullscreen frame,
        // a fallback) and, as it does with buffers it doesn't get from a
        // client, kept only its own upload and let the buffer go. That
        // texture and size are private to wlr_scene_buffer: a deliberate
        // dependency on wlroots 0.20's layout, read from its headers.
        let private = &(*sb).WLR_PRIVATE;
        (
            private.texture,
            (private.buffer_width, private.buffer_height),
        )
    } else {
        let size = ((*buffer).width, (*buffer).height);
        // A client's buffer was uploaded when it committed.
        let client = wlr::wlr_client_buffer_get(buffer);
        if !client.is_null() {
            ((*client).texture, size)
        } else {
            // One of 0xin's own (wallpaper, border corners): upload once,
            // keep until the buffer goes away.
            (server.own_render.texture_for(server.renderer, buffer), size)
        }
    };
    if texture.is_null() {
        return None;
    }
    let mut attribs = MaybeUninit::<wlr::wlr_gles2_texture_attribs>::zeroed().assume_init();
    wlr::wlr_gles2_texture_get_attribs(texture, &mut attribs);
    let tex = GlTexture {
        id: attribs.tex,
        target: attribs.target,
        has_alpha: attribs.has_alpha,
        width: (*texture).width,
        height: (*texture).height,
    };
    Some((tex, size.0, size.1))
}

/// What a walk of the scene needs that stays the same throughout it.
struct Walk<'a> {
    geom: &'a OutputGeom,
    bounds: Rect,
    windows: &'a Windows,
}

/// Add `item`, cut to the box the window it is part of is cut to, if any;
/// nothing when that leaves nothing of it.
fn push(items: &mut Vec<Item>, mut item: Item, window: Option<WindowCtx>) {
    // Raining, a window shows only what the rain has uncovered, and hides
    // nothing under it meanwhile; the rain itself is over all of it.
    if let Some(i) = window.and_then(|ctx| ctx.rain) {
        if !matches!(item.kind, Kind::Glyphs(_)) {
            item.mask = Some(i);
            item.opaque.clear();
        }
    }
    if let Some(b) = window.and_then(|ctx| ctx.bound) {
        if item.dst.intersect(&b).is_none() {
            return;
        }
        item.opaque = Region(item.opaque).intersect_rect(&b).0;
        item.bound = Some(b);
    }
    items.push(item);
}

/// Walk the children of tree `node`, which is at `x`, `y` in the layout, as
/// `collect` does.
unsafe fn children(
    server: &mut Server,
    node: *mut wlr::wlr_scene_node,
    (x, y): (i32, i32),
    walk: &Walk,
    window: Option<WindowCtx>,
    items: &mut Vec<Item>,
) {
    let tree = node as *mut wlr::wlr_scene_tree;
    let head = ptr::addr_of_mut!((*tree).children);
    let mut link = (*head).next;
    while link != head {
        // Read the next link first: nothing here unlinks, but it costs
        // nothing to be safe.
        let next = (*link).next;
        collect(server, node_from_link(link), x, y, walk, window, items);
        link = next;
    }
}

/// Walk window `w`'s tree `node`, at `x`, `y` in the layout, into a texture
/// of its own, and add the item that puts that on the output as `effect`
/// says. `outer` is the window's context on the output: what it is cut to
/// while its workspace slides.
#[allow(clippy::too_many_arguments)]
unsafe fn capture(
    server: &mut Server,
    node: *mut wlr::wlr_scene_node,
    (x, y): (i32, i32),
    w: &WindowDraw,
    effect: Effect,
    walk: &Walk,
    outer: Option<WindowCtx>,
    items: &mut Vec<Item>,
) {
    let geom = walk.geom;
    // The window with its border round it (a fullscreen window has none,
    // but what the margin adds is off its output).
    let bw = server.config.border_width.max(0);
    let size = (w.drawn.0 + 2 * bw, w.drawn.1 + 2 * bw);
    let full = scale_box(&Rect::new(0, 0, size.0, size.1), geom.scale);
    if full.w <= 0 || full.h <= 0 {
        return;
    }
    // Into the texture: upright, at the output's scale, the border's
    // corner at its origin.
    let into = OutputGeom {
        ox: x - bw,
        oy: y - bw,
        scale: geom.scale,
        out: Transform::NORMAL,
        inv: Transform::NORMAL,
        trans_w: full.w,
        trans_h: full.h,
    };
    let inner_walk = Walk {
        geom: &into,
        bounds: full,
        windows: walk.windows,
    };
    let ctx = WindowCtx {
        bound: None,
        ..window_ctx(w, (x, y), &into)
    };
    let mut inner = Vec::new();
    children(server, node, (x, y), &inner_walk, Some(ctx), &mut inner);
    cull(&mut inner, &mut Region(vec![full]), &Vec::new());
    // Onto the output.
    let logical = Rect::new(x - bw - geom.ox, y - bw - geom.oy, size.0, size.1);
    let (dst, effect) = match effect {
        Effect::Burn { t, seed } => {
            let ember = kine::effects::ember::Ember {
                seed,
                ..Default::default()
            };
            let dst = geom.to_buffer(&logical);
            let burn = [t, ember.gpu_seed(), ember.scale, ember.edge_width];
            let (dx, dy) = ember.direction;
            let drift = [dx, dy, ember.drift];
            (dst, Effected::Burn { dst, burn, drift })
        }
        Effect::Lift { t, seed } => lift(server, geom, logical, t, seed),
    };
    if dst.intersect(&walk.bounds).is_none() {
        return;
    }
    push(
        items,
        Item {
            kind: Kind::Capture(Box::new(Capture {
                tree: node as usize,
                size: (full.w, full.h),
                items: inner,
                effect,
            })),
            dst,
            bound: None,
            opaque: Vec::new(),
            clip: Region::default(),
            mask: None,
        },
        outer,
    );
}

/// Walk the scene from `node`, bottom to top, adding what is visible on this
/// output. `x`, `y` is the parent's position in the layout; `window`, the
/// window drawn differently (`WindowDraw`) that the walk is inside of, if
/// any.
unsafe fn collect(
    server: &mut Server,
    node: *mut wlr::wlr_scene_node,
    x: i32,
    y: i32,
    walk: &Walk,
    window: Option<WindowCtx>,
    items: &mut Vec<Item>,
) {
    if !(*node).enabled {
        return;
    }
    let (geom, bounds) = (walk.geom, &walk.bounds);
    let (x, y) = (x + (*node).x, y + (*node).y);
    match (*node).type_ {
        wlr::wlr_scene_node_type_WLR_SCENE_NODE_TREE => {
            let draw = walk.windows.get(&(node as usize));
            let window = match draw {
                Some(w) => Some(window_ctx(w, (x, y), geom)),
                None => window,
            };
            if let Some(w) = draw {
                if let Some(effect) = w.capture {
                    capture(server, node, (x, y), w, effect, walk, window, items);
                    return;
                }
            }
            // This is the raining window's own tree (not one inside it): the
            // rain goes over everything in it, once it is all collected.
            let raining = draw.and_then(|w| w.rain.map(|i| (i, w.drawn)));
            children(server, node, (x, y), walk, window, items);
            if let Some((i, (w, h))) = raining {
                let bw = server.config.border_width.max(0);
                let dst = geom.to_buffer(&Rect::new(
                    x - geom.ox - bw,
                    y - geom.oy - bw,
                    w + 2 * bw,
                    h + 2 * bw,
                ));
                if dst.intersect(bounds).is_some() {
                    push(
                        items,
                        Item {
                            kind: Kind::Glyphs(i),
                            dst,
                            bound: None,
                            opaque: Vec::new(),
                            clip: Region::default(),
                            mask: None,
                        },
                        window,
                    );
                }
            }
        }
        wlr::wlr_scene_node_type_WLR_SCENE_NODE_RECT => {
            let rect = &*(node as *mut wlr::wlr_scene_rect);
            if rect.color[3] == 0.0 {
                return;
            }
            let mut logical = Rect::new(x - geom.ox, y - geom.oy, rect.width, rect.height);
            // Part of a window (its border) fades and scales with it.
            let mut color = rect.color;
            if let Some(ctx) = window {
                logical = ctx.zoomed(logical);
                // Scene colours are premultiplied.
                color = toned(color.map(|c| c * ctx.look.alpha), &ctx.look);
            }
            let dst = geom.to_buffer(&logical);
            if dst.intersect(bounds).is_none() {
                return;
            }
            let opaque = if color[3] == 1.0 {
                vec![geom.to_buffer_inner(&logical)]
            } else {
                Vec::new()
            };
            push(
                items,
                Item {
                    kind: Kind::Rect(color),
                    dst,
                    bound: None,
                    opaque,
                    clip: Region::default(),
                    mask: None,
                },
                window,
            );
        }
        wlr::wlr_scene_node_type_WLR_SCENE_NODE_BUFFER => {
            let sb = node as *mut wlr::wlr_scene_buffer;
            let Some((tex, buf_w, buf_h)) = texture_of(server, sb) else {
                return;
            };
            let transform = Transform((*sb).transform);
            let (w, h) = if (*sb).dst_width > 0 && (*sb).dst_height > 0 {
                ((*sb).dst_width, (*sb).dst_height)
            } else if transform.swaps_axes() {
                (buf_h, buf_w)
            } else {
                (buf_w, buf_h)
            };
            // One of the window's own surfaces — the root or a subsurface,
            // never a popup, whose root is itself — or a closing window's
            // copy of one.
            let own = window.filter(|ctx| {
                if ctx.surface.is_null() {
                    return crate::anim::is_own_surface_copy(sb);
                }
                let ss = wlr::wlr_scene_surface_try_from_buffer(sb);
                !ss.is_null() && wlr::wlr_surface_get_root_surface((*ss).surface) == ctx.surface
            });
            // Stretched, it keeps its place in the window, scaled with it.
            let stretch = own.and_then(|ctx| ctx.stretch.map(|s| (ctx, s)));
            let logical = match stretch {
                Some((ctx, (sx, sy))) => {
                    let scale = |v: i32, s: f64| (f64::from(v) * s).round() as i32;
                    Rect::new(
                        ctx.logical.x + scale(x - ctx.origin.0, sx),
                        ctx.logical.y + scale(y - ctx.origin.1, sy),
                        scale(w, sx),
                        scale(h, sy),
                    )
                }
                None => Rect::new(x - geom.ox, y - geom.oy, w, h),
            };
            // Anything in a window — its surfaces, border corners, menus —
            // fades and scales with it.
            let look = window.map_or(PLAIN, |ctx| ctx.look);
            let logical = match window {
                Some(ctx) => ctx.zoomed(logical),
                None => logical,
            };
            let dst = geom.to_buffer(&logical);
            if dst.intersect(bounds).is_none() {
                return;
            }
            let src = (*sb).src_box;
            let src = if src.width > 0.0 && src.height > 0.0 {
                (src.x, src.y, src.width, src.height)
            } else {
                (0.0, 0.0, f64::from(tex.width), f64::from(tex.height))
            };
            let alpha = (*sb).opacity * look.alpha;
            let rounding = own.filter(|ctx| ctx.round).map(|ctx| Rounding {
                rect: geom.to_buffer(&ctx.zoomed(ctx.logical)),
                // Squashed, the corners shrink with the shorter side.
                radius: server.config.corner_radius as f32
                    * geom.scale
                    * look.zoom.0.min(look.zoom.1) as f32,
            });
            // As the scene's `scene_node_opaque_region`: nothing hides below
            // a translucent node; an opaque texture hides its whole box;
            // otherwise the client's own opaque region does. A stretched or
            // scaled one claims to hide nothing, rather than scale the region
            // too: it is only for the few frames of an animation.
            let opaque = if alpha != 1.0 || stretch.is_some() || look.zoomed() {
                Vec::new()
            } else if !tex.has_alpha {
                vec![geom.to_buffer_inner(&logical)]
            } else {
                let mut local = Vec::new();
                for r in region_rects(&(*sb).opaque_region) {
                    if let Some(r) = r.intersect(&Rect::new(0, 0, w, h)) {
                        local.push(Rect::new(r.x + logical.x, r.y + logical.y, r.w, r.h));
                    }
                }
                local.iter().map(|r| geom.to_buffer_inner(r)).collect()
            };
            // A rounded window hides nothing outside its box or under its
            // cut corners (a pixel's margin for the antialiasing).
            let opaque = match rounding {
                Some(Rounding { rect: b, radius }) => {
                    let mut region = Region(opaque).intersect_rect(&b);
                    let c = radius.ceil() as i32 + 1;
                    for (cx, cy) in [
                        (b.x, b.y),
                        (b.x + b.w - c, b.y),
                        (b.x, b.y + b.h - c),
                        (b.x + b.w - c, b.y + b.h - c),
                    ] {
                        region.subtract_rect(&Rect::new(cx, cy, c, c));
                    }
                    region.0
                }
                None => opaque,
            };
            // The buffer's own transform undone, then the output's.
            let tex_transform = transform.invert().compose(geom.out);
            push(
                items,
                Item {
                    kind: Kind::Texture(TextureDraw {
                        tex,
                        src,
                        dst,
                        transform: tex_transform,
                        alpha,
                        nearest: (*sb).filter_mode
                            == wlr::wlr_scale_filter_mode_WLR_SCALE_FILTER_NEAREST,
                        round: rounding,
                        tone: window.and_then(|ctx| ctx.tone(geom)),
                    }),
                    dst,
                    bound: None,
                    opaque,
                    clip: Region::default(),
                    mask: None,
                },
                window,
            );
        }
        _ => {}
    }
}

/// Draw and present one frame on `scene_output`. False if it could not be
/// drawn; the caller then lets wlroots try.
pub(super) unsafe fn draw(server: &mut Server, scene_output: *mut wlr::wlr_scene_output) -> bool {
    let so = &mut *scene_output;
    let output = so.output;
    let mut state = MaybeUninit::<wlr::wlr_output_state>::zeroed().assume_init();
    wlr::wlr_output_state_init(&mut state);
    let ok = draw_into(server, so, output, &mut state);
    wlr::wlr_output_state_finish(&mut state);
    ok
}

unsafe fn draw_into(
    server: &mut Server,
    so: &mut wlr::wlr_scene_output,
    output: *mut wlr::wlr_output,
    state: &mut wlr::wlr_output_state,
) -> bool {
    if !wlr::wlr_output_configure_primary_swapchain(output, state, &mut (*output).swapchain) {
        return false;
    }
    let buffer = wlr::wlr_swapchain_acquire((*output).swapchain);
    if buffer.is_null() {
        return false;
    }
    let (buf_w, buf_h) = ((*buffer).width, (*buffer).height);
    let pass = wlr::wlr_renderer_begin_buffer_pass((*output).renderer, buffer, ptr::null());
    if pass.is_null() {
        wlr::wlr_buffer_unlock(buffer);
        return false;
    }

    // What changed since the last frame, for the backend; and what this
    // buffer is missing, given its age, for us to draw.
    let mut new_damage = MaybeUninit::<wlr::pixman_region32_t>::zeroed().assume_init();
    wlr::pixman_region32_init(&mut new_damage);
    wlr::pixman_region32_copy(&mut new_damage, &so.damage_ring.current);
    let mut damage = MaybeUninit::<wlr::pixman_region32_t>::zeroed().assume_init();
    wlr::pixman_region32_init(&mut damage);
    wlr::wlr_damage_ring_rotate_buffer(&mut so.damage_ring, buffer, &mut damage);

    let transform = Transform((*output).transform);
    let (trans_w, trans_h) = if transform.swaps_axes() {
        (buf_h, buf_w)
    } else {
        (buf_w, buf_h)
    };
    let geom = OutputGeom {
        ox: so.x,
        oy: so.y,
        scale: (*output).scale,
        out: transform,
        inv: transform.invert(),
        trans_w,
        trans_h,
    };
    let bounds = Rect::new(0, 0, buf_w, buf_h);

    let burns = server.own_render.burns();
    let (windows, rains) = windows(server, &geom, burns);
    let walk = Walk {
        geom: &geom,
        bounds,
        windows: &windows,
    };
    let mut items = Vec::new();
    let root = ptr::addr_of_mut!((*server.scene).tree.node);
    collect(server, root, 0, 0, &walk, None, &mut items);

    let mut remaining = Region(region_rects(&damage));
    cull(&mut items, &mut remaining, &rains);

    let drawn = match server.own_render.gl() {
        Some((programs, captures)) => {
            let proj = super::geom::projection(buf_w, buf_h, Transform::FLIPPED_180);
            // Whatever nothing covers is black, as in wlroots.
            gl::draw_rect(programs, &proj, &bounds, [0.0, 0.0, 0.0, 1.0], &remaining.0);
            let mut painter = Painter {
                programs,
                captures,
                output: output as usize,
                rains: &rains,
            };
            painter.draw(&proj, &items, geom.out, (buf_w, buf_h));
            painter.captures.sweep(output as usize);
            true
        }
        None => false,
    };

    wlr::wlr_output_add_software_cursors_to_render_pass(output, pass, &damage);
    wlr::pixman_region32_fini(&mut damage);

    if !wlr::wlr_render_pass_submit(pass) || !drawn {
        wlr::wlr_buffer_unlock(buffer);
        // The buffer's contents are now unknown: draw all of it next time.
        wlr::wlr_damage_ring_add_whole(&mut so.damage_ring);
        wlr::pixman_region32_fini(&mut new_damage);
        return false;
    }
    wlr::wlr_output_state_set_buffer(state, buffer);
    wlr::wlr_buffer_unlock(buffer);
    wlr::wlr_output_state_set_damage(state, &new_damage);
    wlr::pixman_region32_fini(&mut new_damage);
    wlr::wlr_output_commit_state(output, state)
}

/// Top-down: each of `items` gets what of the damage `remaining` is still
/// uncovered, cut to its bound and to what the rain over it has uncovered
/// (`rains`), then covers its opaque part for everything below.
fn cull(items: &mut [Item], remaining: &mut Region, rains: &Rains) {
    for item in items.iter_mut().rev() {
        item.clip = remaining.intersect_rect(&item.dst);
        if let Some(b) = item.bound {
            item.clip = item.clip.intersect_rect(&b);
        }
        if let Some(i) = item.mask {
            item.clip = item.clip.intersect_region(&rains[i].mask);
        }
        if item.clip.is_empty() {
            continue;
        }
        for r in &item.opaque {
            remaining.subtract_rect(r);
        }
    }
}

/// What drawing a frame's items needs: the programs, the textures windows
/// are drawn into and which output's they are, and the rain.
struct Painter<'a> {
    programs: &'a gl::Programs,
    captures: &'a mut gl::Captures,
    output: usize,
    rains: &'a Rains,
}

impl Painter<'_> {
    /// Draw `items`, culled, with `proj` into a framebuffer `size` big,
    /// whose pixels are turned `out` from the scene's.
    unsafe fn draw(&mut self, proj: &Mat3, items: &[Item], out: Transform, size: (i32, i32)) {
        let programs = self.programs;
        for item in items {
            let clips = &item.clip.0;
            if clips.is_empty() {
                continue;
            }
            match &item.kind {
                Kind::Rect(color) => gl::draw_rect(programs, proj, &item.dst, *color, clips),
                Kind::Texture(t) => {
                    gl::draw_texture(programs, proj, t, clips);
                }
                Kind::Glyphs(i) => {
                    gl::draw_glyphs(programs, proj, &self.rains[*i].quads, out, clips);
                }
                Kind::Capture(c) => {
                    let key = (c.tree, self.output);
                    let Some((tex, back)) = self.captures.begin(key, c.size.0, c.size.1) else {
                        continue;
                    };
                    // Row 0 at the top, as in a client's buffer.
                    let into = super::geom::projection(c.size.0, c.size.1, Transform::FLIPPED_180);
                    self.draw(&into, &c.items, Transform::NORMAL, c.size);
                    gl::Captures::end(back, size.0, size.1);
                    match &c.effect {
                        Effected::Burn { dst, burn, drift } => {
                            if let Some(p) = &programs.ember {
                                gl::draw_ember(p, proj, tex, dst, out, *burn, *drift, clips);
                            }
                        }
                        Effected::Lift { pieces, quads } => {
                            gl::draw_batch(&programs.pieces, tex, proj, pieces, out, clips);
                            gl::draw_glyphs(programs, proj, quads, out, clips);
                        }
                    }
                }
            }
        }
    }
}
