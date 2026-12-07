#ifndef OXIN_SHIM_H
#define OXIN_SHIM_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// Opaque to Rust; full definitions live in the wlroots headers / shim .c.
struct wl_display;
struct wl_event_loop;
struct wlr_backend;
struct wlr_output;
struct wlr_scene;
struct wlr_scene_output;
struct wlr_scene_tree;
struct wlr_scene_rect;
struct wlr_xdg_shell;
struct wlr_xdg_toplevel;
struct wlr_layer_shell_v1;
struct wlr_layer_surface_v1;
struct wlr_session_lock_manager_v1;
struct wlr_session_lock_v1;
struct wlr_session_lock_surface_v1;
struct wlr_scene_layer_surface_v1;
struct wlr_xdg_decoration_manager_v1;
struct wlr_seat;
struct wlr_input_device;
struct wlr_cursor;
struct wlr_pointer_gestures_v1;
struct wlr_output_layout;
struct wlr_session;
struct wlr_output_power_manager_v1;
struct wlr_output_power_v1_set_mode_event;
struct wlr_renderer;
struct wlr_allocator;
struct oxide_listener;

// Generic event callback handed to Rust: (userdata, signal-data).
typedef void (*oxide_callback)(void *userdata, void *data);

// Key callback: returns true if the keysym was consumed as a binding (and so
// must NOT be forwarded to the focused client). `is_virtual`: the key came
// from a client's virtual keyboard (an on-screen keyboard, a remote-desktop
// server), not from hardware.
typedef bool (*oxide_key_callback)(void *userdata, uint32_t keysym,
        uint32_t modifiers, bool pressed, bool is_virtual);

// Pointer-grab callbacks (Mod+drag move/resize of floating windows).
// Button: called on press (with the clicked root surface, held modifiers and
// cursor position) and on release (root_surface NULL, modifiers 0); returning
// true consumes the event — a grab started or ended, don't forward it to the
// client. Motion: called with the cursor's layout position; returning true
// means a grab is active and handled the motion.
struct wlr_surface;
typedef bool (*oxide_grab_button_callback)(void *userdata,
        struct wlr_surface *root_surface, uint32_t button, uint32_t modifiers,
        bool pressed, double cx, double cy);
typedef bool (*oxide_grab_motion_callback)(void *userdata, double cx,
        double cy);
typedef void (*oxide_gesture_callback)(void *userdata, uint32_t trigger);

// --- toolchain / logging ---------------------------------------------------
const char *oxide_wlroots_version(void);
void oxide_log_init(void);

// Resolve a key name (case-insensitive, e.g. "Return"/"q"/"1") to an xkb keysym
// for the config parser. Returns 0 for an unknown name.
uint32_t oxide_keysym_from_name(const char *name);

// Terminate the display loop on SIGINT/SIGTERM (graceful shutdown).
void oxide_setup_signals(struct wl_event_loop *loop, struct wl_display *display);
// Call `callback(userdata, NULL)` whenever fd becomes readable.
void *oxide_event_loop_add_readable(struct wl_event_loop *loop, int fd,
        oxide_callback callback, void *userdata);
void *oxide_event_loop_add_timer(struct wl_event_loop *loop, int delay_ms,
        oxide_callback callback, void *userdata);
void oxide_event_source_remove(void *source);
// inotify for config live reload (shim/config_watch.c). `open` returns a
// nonblocking fd or -1; `watch_dir` adds a directory watch; `drain` reads
// every pending event and reports whether any could change the config (a
// `.lua` file, a directory, or a queue overflow).
int oxide_inotify_open(void);
bool oxide_inotify_watch_dir(int fd, const char *path);
bool oxide_inotify_drain(int fd);
// Reset the compositor's signal state (ignored SIGCHLD, blocked INT/TERM) in
// a forked child before exec, so clients start with clean signals. Must be
// called from every spawn path's pre_exec.
void oxide_reset_child_signals(void);

// Publish virtual-keyboard-unstable-v1 and attach each client-created virtual
// keyboard to `seat`. Its keys are offered to `key_callback` like hardware
// ones, flagged `is_virtual`; Rust decides whether they may trigger binds.
void oxide_virtual_keyboard_setup(struct wl_display *display,
        struct wlr_seat *seat, oxide_key_callback key_callback,
        void *key_userdata);

