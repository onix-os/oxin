#define WLR_USE_UNSTABLE
#include <drm_fourcc.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <wlr/backend.h>
#include <wlr/backend/headless.h>
#include <wlr/backend/multi.h>
#include <wlr/interfaces/wlr_buffer.h>
#include <wlr/types/wlr_cursor.h>
#include <wlr/types/wlr_output.h>
#include <wlr/types/wlr_output_layout.h>
#include <wlr/types/wlr_scene.h>
#include <wlr/util/log.h>

#include "oxide_shim_internal.h"

struct oxide_listener *oxide_backend_add_new_output(
        struct wlr_backend *backend, oxide_callback callback, void *userdata) {
    return signal_add(&backend->events.new_output, callback, userdata);
}

// Output destroy fires when a monitor is removed — including when logind
// disables the seat on a VT switch (the DRM backend tears the output down).
// Rust uses this to remove its frame listener (else wlr_output_finish asserts)
// and drop the output from its list. `data` is the wlr_output.
struct oxide_listener *oxide_output_add_destroy(
        struct wlr_output *output, oxide_callback callback, void *userdata) {
    return signal_add(&output->events.destroy, callback, userdata);
}

struct oxide_listener *oxide_output_add_frame(
        struct wlr_output *output, oxide_callback callback, void *userdata) {
    return signal_add(&output->events.frame, callback, userdata);
}

void oxide_output_enable(struct wlr_output *output, float scale) {
    struct wlr_output_state state;
    wlr_output_state_init(&state);
    wlr_output_state_set_enabled(&state, true);

    // Windowed backends (nested Wayland/X11) expose no modes; only real
    // displays do. Pick the preferred one when present.
    struct wlr_output_mode *mode = wlr_output_preferred_mode(output);
    if (mode != NULL) {
        wlr_output_state_set_mode(&state, mode);
    }

    wlr_output_state_set_scale(&state, scale);

    wlr_output_commit_state(output, &state);
    wlr_output_state_finish(&state);
}

// Flip the output's physical power state (DPMS on/off) without touching mode
// or scale — used by the wlr-output-power-management-unstable-v1 handler.
void oxide_output_set_powered(struct wlr_output *output, bool enabled) {
    struct wlr_output_state state;
    wlr_output_state_init(&state);
    wlr_output_state_set_enabled(&state, enabled);
    wlr_output_commit_state(output, &state);
    wlr_output_state_finish(&state);
}

// Rotate/flip the output. `transform` is a raw WL_OUTPUT_TRANSFORM_* value
// (0=normal, 1=90, 2=180, 3=270, 4-7=flipped variants) — passed as a plain
// uint32_t across the Rust FFI boundary rather than binding the wayland enum.
// Swaps the output's effective width/height for 90/270, which
// wlr_output_layout_get_box picks up on the next call so Rust can re-tile.
void oxide_output_set_transform(struct wlr_output *output, uint32_t transform) {
    struct wlr_output_state state;
    wlr_output_state_init(&state);
    wlr_output_state_set_transform(&state, (enum wl_output_transform)transform);
    wlr_output_commit_state(output, &state);
    wlr_output_state_finish(&state);
}

// The connector name (e.g. "eDP-1", "HDMI-A-1") — read once by Rust and
// converted to an owned String immediately, so there's no pointer lifetime to
// worry about on the Rust side.
const char *oxide_output_name(struct wlr_output *output) {
    return output->name;
}

// Create an ordered child tree directly under the scene root. Creation order
// is paint order (later = on top) — this is how we get correct layer-shell
// z-ordering without touching wlroots' internals.
struct wlr_scene_tree *oxide_scene_add_layer_tree(struct wlr_scene *scene) {
    return wlr_scene_tree_create(&scene->tree);
}

struct wlr_scene_rect *oxide_scene_add_output_background(struct wlr_scene_tree *tree,
        struct wlr_output *output, int x, int y, float r, float g, float b) {
    const float color[4] = {r, g, b, 1.0f};
    struct wlr_scene_rect *rect =
            wlr_scene_rect_create(tree, output->width, output->height, color);
    // Scene nodes share one coordinate space; place this output's background at
    // the output's position in the layout so multiple monitors don't overlap.
    wlr_scene_node_set_position(&rect->node, x, y);
    return rect;
}

