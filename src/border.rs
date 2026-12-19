//! Window borders: a frame of `width` logical pixels just outside a
//! toplevel's window box (`window::window_box`), in one colour.
//!
//! It is a scene tree of its own at the *bottom* of the toplevel's scene
//! tree: moving, hiding or restacking the window carries the border along
//! with no work of ours, and the window and its popups paint over it. Inside,
//! four rects run along the straight edges, and the four corners are one
//! small CPU-drawn buffer shown mirrored into each corner. With rounded
//! window corners that buffer is a quarter ring, concentric with the window's
//! arc (outer radius = corner radius + width), so the band keeps one width
//! all the way round; with square ones it is a solid square.
//!
//! In the toplevel tree's coordinates (window box (0,0)..(w,h), b = width,
//! r = corner radius, R = r + b):
//!
//! ```text
//!   corners (R x R): TL (-b,-b)   TR (w-r,-b)   BL (-b,h-r)   BR (w-r,h-r)
//!   edges:           top (r,-b, w-2r x b)      bottom (r,h, w-2r x b)
//!                    left (-b,r, b x h-2r)     right (w,r, b x h-2r)
//! ```
//!
//! The ring reaches ~1.5px inside the window's arc, under the window's own
//! antialiased edge, so the two can't leave a hairline of background between
//! them.
//!
//! wlroots destroys the tree along with the toplevel's tree (window destroy,
//! or the scene rebuild after a VT switch, src/output.rs). A destroy listener
//! forgets the nodes when that happens, and the next update builds new ones.

use crate::state::Toplevel;
use crate::{scene, wl, wlr};
use std::os::raw::{c_int, c_void};
use std::ptr;

const TOP: usize = 0;
const BOTTOM: usize = 1;
const LEFT: usize = 2;
const RIGHT: usize = 3;
const TOP_LEFT: usize = 0;
const TOP_RIGHT: usize = 1;
const BOTTOM_LEFT: usize = 2;
const BOTTOM_RIGHT: usize = 3;

pub(crate) struct Border {
    /// The toplevel tree it was built under.
    parent: *mut wlr::wlr_scene_tree,
    /// Null until built, and once destroyed.
    tree: *mut wlr::wlr_scene_tree,
    edges: [*mut wlr::wlr_scene_rect; 4],
    corners: [*mut wlr::wlr_scene_buffer; 4],
    tree_destroy: *mut wl::Listener,
    /// What the corner buffer shows, once drawn.
    drawn: Option<Corner>,
    /// The window's output scale, as last seen.
    scale: f32,
}

/// What a corner buffer is drawn for.
#[derive(Clone, Copy, PartialEq)]
struct Corner {
    px: i32,
    width: i32,
    radius: i32,
    color: (f32, f32, f32),
}

impl Border {
    fn forget_nodes(&mut self) {
        self.parent = ptr::null_mut();
        self.tree = ptr::null_mut();
        self.edges = [ptr::null_mut(); 4];
        self.corners = [ptr::null_mut(); 4];
        self.tree_destroy = ptr::null_mut();
        self.drawn = None;
    }

    /// Destroy the tree, if built (its destroy listener goes first).
    unsafe fn destroy_tree(&mut self) {
        if !self.tree.is_null() {
            wl::remove(self.tree_destroy);
            wlr::wlr_scene_node_destroy(&mut (*self.tree).node);
        }
        self.forget_nodes();
    }

    unsafe fn build(&mut self, parent: *mut wlr::wlr_scene_tree) -> bool {
        let tree = wlr::wlr_scene_tree_create(parent);
        if tree.is_null() {
            return false;
        }
        for i in 0..4 {
            self.edges[i] = scene::add_rect(tree, 0, 0, 0, 0, [0.0; 4]);
            self.corners[i] = wlr::wlr_scene_buffer_create(tree, ptr::null_mut());
            if self.edges[i].is_null() || self.corners[i].is_null() {
                wlr::wlr_scene_node_destroy(&mut (*tree).node);
                self.forget_nodes();
                return false;
            }
        }
        // One buffer, drawn for the top-left corner, mirrored into the
        // others. (A flip is its own inverse, so it doesn't matter which way
        // round wlroots applies these.)
        let mirrored = [
            (
                TOP_RIGHT,
                wlr::wl_output_transform_WL_OUTPUT_TRANSFORM_FLIPPED,
            ),
            (
                BOTTOM_LEFT,
                wlr::wl_output_transform_WL_OUTPUT_TRANSFORM_FLIPPED_180,
            ),
            (
                BOTTOM_RIGHT,
                wlr::wl_output_transform_WL_OUTPUT_TRANSFORM_180,
            ),
        ];
        for (corner, transform) in mirrored {
            wlr::wlr_scene_buffer_set_transform(self.corners[corner], transform);
        }
        wlr::wlr_scene_node_lower_to_bottom(&mut (*tree).node);
        self.parent = parent;
        self.tree = tree;
        self.drawn = None;
        self.tree_destroy = wl::listen_once(
            &mut (*tree).node.events.destroy,
            handle_tree_destroy,
            self as *mut Border as *mut c_void,
        );
        true
    }