// keyboard-shortcuts-inhibit-v1 (shim/shortcuts_inhibit.c). `changed` runs
// whenever a client starts or stops asking for all keys; Rust re-checks what
// the focused window gets.
struct oxide_shortcuts_inhibit;
struct oxide_shortcuts_inhibit *oxide_shortcuts_inhibit_setup(
        struct wl_display *display, oxide_callback changed, void *userdata);
// Whether a new request is granted straight away (`oxin.shortcuts_inhibit`).
void oxide_shortcuts_inhibit_set_grant(struct oxide_shortcuts_inhibit *ctx,
        bool grant);
// Whether the surface with keyboard focus has a granted request.
bool oxide_shortcuts_inhibited(struct oxide_shortcuts_inhibit *ctx,
        struct wlr_seat *seat);
// Grant or withdraw the focused surface's request; false when it made none.
bool oxide_shortcuts_inhibit_set(struct oxide_shortcuts_inhibit *ctx,
        struct wlr_seat *seat, bool active);
// Publish text-input-v3 and report whether the focused client has enabled a
// text field. The callback data is 1 for visible and 0 for hidden.
void oxide_text_input_setup(struct wl_display *display, struct wlr_seat *seat,
        oxide_callback visibility_callback, void *userdata);

// Switch to virtual terminal `vt` (1-based); no-op if `session` is NULL.
void oxide_session_change_vt(struct wlr_session *session, unsigned vt);
// Subscribe to session active changes (VT switch away/back). NULL if no session.
struct oxide_listener *oxide_session_add_active(struct wlr_session *session,
        oxide_callback callback, void *userdata);
// True while the session owns the VT (false while switched away).
bool oxide_session_is_active(struct wlr_session *session);

// --- listener glue ---------------------------------------------------------
struct oxide_listener *oxide_backend_add_new_output(
        struct wlr_backend *backend, oxide_callback callback, void *userdata);
struct oxide_listener *oxide_output_add_frame(
        struct wlr_output *output, oxide_callback callback, void *userdata);
// Fires when an output is destroyed (unplug, or VT-switch seat disable).
struct oxide_listener *oxide_output_add_destroy(
        struct wlr_output *output, oxide_callback callback, void *userdata);

// --- output / scene helpers ------------------------------------------------
// Enable the output (owns the wlr_output_state init/commit/finish dance),
// applying `scale` (1.0 if the config doesn't set one).
void oxide_output_enable(struct wlr_output *output, float scale);
// The connector name (e.g. "eDP-1", "HDMI-A-1"), for matching against a
// `monitor = NAME, ...` config entry.
const char *oxide_output_name(struct wlr_output *output);
// Add an output to the headless backend inside `backend` (false if there is
// none), or destroy a headless output (false if it is not one). For testing
// monitor hotplug with `0xinctl headless-output`.
bool oxide_headless_add_output(struct wlr_backend *backend, int width,
        int height);
bool oxide_headless_remove_output(struct wlr_output *output);
// Give the backend a headless child if it has none, so headless outputs can
// be added next to real (DRM) or nested ones: a virtual monitor that only a
// remote viewer sees. Before the renderer is made. True if one was added.
bool oxide_headless_ensure(struct wlr_backend *backend,
        struct wl_event_loop *loop);

// What a program driving this session from outside needs (remote_access.c):
// wlr-virtual-pointer (plugged into `cursor`), wlr and ext data-control, and
// ext-image-copy-capture with its output capture source.
void oxide_remote_access_setup(struct wl_display *display,
        struct wlr_cursor *cursor);
// Create an ordered child tree directly under the scene root. Rust calls this
// once per z-layer at startup (bg_fallback, layer_bg, layer_bottom, normal,
// layer_top, layer_overlay); creation order is paint order (later = on top).
struct wlr_scene_tree *oxide_scene_add_layer_tree(struct wlr_scene *scene);
// Add a solid-color background rectangle, sized to `output`, positioned at the
// output's (x, y) in the layout so multiple outputs don't overlap at the
// origin, under `tree` (the bg_fallback layer). Returns the rect so Rust can
// destroy it when the output goes away.
struct wlr_scene_rect *oxide_scene_add_output_background(struct wlr_scene_tree *tree,
        struct wlr_output *output, int x, int y, float r, float g, float b);
struct wlr_scene_rect *oxide_scene_add_rect(struct wlr_scene_tree *tree,
        int x, int y, int width, int height, float r, float g, float b,
        float a);
