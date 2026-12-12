//! One output frame, drawn by 0xin instead of `wlr_scene_output_commit`.
//!
//! The scene graph is still wlroots' (positions, stacking, which surfaces
//! show), and so is its damage ring, which wlroots keeps filling as nodes
//! change. What this replaces is the drawing: the scene is walked into a list
//! of items, hidden parts are culled top-down (as Hyprland's render pass
//! does), and the rest is drawn with our own shaders straight into the
//! output's buffer — no intermediate framebuffer.

use std::collections::HashMap;
use std::mem::{offset_of, MaybeUninit};
use std::ptr;

use super::geom::{box_transform, scale_box, scale_box_inner, Rect, Region, Transform};
use super::gl::{self, GlTexture, Rounding, TextureDraw};

use crate::anim::Look;
use crate::state::Server;
use crate::wlr;

/// Something to draw, in output-buffer pixels.
enum Kind {
    Rect([f32; 4]),
    Texture(TextureDraw),
}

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
}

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
/// it is cut to while its workspace slides (layout coordinates).
struct WindowDraw {
    surface: *mut wlr::wlr_surface,
    size: (i32, i32),
    drawn: (i32, i32),
    round: bool,
    look: Look,
    bound: Option<crate::anim::Rect>,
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
}

/// As it is: opaque and full size.
const PLAIN: Look = Look {
    alpha: 1.0,
    zoom: 1.0,
};

impl WindowCtx {
    /// `r`, output-relative logical, scaled with the window about the
    /// centre of its box.
    fn zoomed(&self, r: Rect) -> Rect {
        if self.look.zoom == 1.0 {
            return r;
        }
        let b = &self.logical;
        let (cx, cy) = (
            f64::from(b.x) + f64::from(b.w) / 2.0,
            f64::from(b.y) + f64::from(b.h) / 2.0,
        );
        let at = |v: i32, c: f64| (c + (f64::from(v) - c) * self.look.zoom).round() as i32;
        let (x1, y1) = (at(r.x, cx), at(r.y, cy));
        Rect::new(x1, y1, at(r.x + r.w, cx) - x1, at(r.y + r.h, cy) - y1)
    }
}

/// The windows this frame rounds (tiled and floating ones, not fullscreen),
/// stretches (gliding ones) or fades and scales (opening ones), with a size
/// known. Rounding and stretching are for the window's own surfaces: popups,
/// layers and borders are other scene nodes and never are.
unsafe fn windows(server: &Server) -> Windows {
    let mut windows = HashMap::new();
    let rounding = server.config.corner_radius > 0;
    for ws in server.workspaces.values() {
        for &tl in &ws.windows {
            let Some(size) = crate::xdg_shell::window_box((*tl).xdg_toplevel) else {
                continue;
            };
            let drawn = crate::anim::drawn_size(tl).unwrap_or(size);
            let round = rounding && !(*tl).fullscreen;
            let look = crate::anim::look(tl);
            let bound = crate::anim::slide_bounds(server, tl);
            if !round && drawn == size && look.is_none() && bound.is_none() {
                continue;
            }
            windows.insert(
                (*tl).scene_tree as usize,
                WindowDraw {
                    surface: crate::xdg_shell::surface((*tl).xdg_toplevel),
                    size,
                    drawn,
                    round,
                    look: look.unwrap_or(PLAIN),
                    bound,
                },
            );
        }
    }
    for (tree, size, round, look) in crate::anim::closing(server) {
        windows.insert(
            tree as usize,
            WindowDraw {
                surface: ptr::null_mut(),
                size,
                drawn: size,
                round,
                look,
                bound: None,
            },
        );
    }
    windows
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
        // dependency on wlroots 0.19's layout, read from its headers.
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
    if let Some(b) = window.and_then(|ctx| ctx.bound) {
        if item.dst.intersect(&b).is_none() {
            return;
        }
        item.opaque = Region(item.opaque).intersect_rect(&b).0;
        item.bound = Some(b);
    }
    items.push(item);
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
            let window = match walk.windows.get(&(node as usize)) {
                Some(w) => Some(WindowCtx {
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
                    bound: w.bound.map(|b| {
                        geom.to_buffer(&Rect::new(b.x - geom.ox, b.y - geom.oy, b.w, b.h))
                    }),
                }),
                None => window,
            };
            let tree = node as *mut wlr::wlr_scene_tree;
            let head = ptr::addr_of_mut!((*tree).children);
            let mut link = (*head).next;
            while link != head {
                // Read the next link first: nothing here unlinks, but it
                // costs nothing to be safe.
                let next = (*link).next;
                collect(server, node_from_link(link), x, y, walk, window, items);
                link = next;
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
                color = color.map(|c| c * ctx.look.alpha);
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
                radius: server.config.corner_radius as f32 * geom.scale * look.zoom as f32,
            });
            // As the scene's `scene_node_opaque_region`: nothing hides below
            // a translucent node; an opaque texture hides its whole box;
            // otherwise the client's own opaque region does. A stretched or
            // scaled one claims to hide nothing, rather than scale the region
            // too: it is only for the few frames of an animation.
            let opaque = if alpha != 1.0 || stretch.is_some() || look.zoom != 1.0 {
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
                    }),
                    dst,
                    bound: None,
                    opaque,
                    clip: Region::default(),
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

    let windows = windows(server);
    let walk = Walk {
        geom: &geom,
        bounds,
        windows: &windows,
    };
    let mut items = Vec::new();
    let root = ptr::addr_of_mut!((*server.scene).tree.node);
    collect(server, root, 0, 0, &walk, None, &mut items);

    // Top-down: each item gets what damage is still uncovered, then covers
    // its opaque part for everything below.
    let mut remaining = Region(region_rects(&damage));
    for item in items.iter_mut().rev() {
        item.clip = remaining.intersect_rect(&item.dst);
        if let Some(b) = item.bound {
            item.clip = item.clip.intersect_rect(&b);
        }
        if item.clip.is_empty() {
            continue;
        }
        for r in &item.opaque {
            remaining.subtract_rect(r);
        }
    }

    let drawn = match server.own_render.programs() {
        Some(programs) => {
            let proj = super::geom::projection(buf_w, buf_h, Transform::FLIPPED_180);
            // Whatever nothing covers is black, as in wlroots.
            gl::draw_rect(programs, &proj, &bounds, [0.0, 0.0, 0.0, 1.0], &remaining.0);
            for item in &items {
                if item.clip.is_empty() {
                    continue;
                }
                match &item.kind {
                    Kind::Rect(color) => {
                        gl::draw_rect(programs, &proj, &item.dst, *color, &item.clip.0)
                    }
                    Kind::Texture(t) => {
                        gl::draw_texture(programs, &proj, t, &item.clip.0);
                    }
                }
            }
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