struct wlr_scene_rect *oxide_scene_add_rect(struct wlr_scene_tree *tree,
        int x, int y, int width, int height, float r, float g, float b,
        float a) {
    const float color[4] = {r, g, b, a};
    struct wlr_scene_rect *rect = wlr_scene_rect_create(tree, width, height, color);
    wlr_scene_node_set_position(&rect->node, x, y);
    return rect;
}

// Remove a background rectangle (when its output is destroyed).
void oxide_scene_rect_destroy(struct wlr_scene_rect *rect) {
    wlr_scene_node_destroy(&rect->node);
}

// Enable/disable a background rect. Toggling it off then on damages the whole
// output region (the rect spans the output), which forces a full re-present —
// used on VT resume so idle windows, which produce no damage of their own, get
// flipped back to the screen instead of staying black.
void oxide_scene_rect_set_enabled(struct wlr_scene_rect *rect, bool enabled) {
    wlr_scene_node_set_enabled(&rect->node, enabled);
}

void oxide_scene_rect_set_position(struct wlr_scene_rect *rect, int x, int y) {
    wlr_scene_node_set_position(&rect->node, x, y);
}

void oxide_scene_rect_set_color(struct wlr_scene_rect *rect, float r, float g,
        float b, float a) {
    const float color[4] = {r, g, b, a};
    wlr_scene_rect_set_color(rect, color);
}

void oxide_scene_rect_set_size(struct wlr_scene_rect *rect, int width, int height) {
    wlr_scene_rect_set_size(rect, width, height);
}

struct oxide_pixel_buffer {
    struct wlr_buffer base;
    uint8_t *pixels;
    size_t stride;
};

static void pixel_buffer_destroy(struct wlr_buffer *base) {
    struct oxide_pixel_buffer *buffer =
            wl_container_of(base, buffer, base);
    wlr_buffer_finish(base);
    free(buffer->pixels);
    free(buffer);
}

static bool pixel_buffer_begin_data_ptr_access(struct wlr_buffer *base,
        uint32_t flags, void **data, uint32_t *format, size_t *stride) {
    (void)flags;
    struct oxide_pixel_buffer *buffer =
            wl_container_of(base, buffer, base);
    *data = buffer->pixels;
    *format = DRM_FORMAT_ABGR8888;
    *stride = buffer->stride;
    return true;
}

static void pixel_buffer_end_data_ptr_access(struct wlr_buffer *base) {
    (void)base;
}

static const struct wlr_buffer_impl pixel_buffer_impl = {
    .destroy = pixel_buffer_destroy,
    .begin_data_ptr_access = pixel_buffer_begin_data_ptr_access,
    .end_data_ptr_access = pixel_buffer_end_data_ptr_access,
};

struct wlr_buffer *oxide_pixel_buffer_create(int width, int height,
        size_t stride, uint8_t **pixels) {
    if (width <= 0 || height <= 0 || stride < (size_t)width * 4) {
        return NULL;
    }
    struct oxide_pixel_buffer *buffer = calloc(1, sizeof(*buffer));
    if (buffer == NULL) {
        return NULL;
    }
    buffer->stride = stride;
    buffer->pixels = calloc((size_t)height, stride);
    if (buffer->pixels == NULL) {
        free(buffer);
        return NULL;
    }
    wlr_buffer_init(&buffer->base, &pixel_buffer_impl, width, height);
    *pixels = buffer->pixels;
    return &buffer->base;
}

void *oxide_scene_add_wallpaper(struct wlr_scene_tree *tree, int x, int y,
        int buffer_width, int buffer_height, int dest_width, int dest_height,
        const uint8_t *pixels, size_t stride) {
    if (dest_width <= 0 || dest_height <= 0 || pixels == NULL) {
        return NULL;
    }
    uint8_t *copy;
    struct wlr_buffer *buffer = oxide_pixel_buffer_create(buffer_width,
            buffer_height, stride, &copy);
    if (buffer == NULL) {
        return NULL;
    }
    memcpy(copy, pixels, stride * (size_t)buffer_height);

    struct wlr_scene_buffer *scene_buffer = wlr_scene_buffer_create(tree, buffer);
    // The scene took its own lock. Drop the producer reference so destroying
    // the node releases the final lock and frees our copied pixels.
    wlr_buffer_drop(buffer);
    if (scene_buffer == NULL) {
        return NULL;
    }
    wlr_scene_buffer_set_dest_size(scene_buffer, dest_width, dest_height);
    wlr_scene_buffer_set_filter_mode(scene_buffer, WLR_SCALE_FILTER_BILINEAR);
    wlr_scene_node_set_position(&scene_buffer->node, x, y);
    return scene_buffer;
}