// Destroy a background rect created above.
void oxide_scene_rect_destroy(struct wlr_scene_rect *rect);
// Enable/disable a background rect (toggle to force a full-output repaint).
void oxide_scene_rect_set_enabled(struct wlr_scene_rect *rect, bool enabled);
void oxide_scene_rect_set_position(struct wlr_scene_rect *rect, int x, int y);
// Recolour a rect in place (a background whose colour a config reload changed).
void oxide_scene_rect_set_color(struct wlr_scene_rect *rect, float r, float g,
        float b, float a);
// A CPU-memory wlr_buffer of `width` x `height` pixels, zero-filled, its
// pixels at `*pixels` (`stride` bytes per row, at least width * 4): RGBA8888
// in memory order (DRM_FORMAT_ABGR8888), premultiplied alpha. The caller
// holds the one reference — wlr_buffer_drop it once something else (a scene
// buffer) has taken its own lock. NULL on bad sizes or allocation failure.
struct wlr_buffer *oxide_pixel_buffer_create(int width, int height,
        size_t stride, uint8_t **pixels);
// Copy an RGBA8888 pixel image into an owned wlroots buffer and add it to the
// scene. The buffer may be a different size from its logical destination.
void *oxide_scene_add_wallpaper(struct wlr_scene_tree *tree, int x, int y,
        int buffer_width, int buffer_height, int dest_width, int dest_height,
        const uint8_t *pixels, size_t stride);
void oxide_scene_wallpaper_destroy(void *wallpaper);
// Read an output's layout box (position + pixel size) for per-output tiling.
void oxide_output_layout_get_box(struct wlr_output_layout *layout,
        struct wlr_output *output, int *x, int *y, int *width, int *height);
// The output currently under the cursor (NULL if none).
struct wlr_output *oxide_output_at_cursor(struct wlr_cursor *cursor,
        struct wlr_output_layout *layout);
// Render + present one frame for this scene output (owns the timespec/clock).
void oxide_scene_output_render(struct wlr_scene_output *scene_output);
// Tell the clients on this output their frame was shown, so they draw the
// next (0xin's own renderer presents the frame itself, then calls this).
void oxide_scene_output_frame_done(struct wlr_scene_output *scene_output);
// Called with the buffer when `buffer` is destroyed (the own renderer's
// texture cache drops its texture then).
struct wlr_buffer;
struct oxide_listener *oxide_buffer_add_destroy(struct wlr_buffer *buffer,
        oxide_callback callback, void *userdata);
// Request a `frame` event once the output is ready (kicks the first paint).
void oxide_output_schedule_frame(struct wlr_output *output);
// Enable/disable the output's physical power state (DPMS on/off) — owns the
// wlr_output_state commit dance, same shape as oxide_output_enable but
// without touching mode/scale.
void oxide_output_set_powered(struct wlr_output *output, bool enabled);
// Rotate/flip the output. `transform` is a raw WL_OUTPUT_TRANSFORM_* value
// (0=normal, 1=90, 2=180, 3=270, 4-7=flipped variants) rather than the
// wayland enum, so Rust can pass a plain u32 without binding it. Owns the
// wlr_output_state commit dance, same shape as oxide_output_set_powered.
void oxide_output_set_transform(struct wlr_output *output, uint32_t transform);
// Resize a rect created above (e.g. the per-output background) in place.
void oxide_scene_rect_set_size(struct wlr_scene_rect *rect, int width, int height);

// --- xdg-shell (app windows) ----------------------------------------------
struct oxide_listener *oxide_xdg_shell_add_new_toplevel(
        struct wlr_xdg_shell *shell, oxide_callback callback, void *userdata);
// Configure XDG popups after their initial commit so they can map, give each
// one its own scene node (wlr_scene_xdg_surface_create on the toplevel covers
// sub-surfaces only, never popups), and unconstrain it against its output —
// again on every reposition — so a menu near an edge stays on screen. `layout`
// may be NULL to skip the latter. Popups of layer surfaces get their node from
// oxide_layer_surface_setup_popups instead.
void oxide_xdg_shell_setup_popups(struct wlr_xdg_shell *shell,
        struct wlr_output_layout *layout);
