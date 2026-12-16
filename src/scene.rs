//! What 0xin adds to wlroots' scene graph itself: solid rectangles (output
//! backgrounds, the lock cover, the drag preview, the gesture handle) and
//! images made on the CPU (the wallpaper, border corners), held in a
//! `wlr_buffer` of our own.

use crate::wlr;
use std::os::raw::c_void;
use std::ptr;

/// A solid rectangle under `tree` at (x, y). `color` is RGBA, premultiplied.
pub(crate) unsafe fn add_rect(
    tree: *mut wlr::wlr_scene_tree,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    color: [f32; 4],
) -> *mut wlr::wlr_scene_rect {
    let rect = wlr::wlr_scene_rect_create(tree, width, height, color.as_ptr());
    if !rect.is_null() {
        wlr::wlr_scene_node_set_position(&mut (*rect).node, x, y);
    }
    rect
}

pub(crate) unsafe fn destroy_rect(rect: *mut wlr::wlr_scene_rect) {
    wlr::wlr_scene_node_destroy(&mut (*rect).node);
}

/// Show or hide. Toggling a rect that spans an output damages all of it,
/// which is how a full repaint is forced (src/output.rs).
pub(crate) unsafe fn set_rect_enabled(rect: *mut wlr::wlr_scene_rect, enabled: bool) {
    wlr::wlr_scene_node_set_enabled(&mut (*rect).node, enabled);
}

pub(crate) unsafe fn set_rect_position(rect: *mut wlr::wlr_scene_rect, x: i32, y: i32) {
    wlr::wlr_scene_node_set_position(&mut (*rect).node, x, y);
}

pub(crate) unsafe fn set_rect_size(rect: *mut wlr::wlr_scene_rect, width: i32, height: i32) {
    wlr::wlr_scene_rect_set_size(rect, width, height);
}

pub(crate) unsafe fn set_rect_color(rect: *mut wlr::wlr_scene_rect, color: [f32; 4]) {
    wlr::wlr_scene_rect_set_color(rect, color.as_ptr());
}

/// An image under `tree`, its top-left at layout (x, y), shown `width` x
/// `height` layout pixels big. `pixels` are `px_width` x `px_height` RGBA,
/// premultiplied: an output whose scale isn't 1 gets its own pixel size, so
/// it is sharp there, and anything else is scaled smoothly. Null if it
/// couldn't be made.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn add_image(
    tree: *mut wlr::wlr_scene_tree,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    px_width: i32,
    px_height: i32,
    pixels: Vec<u8>,
) -> *mut wlr::wlr_scene_buffer {
    let buffer = pixel_buffer(px_width, px_height, pixels);
    if buffer.is_null() {
        return ptr::null_mut();
    }
    let node = wlr::wlr_scene_buffer_create(tree, buffer);
    // The scene took its own lock: drop ours, so destroying the node frees
    // the pixels.
    wlr::wlr_buffer_drop(buffer);
    if node.is_null() {
        return ptr::null_mut();
    }
    wlr::wlr_scene_buffer_set_dest_size(node, width, height);
    wlr::wlr_scene_buffer_set_filter_mode(
        node,
        wlr::wlr_scale_filter_mode_WLR_SCALE_FILTER_BILINEAR,
    );
    wlr::wlr_scene_node_set_position(&mut (*node).node, x, y);
    node
}

/// Remove an image made by `add_image`; null is a no-op.
/// Move an image to `x`,`y` and draw it `width` x `height` there.
pub(crate) unsafe fn place_image(
    node: *mut wlr::wlr_scene_buffer,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) {
    wlr::wlr_scene_buffer_set_dest_size(node, width, height);
    wlr::wlr_scene_node_set_position(&mut (*node).node, x, y);
}

pub(crate) unsafe fn destroy_image(node: *mut wlr::wlr_scene_buffer) {
    if !node.is_null() {
        wlr::wlr_scene_node_destroy(&mut (*node).node);
    }
}

/// DRM_FORMAT_ABGR8888: R, G, B, A bytes in memory (drm_fourcc.h's
/// `fourcc_code('A', 'B', '2', '4')`, which bindgen can't evaluate).
const DRM_FORMAT_ABGR8888: u32 = u32::from_le_bytes(*b"AB24");

/// A `wlr_buffer` of pixels made on the CPU, rows of `width * 4` bytes.
/// wlroots frees it (`pixel_buffer_destroy`) once its last lock is dropped.
#[repr(C)]
struct PixelBuffer {
    base: wlr::wlr_buffer,
    pixels: Vec<u8>,
}