    /// The scale of the output the window is mostly on (the one wlroots
    /// tells the client to render for), so the corners come out as sharp as
    /// the window. Unchanged when that isn't known (nothing committed yet,
    /// or not on an output).
    unsafe fn update_scale(
        &mut self,
        scene_tree: *mut wlr::wlr_scene_tree,
        root: *mut wlr::wlr_surface,
    ) {
        let mut search = RootBufferSearch {
            surface: root,
            found: ptr::null_mut(),
        };
        wlr::wlr_scene_node_for_each_buffer(
            &mut (*scene_tree).node,
            Some(find_root_buffer),
            &mut search as *mut RootBufferSearch as *mut c_void,
        );
        if !search.found.is_null() && !(*search.found).primary_output.is_null() {
            self.scale = (*(*(*search.found).primary_output).output).scale;
        }
    }
}

unsafe extern "C" fn handle_tree_destroy(userdata: *mut c_void, _data: *mut c_void) {
    (*(userdata as *mut Border)).forget_nodes();
}

struct RootBufferSearch {
    surface: *mut wlr::wlr_surface,
    found: *mut wlr::wlr_scene_buffer,
}

unsafe extern "C" fn find_root_buffer(
    buffer: *mut wlr::wlr_scene_buffer,
    _sx: c_int,
    _sy: c_int,
    data: *mut c_void,
) {
    let search = &mut *(data as *mut RootBufferSearch);
    let scene_surface = wlr::wlr_scene_surface_try_from_buffer(buffer);
    if search.found.is_null()
        && !scene_surface.is_null()
        && (*scene_surface).surface == search.surface
    {
        search.found = buffer;
    }
}

/// Bring the border of the window `tl` (whose scene tree is
/// `scene_tree`) in line: `width` 0 hides it, as does the window being
/// unmapped or fullscreen. It goes round the window's box, or round `size`
/// instead while the window is drawn at another (`crate::anim`). `border` is
/// the window's, made on first use.
pub(crate) unsafe fn update(
    border: &mut *mut Border,
    scene_tree: *mut wlr::wlr_scene_tree,
    tl: *mut Toplevel,
    size: Option<(i32, i32)>,
    width: i32,
    radius: i32,
    color: (f32, f32, f32),
) {
    // An X11 window has no surface at all while unmapped.
    let root = crate::window::surface(tl);
    let window_box = if width > 0 && !root.is_null() && (*root).mapped {
        crate::window::window_box(tl).map(|own| size.unwrap_or(own))
    } else {
        None
    };
    let Some((w, h)) = window_box else {
        // An unmapped window's own surfaces hide themselves, but nothing
        // hides this tree for us.
        if !border.is_null() && !(**border).tree.is_null() {
            wlr::wlr_scene_node_set_enabled(&mut (*(**border).tree).node, false);
        }
        return;
    };
    if border.is_null() {
        *border = Box::into_raw(Box::new(Border {
            parent: ptr::null_mut(),
            tree: ptr::null_mut(),
            edges: [ptr::null_mut(); 4],
            corners: [ptr::null_mut(); 4],
            tree_destroy: ptr::null_mut(),
            drawn: None,
            scale: 1.0,
        }));
    }
    let b = &mut **border;
    if !b.tree.is_null() && b.parent != scene_tree {
        // Built under a tree this window no longer uses (one replaced without
        // destroying it). Start over under the current one.
        b.destroy_tree();
    }
    if b.tree.is_null() && !b.build(scene_tree) {
        return;
    }
    // Same clamp as the window's own corners, so the arcs stay concentric on
    // a window smaller than two radii.
    let radius = radius.min(w / 2).min(h / 2).max(0);
    let outer = radius + width;
    b.update_scale(scene_tree, root);
    let px = (((outer as f32 * b.scale) as f64 - 0.001).ceil() as i32).max(1);
    let corner = Corner {
        px,
        width,
        radius,
        color,
    };
    if b.drawn != Some(corner) {
        let buffer = scene::pixel_buffer(px, px, corner_pixels(px, width, radius, color));
        if buffer.is_null() {
            return;
        }
        for &node in &b.corners {
            wlr::wlr_scene_buffer_set_buffer(node, buffer);
        }
        wlr::wlr_buffer_drop(buffer); // the scene buffers hold their own locks
        b.drawn = Some(corner);
    }
    // All of these return early when nothing changed.
    let (r, g, bl) = color;
    for i in 0..4 {
        scene::set_rect_color(b.edges[i], [r, g, bl, 1.0]);
        wlr::wlr_scene_buffer_set_dest_size(b.corners[i], outer, outer);
    }
    let edges = [
        (TOP, (radius, -width), (w - 2 * radius, width)),
        (BOTTOM, (radius, h), (w - 2 * radius, width)),
        (LEFT, (-width, radius), (width, h - 2 * radius)),
        (RIGHT, (w, radius), (width, h - 2 * radius)),
    ];
    for (edge, (x, y), (ew, eh)) in edges {
        scene::set_rect_size(b.edges[edge], ew, eh);
        scene::set_rect_position(b.edges[edge], x, y);
    }
    let corners = [
        (TOP_LEFT, (-width, -width)),
        (TOP_RIGHT, (w - radius, -width)),
        (BOTTOM_LEFT, (-width, h - radius)),
        (BOTTOM_RIGHT, (w - radius, h - radius)),
    ];
    for (corner, (x, y)) in corners {
        wlr::wlr_scene_node_set_position(&mut (*b.corners[corner]).node, x, y);
    }
    wlr::wlr_scene_node_set_enabled(&mut (*b.tree).node, true);
}