// Add a toplevel to the scene graph, under `tree` (the normal/app-window
// layer). Returns the scene tree node so Rust can position it. (Use
// oxide_xdg_add_commit for the initial-configure listener.)
struct wlr_scene_tree *oxide_scene_add_xdg_toplevel(struct wlr_scene_tree *tree,
        struct wlr_xdg_toplevel *toplevel);

// Commit listener (fires every commit; Rust filters for the initial one and
// answers it with a sized configure). Returns the listener so Rust can
// remove it on destroy with the others.
struct oxide_listener *oxide_xdg_add_commit(struct wlr_xdg_toplevel *toplevel,
        oxide_callback callback, void *userdata);

// A new wl_subsurface was added to `surface`'s current state — fires for a
// toplevel's own root surface, and (register this again inside the callback)
// recursively for any subsurface found, since a subsurface can itself have
// subsurfaces. Used to track corner-radius masking independently of the
// parent's own commits; see shim/gles2_corner.c's module comment.
struct oxide_listener *oxide_surface_add_new_subsurface(
        struct wlr_surface *surface, oxide_callback callback, void *userdata);
// Calls `callback(userdata, subsurface)` once for every wl_subsurface already
// in `surface`'s current state — the ones whose new_subsurface signal fired
// before anyone was listening (direct children only; recurse from the
// callback, the same way new_subsurface itself is followed down).
void oxide_surface_for_each_subsurface(struct wlr_surface *surface,
        oxide_callback callback, void *userdata);
// The wlr_surface behind a wlr_subsurface (an opaque pointer here — as handed
// to a new_subsurface callback's `data`).
struct wlr_surface *oxide_subsurface_surface(void *subsurface);
struct oxide_listener *oxide_subsurface_add_destroy(void *subsurface,
        oxide_callback callback, void *userdata);
// A generic per-surface commit listener (oxide_xdg_add_commit above is the
// same thing for a toplevel's own root surface specifically); used for
// subsurfaces, which can commit independently of their parent when
// desynchronized (wl_subsurface.set_desync).
struct oxide_listener *oxide_surface_add_commit(struct wlr_surface *surface,
        oxide_callback callback, void *userdata);

// True only on the client's very first commit (must be answered with a
// configure or the client never maps).
bool oxide_xdg_initial_commit(struct wlr_xdg_toplevel *toplevel);
// Mark a window tiled on all edges, making our configure sizes binding
// rather than a "floating" hint clients may override with a saved size.
void oxide_xdg_toplevel_set_tiled_all(struct wlr_xdg_toplevel *toplevel);
// Clear the tiled states again (the tiled -> floating toggle): configures go
// back to floating semantics and the client may keep its natural size.
void oxide_xdg_toplevel_set_tiled_none(struct wlr_xdg_toplevel *toplevel);

// Float-detection accessors: a dialog's parent toplevel (NULL if none), the
// client's app id (NULL if never set), whether the client committed a fixed
// (min == max, nonzero) size, and the current effective geometry size.
struct wlr_xdg_toplevel *oxide_xdg_toplevel_parent(
        struct wlr_xdg_toplevel *toplevel);
const char *oxide_xdg_toplevel_app_id(struct wlr_xdg_toplevel *toplevel);
const char *oxide_xdg_toplevel_title(struct wlr_xdg_toplevel *toplevel);
bool oxide_xdg_toplevel_fixed_size(struct wlr_xdg_toplevel *toplevel);
void oxide_xdg_toplevel_geometry(struct wlr_xdg_toplevel *toplevel,
        int *width, int *height);
// The window's own box, in logical pixels: its xdg geometry, or its root
// surface's committed size if the client never set one (the xdg-shell
// default). In the toplevel's scene tree this box starts at (0,0) —
// wlr_scene_xdg_surface_create offsets the surfaces by -geometry.x/y to put
// it there. The box corner-radius masking rounds and the border goes
// around. False while there is nothing committed yet.
bool oxide_xdg_toplevel_window_box(struct wlr_xdg_toplevel *toplevel,
        int *width, int *height);
// The seat's keyboard focus moved, by any route — a keybinding, a click, a
// workspace switch, a lock screen, a layer surface asking for the keyboard.
// The callback's data is the wlroots event; read it with the getter below.
struct oxide_listener *oxide_seat_add_keyboard_focus_change(
        struct wlr_seat *seat, oxide_callback callback, void *userdata);
// The surface that now has keyboard focus (NULL for none).
struct wlr_surface *oxide_keyboard_focus_change_new_surface(void *event);