static PIXEL_BUFFER_IMPL: wlr::wlr_buffer_impl = wlr::wlr_buffer_impl {
    destroy: Some(pixel_buffer_destroy),
    get_dmabuf: None,
    get_shm: None,
    begin_data_ptr_access: Some(pixel_buffer_begin_access),
    end_data_ptr_access: Some(pixel_buffer_end_access),
};

/// A buffer holding `pixels` (`width` x `height` RGBA, premultiplied), with
/// one lock for the caller to drop (`wlr_buffer_drop`) once something else
/// holds it. Null if the sizes don't add up.
pub(crate) unsafe fn pixel_buffer(
    width: i32,
    height: i32,
    pixels: Vec<u8>,
) -> *mut wlr::wlr_buffer {
    if width <= 0 || height <= 0 || pixels.len() != width as usize * height as usize * 4 {
        return ptr::null_mut();
    }
    let buffer = Box::into_raw(Box::new(PixelBuffer {
        // wlr_buffer_init sets every field.
        base: std::mem::zeroed(),
        pixels,
    }));
    wlr::wlr_buffer_init(&mut (*buffer).base, &PIXEL_BUFFER_IMPL, width, height);
    &mut (*buffer).base
}

unsafe extern "C" fn pixel_buffer_destroy(base: *mut wlr::wlr_buffer) {
    wlr::wlr_buffer_finish(base);
    // `base` is the first field, so this is the PixelBuffer.
    drop(Box::from_raw(base as *mut PixelBuffer));
}

unsafe extern "C" fn pixel_buffer_begin_access(
    base: *mut wlr::wlr_buffer,
    _flags: u32,
    data: *mut *mut c_void,
    format: *mut u32,
    stride: *mut usize,
) -> bool {
    let buffer = base as *mut PixelBuffer;
    *data = (*buffer).pixels.as_mut_ptr() as *mut c_void;
    *format = DRM_FORMAT_ABGR8888;
    *stride = (*buffer).base.width as usize * 4;
    true
}

unsafe extern "C" fn pixel_buffer_end_access(_base: *mut wlr::wlr_buffer) {}

/// Where a tree sits, relative to its parent.
pub(crate) unsafe fn set_tree_position(tree: *mut wlr::wlr_scene_tree, x: i32, y: i32) {
    wlr::wlr_scene_node_set_position(&mut (*tree).node, x, y);
}

/// Crop a window's surfaces to `width` x `height` (surface-local), so a
/// client that ignores its tile size can't spill into the next tile. 0 x 0
/// turns cropping off (floating windows size themselves).
pub(crate) unsafe fn set_tree_clip(tree: *mut wlr::wlr_scene_tree, width: i32, height: i32) {
    let clip = wlr::wlr_box {
        x: 0,
        y: 0,
        width,
        height,
    };
    wlr::wlr_scene_subsurface_tree_set_clip(&mut (*tree).node, &clip);
}

pub(crate) unsafe fn destroy_tree(tree: *mut wlr::wlr_scene_tree) {
    wlr::wlr_scene_node_destroy(&mut (*tree).node);
}

pub(crate) unsafe fn set_tree_enabled(tree: *mut wlr::wlr_scene_tree, enabled: bool) {
    wlr::wlr_scene_node_set_enabled(&mut (*tree).node, enabled);
}

/// Move a tree under another parent (a window between the tiled, floating
/// and fullscreen layers).
pub(crate) unsafe fn reparent_tree(
    tree: *mut wlr::wlr_scene_tree,
    parent: *mut wlr::wlr_scene_tree,
) {
    wlr::wlr_scene_node_reparent(&mut (*tree).node, parent);
}

pub(crate) unsafe fn raise_tree_to_top(tree: *mut wlr::wlr_scene_tree) {
    wlr::wlr_scene_node_raise_to_top(&mut (*tree).node);
}

/// Set the opacity of the client surfaces in a window's tree. Not the
/// border's corner pieces, which are buffers in that tree too and stay as
/// opaque as its edges.
pub(crate) unsafe fn set_tree_opacity(tree: *mut wlr::wlr_scene_tree, opacity: f32) {
    unsafe extern "C" fn set(
        buffer: *mut wlr::wlr_scene_buffer,
        _sx: i32,
        _sy: i32,
        data: *mut c_void,
    ) {
        if !wlr::wlr_scene_surface_try_from_buffer(buffer).is_null() {
            wlr::wlr_scene_buffer_set_opacity(buffer, *(data as *const f32));
        }
    }
    let mut opacity = opacity;
    wlr::wlr_scene_node_for_each_buffer(
        &mut (*tree).node,
        Some(set),
        &mut opacity as *mut f32 as *mut c_void,
    );
}