/// Free a window's border (its nodes too, if still there); null is a no-op.
pub(crate) unsafe fn destroy(border: *mut Border) {
    if border.is_null() {
        return;
    }
    (*border).destroy_tree();
    drop(Box::from_raw(border));
}

/// The top-left corner, `px` pixels square standing for `width + radius`
/// logical pixels: the band between `radius` and `width + radius` around the
/// corner's bottom-right point, antialiased, as premultiplied RGBA. Radius 0
/// is a solid square.
fn corner_pixels(px: i32, width: i32, radius: i32, color: (f32, f32, f32)) -> Vec<u8> {
    let outer = px as f64; // R, in this buffer's pixels
    let inner = radius as f64 * px as f64 / (width + radius) as f64;
    let color = [color.0, color.1, color.2].map(|c| (c as f64).clamp(0.0, 1.0));
    let mut pixels = Vec::with_capacity(px as usize * px as usize * 4);
    for y in 0..px {
        for x in 0..px {
            let coverage = if radius > 0 {
                let dx = px as f64 - (x as f64 + 0.5);
                let dy = px as f64 - (y as f64 + 0.5);
                let d = (dx * dx + dy * dy).sqrt();
                let out = (outer - d + 0.5).clamp(0.0, 1.0);
                let inside = (d - inner + 1.5).clamp(0.0, 1.0);
                out.min(inside)
            } else {
                1.0
            };
            for c in color {
                pixels.push((c * coverage * 255.0).round() as u8);
            }
            pixels.push((coverage * 255.0).round() as u8);
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::corner_pixels;

    fn pixel(pixels: &[u8], px: i32, x: i32, y: i32) -> [u8; 4] {
        let o = ((y * px + x) * 4) as usize;
        pixels[o..o + 4].try_into().unwrap()
    }

    #[test]
    fn square_corners_are_solid() {
        let pixels = corner_pixels(6, 6, 0, (1.0, 0.5, 0.0));
        assert_eq!(pixels.len(), 6 * 6 * 4);
        assert!(pixels.chunks(4).all(|p| p == [255, 128, 0, 255]));
    }

    #[test]
    fn a_ring_around_the_bottom_right_point() {
        let px = 18; // width 6 + radius 12, at scale 1
        let pixels = corner_pixels(px, 6, 12, (1.0, 0.0, 0.0));
        // Outside the outer arc (the far corner) and inside the inner one
        // (next to the window's corner point): clear.
        assert_eq!(pixel(&pixels, px, 0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(&pixels, px, px - 1, px - 1), [0, 0, 0, 0]);
        // Where it meets the straight edges the band is solid, but for the
        // outer arc's antialiased rim.
        assert_eq!(pixel(&pixels, px, 1, px - 1), [255, 0, 0, 255]);
        assert_eq!(pixel(&pixels, px, px - 1, 1), [255, 0, 0, 255]);
        assert_eq!(pixel(&pixels, px, 0, px - 1), [253, 0, 0, 253]);
    }

    #[test]
    fn mirror_symmetric_and_premultiplied() {
        for (px, width, radius) in [(18, 6, 12), (27, 6, 12), (5, 2, 3)] {
            let pixels = corner_pixels(px, width, radius, (0.2, 0.6, 1.0));
            for y in 0..px {
                for x in 0..px {
                    let p = pixel(&pixels, px, x, y);
                    assert_eq!(p, pixel(&pixels, px, y, x));
                    assert!(p[..3].iter().all(|&c| c <= p[3]));
                }
            }
        }
    }
}