// Unsubscribe and free a listener returned by one of the add helpers.
void oxide_listener_remove(struct oxide_listener *listener);

// Lifecycle listeners on a toplevel (Rust drives window tracking & layout).
struct oxide_listener *oxide_xdg_add_map(struct wlr_xdg_toplevel *toplevel,
        oxide_callback callback, void *userdata);
struct oxide_listener *oxide_xdg_add_unmap(struct wlr_xdg_toplevel *toplevel,
        oxide_callback callback, void *userdata);
struct oxide_listener *oxide_xdg_add_destroy(struct wlr_xdg_toplevel *toplevel,
        oxide_callback callback, void *userdata);
// The client asked to enter/leave fullscreen (must be answered with a
// configure — Rust calls wlr_xdg_toplevel_set_fullscreen either way).
struct oxide_listener *oxide_xdg_add_request_fullscreen(
        struct wlr_xdg_toplevel *toplevel, oxide_callback callback,
        void *userdata);
// The fullscreen state the client currently wants.
bool oxide_xdg_toplevel_requested_fullscreen(struct wlr_xdg_toplevel *toplevel);

// Layout helpers: move a window's scene node; give a window keyboard focus;
// read an output's pixel size. (All touch wlroots struct internals.)
void oxide_scene_tree_set_position(struct wlr_scene_tree *tree, int x, int y);
// Crop a window's scene subtree to width x height; 0,0 disables clipping.
void oxide_scene_tree_set_clip(struct wlr_scene_tree *tree, int width, int height);
void oxide_scene_tree_set_enabled(struct wlr_scene_tree *tree, bool enabled);
// Apply one opacity value to every buffer currently under a toplevel tree.
void oxide_scene_tree_set_opacity(struct wlr_scene_tree *tree, float opacity);
// Move a window's scene tree between layer trees (normal <-> fullscreen).
void oxide_scene_tree_reparent(struct wlr_scene_tree *tree,
        struct wlr_scene_tree *new_parent);
// Paint a window's scene tree above its siblings in the same layer tree.
void oxide_scene_tree_raise_to_top(struct wlr_scene_tree *tree);
// Destroy a window's scene tree (to rebuild it on VT resume).
void oxide_scene_tree_destroy(struct wlr_scene_tree *tree);
void oxide_focus_toplevel(struct wlr_seat *seat,
        struct wlr_xdg_toplevel *toplevel);
// The toplevel's root wlr_surface (for matching a clicked surface to a window).
struct wlr_surface *oxide_xdg_toplevel_surface(struct wlr_xdg_toplevel *toplevel);
void oxide_output_get_size(struct wlr_output *output, int *width, int *height);

// --- layer-shell (bars, panels, wallpaper) ----------------------------------
//
// Mirrors the xdg-shell wiring above: wlroots implements the protocol and a
// scene helper that does anchor/margin math and exclusive-zone bookkeeping;
// we expose that plus lifecycle listeners. Rust owns which tree (z-layer) and
// output each surface lands on.

// The zwlr_layer_shell_v1 global is created directly from Rust via bindgen's
// wlr_layer_shell_v1_create binding (same pattern as wlr_xdg_shell_create).
struct oxide_listener *oxide_layer_shell_add_new_surface(
        struct wlr_layer_shell_v1 *shell, oxide_callback callback, void *userdata);

// NULL if the client didn't request a specific output; Rust must assign one
// before returning from the new_surface handler.
struct wlr_output *oxide_layer_surface_output(struct wlr_layer_surface_v1 *ls);
void oxide_layer_surface_set_output(struct wlr_layer_surface_v1 *ls,
        struct wlr_output *output);
// Requested z-layer: 0=background, 1=bottom, 2=top, 3=overlay
// (zwlr_layer_shell_v1_layer).
uint32_t oxide_layer_surface_layer(struct wlr_layer_surface_v1 *ls);
// False while the surface is mid-unmap (or before its role is fully set up) —
// wlr_layer_surface_v1_configure() asserts on surface->initialized, so callers
// must skip configuring it until this is true again.
bool oxide_layer_surface_initialized(struct wlr_layer_surface_v1 *ls);

// Add the layer surface (and its sub-surfaces — not its popups, see below) to
// the scene, under the tree matching its layer.
struct wlr_scene_layer_surface_v1 *oxide_scene_layer_surface_create(
        struct wlr_scene_tree *tree, struct wlr_layer_surface_v1 *ls);