void oxide_scene_wallpaper_destroy(void *wallpaper) {
    if (wallpaper != NULL) {
        struct wlr_scene_buffer *scene_buffer = wallpaper;
        wlr_scene_node_destroy(&scene_buffer->node);
    }
}

// Which output is under the cursor right now (NULL if none). Lets Rust target
// the monitor the mouse is on for new windows / workspace switches.
struct wlr_output *oxide_output_at_cursor(struct wlr_cursor *cursor,
        struct wlr_output_layout *layout) {
    return wlr_output_layout_output_at(layout, cursor->x, cursor->y);
}

// Read an output's box (position + size) in layout coordinates, so Rust can tile
// windows within the correct monitor. (Touches wlr_box internals.)
void oxide_output_layout_get_box(struct wlr_output_layout *layout,
        struct wlr_output *output, int *x, int *y, int *width, int *height) {
    struct wlr_box box;
    wlr_output_layout_get_box(layout, output, &box);
    *x = box.x;
    *y = box.y;
    *width = box.width;
    *height = box.height;
}

// Ask the output to emit a `frame` event when it's ready to draw. Used to kick
// the first paint of a (re)created output without rendering before it's ready —
// the frame handler then does a full repaint, so resumed windows reappear.
void oxide_output_schedule_frame(struct wlr_output *output) {
    wlr_output_schedule_frame(output);
}

void oxide_scene_output_render(struct wlr_scene_output *scene_output) {
    // The scene does the damage-tracked render pass internally, then we tell
    // clients their frame was shown so they can produce the next one.
    wlr_scene_output_commit(scene_output, NULL);
    oxide_scene_output_frame_done(scene_output);
}

void oxide_scene_output_frame_done(struct wlr_scene_output *scene_output) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    wlr_scene_output_send_frame_done(scene_output, &now);
}

struct oxide_listener *oxide_buffer_add_destroy(struct wlr_buffer *buffer,
        oxide_callback callback, void *userdata) {
    return signal_add(&buffer->events.destroy, callback, userdata);
}

void oxide_output_get_size(struct wlr_output *output, int *width, int *height) {
    *width = output->width;
    *height = output->height;
}

// Hotplug on the headless backend, for testing what plugging and unplugging a
// monitor does without one (`0xinctl headless-output`). wlr_backend_autocreate
// returns a multi-backend, so the headless one is looked for inside it.
static void find_headless(struct wlr_backend *backend, void *data) {
    struct wlr_backend **found = data;
    if (*found == NULL && wlr_backend_is_headless(backend)) {
        *found = backend;
    }
}

bool oxide_headless_add_output(struct wlr_backend *backend, int width,
        int height) {
    struct wlr_backend *headless = NULL;
    if (wlr_backend_is_multi(backend)) {
        wlr_multi_for_each_backend(backend, find_headless, &headless);
    } else if (wlr_backend_is_headless(backend)) {
        headless = backend;
    }
    if (headless == NULL) {
        return false;
    }
    return wlr_headless_add_output(headless, width, height) != NULL;
}

bool oxide_headless_ensure(struct wlr_backend *backend,
        struct wl_event_loop *loop) {
    if (!wlr_backend_is_multi(backend)) {
        return false;
    }
    struct wlr_backend *headless = NULL;
    wlr_multi_for_each_backend(backend, find_headless, &headless);
    if (headless != NULL) {
        return false; // WLR_BACKENDS=headless already brought one
    }
    headless = wlr_headless_backend_create(loop);
    if (headless == NULL || !wlr_multi_backend_add(backend, headless)) {
        wlr_log(WLR_ERROR, "0xin: could not add a headless backend; "
                "`0xinctl headless-output add` will not work");
        return false;
    }
    return true;
}

bool oxide_headless_remove_output(struct wlr_output *output) {
    // Only headless outputs are ours to destroy; a real one belongs to its
    // backend, which destroys it when the monitor is unplugged.
    if (!wlr_output_is_headless(output)) {
        return false;
    }
    wlr_output_destroy(output);
    return true;
}