// Give the layer surface's popups (a bar's menus) scene nodes as they are
// created, and let them be unconstrained against its output. `popup_tree`
// NULL keeps them in the surface's own tree; otherwise they are lifted into
// `popup_tree` and kept at the surface's position, so a menu from a low layer
// still paints over windows. Call once, right after the create above; the
// state is freed with the surface.
void oxide_layer_surface_setup_popups(struct wlr_scene_layer_surface_v1 *scene_ls,
        struct wlr_scene_tree *popup_tree);
// Position/size the surface per its anchors+margins within the output box
// (fx,fy,fw,fh), and shrink the usable box (ux,uy,uw,uh, in/out) by its
// exclusive zone. Also sends the layer_surface.configure event to the client.
void oxide_scene_layer_surface_configure(struct wlr_scene_layer_surface_v1 *scene_ls,
        int fx, int fy, int fw, int fh, int *ux, int *uy, int *uw, int *uh);

// Lifecycle listeners on a layer surface (Rust drives arrange + tiling).
struct oxide_listener *oxide_layer_surface_add_commit(struct wlr_layer_surface_v1 *ls,
        oxide_callback callback, void *userdata);
struct oxide_listener *oxide_layer_surface_add_map(struct wlr_layer_surface_v1 *ls,
        oxide_callback callback, void *userdata);
struct oxide_listener *oxide_layer_surface_add_unmap(struct wlr_layer_surface_v1 *ls,
        oxide_callback callback, void *userdata);
struct oxide_listener *oxide_layer_surface_add_destroy(struct wlr_layer_surface_v1 *ls,
        oxide_callback callback, void *userdata);

// --- xdg-decoration (server-side window decoration negotiation) ------------
//
// The manager global is created directly from Rust via bindgen's
// wlr_xdg_decoration_manager_v1_create binding (same pattern as
// wlr_xdg_shell_create) — no shim wrapper needed for a plain creation call.

struct oxide_listener *oxide_xdg_decoration_manager_add_new_toplevel_decoration(
        struct wlr_xdg_decoration_manager_v1 *manager, oxide_callback callback,
        void *userdata);
// Force server-side mode: the client stops drawing its own title bar/border.
// We draw nothing in its place (bare windows), so this is a one-shot,
// fire-and-forget call — no per-decoration state to track or clean up.
void oxide_xdg_toplevel_decoration_set_server_side(void *decoration);

// --- seat & input ----------------------------------------------------------
// Create the wl_seat global; returns the seat so Rust can wire input/focus.
struct wlr_seat *oxide_seat_create(struct wl_display *display, const char *name);
// Subscribe to the backend's new_input signal (data = wlr_input_device).
struct oxide_listener *oxide_backend_add_new_input(
        struct wlr_backend *backend, oxide_callback callback, void *userdata);
// Wire a new input device: keyboards get an xkb keymap + event forwarding
// (key presses are offered to `key_callback` first), pointers get attached to
// the cursor. Other device types are ignored.
void oxide_handle_new_input(struct wlr_seat *seat, struct wlr_cursor *cursor,
        struct wlr_input_device *device, oxide_key_callback key_callback,
        void *key_userdata);

// Create a cursor over the output layout, route its events through scene
// hit-testing to the seat, and show a default cursor image. Returns the cursor
// so Rust can attach pointer devices to it.
struct wlr_cursor *oxide_cursor_setup(struct wlr_output_layout *layout,
        struct wlr_scene *scene, struct wlr_seat *seat);

// Register a hook called with the root wlr_surface whenever the pointer moves
// keyboard focus (a click, a tap, or hover with focus_follows_mouse), so Rust's
// focus bookkeeping (Workspace.focused) follows it.
// Separate from oxide_cursor_setup: its userdata (the Server) is only
// constructed after the cursor exists.
void oxide_cursor_set_focus_callback(struct wlr_cursor *cursor,
        oxide_callback callback, void *userdata);

// Register a hook called when a touch double-tap is recognized on a
// window's root surface (data = that wlr_surface). Same late-registration
// story as the focus callback above.
void oxide_cursor_set_double_tap_callback(struct wlr_cursor *cursor,
        oxide_callback callback, void *userdata);

// Register the pointer-grab hooks (see the callback typedefs above). Same
// late-registration story as the focus callback: the Server userdata is only
// constructed after the cursor.
void oxide_cursor_set_grab_callbacks(struct wlr_cursor *cursor,
        oxide_grab_button_callback button_callback,
        oxide_grab_motion_callback motion_callback, void *userdata);
// Enable only the named gesture triggers selected by `enabled_mask` and emit
// their stable numeric IDs through one callback. Rust maps IDs to policy.
void oxide_cursor_set_gestures(struct wlr_cursor *cursor,
        struct wlr_output_layout *layout, uint32_t enabled_mask,
        int keyboard_height, struct wl_event_loop *event_loop,
        oxide_gesture_callback callback, void *userdata);
// Hand the shim the zwp_pointer_gestures_v1 global so touchpad swipes and
// pinches that no config binding claims can be forwarded to the focused client
// (a browser's pinch-to-zoom, say). Forwarding is explicit in wlroots — there
// is no automatic path — so without this nothing reaches clients at all.
// Passing NULL simply disables forwarding.
void oxide_cursor_set_pointer_gestures(struct wlr_cursor *cursor,
        struct wlr_pointer_gestures_v1 *gestures);
void oxide_cursor_set_keyboard_visible(struct wlr_cursor *cursor, bool visible);
void oxide_cursor_set_keyboard_height(struct wlr_cursor *cursor, int height);
// Move the cursor to layout coordinates (x, y) and update pointer focus as a
// motion would. Moving the cursor is how focus moves to another output.
void oxide_cursor_warp(struct wlr_cursor *cursor, double x, double y);
// Re-hit-test after the layout changed under a resting cursor (windows opened,
// closed, moved, a workspace switched): pointer focus and the cursor image
// follow what is under it now, keyboard focus stays put. Calls back into
// neither the grab nor the focus hook.
void oxide_cursor_rebase(struct wlr_cursor *cursor);
// Focus follows mouse: when on, the window the pointer enters gets keyboard
// focus as if clicked. Warps, held buttons and grabs never move focus.
void oxide_cursor_set_focus_follows_mouse(struct wlr_cursor *cursor, bool on);
// Disable compositor gestures and cancel active touch sequences while locked;
// restore the configured gesture mask when unlocked.
void oxide_cursor_set_locked(struct wlr_cursor *cursor, bool locked);

// --- ext-session-lock-v1 ---------------------------------------------------
struct wlr_session_lock_manager_v1 *oxide_session_lock_manager_create(
        struct wl_display *display);
struct oxide_listener *oxide_session_lock_manager_add_new_lock(
        struct wlr_session_lock_manager_v1 *manager,
        oxide_callback callback, void *userdata);
struct oxide_listener *oxide_session_lock_add_new_surface(
        struct wlr_session_lock_v1 *lock,
        oxide_callback callback, void *userdata);
struct oxide_listener *oxide_session_lock_add_unlock(
        struct wlr_session_lock_v1 *lock,
        oxide_callback callback, void *userdata);
struct oxide_listener *oxide_session_lock_add_destroy(
        struct wlr_session_lock_v1 *lock,
        oxide_callback callback, void *userdata);
void oxide_session_lock_send_locked(struct wlr_session_lock_v1 *lock);
void oxide_session_lock_reject(struct wlr_session_lock_v1 *lock);
struct wlr_output *oxide_session_lock_surface_output(
        struct wlr_session_lock_surface_v1 *surface);
struct wlr_scene_tree *oxide_scene_session_lock_surface_create(
        struct wlr_scene_tree *parent,
        struct wlr_session_lock_surface_v1 *surface);
void oxide_session_lock_surface_configure(
        struct wlr_session_lock_surface_v1 *surface,
        uint32_t width, uint32_t height);
void oxide_focus_session_lock_surface(struct wlr_seat *seat,
        struct wlr_session_lock_surface_v1 *surface);
void oxide_seat_clear_keyboard_focus(struct wlr_seat *seat);
struct oxide_listener *oxide_session_lock_surface_add_map(
        struct wlr_session_lock_surface_v1 *surface,
        oxide_callback callback, void *userdata);
struct oxide_listener *oxide_session_lock_surface_add_destroy(
        struct wlr_session_lock_surface_v1 *surface,
        oxide_callback callback, void *userdata);

// --- wlr-output-power-management-unstable-v1 --------------------------------
//
// wlroots implements the whole wire protocol (get_output_power, set_mode,
// the mode/failed events it echoes back) itself; we only react to its
// `set_mode` signal and actually flip the output via oxide_output_set_powered
// above. The manager global is created directly from Rust via bindgen's
// wlr_output_power_manager_v1_create binding (same pattern as
// wlr_layer_shell_v1_create) — no shim wrapper needed for a plain creation
// call.

struct oxide_listener *oxide_output_power_manager_add_set_mode(
        struct wlr_output_power_manager_v1 *manager,
        oxide_callback callback, void *userdata);
// Accessors for the set_mode event (`data` in the callback above).
struct wlr_output *oxide_output_power_set_mode_event_output(
        struct wlr_output_power_v1_set_mode_event *event);
// True for ZWLR_OUTPUT_POWER_V1_MODE_ON, false for ...MODE_OFF.
bool oxide_output_power_set_mode_event_is_on(
        struct wlr_output_power_v1_set_mode_event *event);

// --- rounded-corner GLES2 masking --------------------------------------------
//
// wlroots' scene/render-pass API has no corner-radius primitive; this compiles
// and owns a compositor-side GLES2 program used to mask a window's texture
// into a compositor-owned buffer (see shim/gles2_corner.c and
// src/toplevel.rs's handle_commit). Compiled once at startup; the opaque
// handle is threaded through as `void *` the same way other wlroots handles
// Rust never looks inside are (e.g. session-lock objects).

// NULL on failure (shader compile/link error) — caller should treat that as
// "corner-radius masking unavailable" rather than crash. Lives for the
// process's lifetime, same as the renderer/allocator it's built from — 0xin
// deliberately skips tearing down top-level wlroots globals on shutdown
// (see main.rs), so there is no paired destroy function.
void *oxide_gles2_corner_program_create(struct wlr_renderer *renderer);

// Masks the `wlr_scene_buffer`s under `scene_tree` that belong to the
// toplevel itself (its root surface and its subsurfaces — not its popups,
// which share the tree) against one shared rounded-rect test, sized from
// `xdg_toplevel`'s own geometry (its committed surface size as a fallback).
// Each masked buffer gets its own swapchain, tracked by surface identity in
// `*pool_inout` (an opaque `void*` — NULL initially; the caller owns
// destroying it with `oxide_corner_mask_pool_destroy` below when the window
// itself is destroyed).
//
// Safe and cheap to call often: buffers clear of every corner are skipped,
// and so are buffers still showing an up-to-date mask — call it on the root
// surface's commit, on every subsurface's own commit (a desynchronized
// subsurface commits independently of the root), and whenever the window is
// shown again. A no-op while `scene_tree` is disabled.
//
// Returns false (no-op) on any failure — masking is best-effort, never
// fatal.
bool oxide_toplevel_apply_corner_radius(struct wlr_renderer *renderer,
        struct wlr_allocator *allocator, void *corner_program,
        struct wlr_scene_tree *scene_tree, struct wlr_xdg_toplevel *xdg_toplevel,
        int radius, void **pool_inout);
// A toplevel is about to lose one subsurface: free that surface's mask
// swapchain immediately (a no-op if it was never masked or `pool_ptr` is
// NULL) rather than wait for the next full sweep to notice it's gone.
void oxide_corner_mask_pool_forget(void *pool_ptr, struct wlr_surface *surface);
// Free a per-toplevel mask pool (a no-op if NULL — the window was never
// masked). Call on window destroy.
void oxide_corner_mask_pool_destroy(void *pool_ptr);

// Window border (shim/border.c): a `width`-pixel frame in color r,g,b just
// outside `xdg_toplevel`'s window box, its corners rounded by `radius` to
// follow the window's own (pass 0 when the window's corners aren't masked).
// Hidden when `width` is 0 or the window is unmapped. Built lazily in
// `*border_inout` (an opaque `void*`, NULL initially; free it with
// oxide_border_destroy on window destroy) and cheap to call again when
// nothing changed. Call whenever the window commits, is shown, or changes
// focus.
void oxide_toplevel_update_border(struct wlr_scene_tree *scene_tree,
        struct wlr_xdg_toplevel *xdg_toplevel, int width, int radius,
        float r, float g, float b, void **border_inout);
// Free a window's border and its scene nodes (a no-op if NULL).
void oxide_border_destroy(void *border_ptr);

#endif // OXIN_SHIM_H
