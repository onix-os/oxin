#ifndef OXIN_SHIM_H
#define OXIN_SHIM_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// Opaque to Rust; full definitions live in the wlroots headers / shim .c.
struct wl_display;
struct wl_event_loop;
struct wlr_backend;
struct wlr_scene;
struct wlr_seat;
struct wlr_input_device;
struct wlr_cursor;
struct wlr_pointer_gestures_v1;
struct wlr_output_layout;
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

// A one-shot timer for the C files (the touch code); Rust has its own
// (src/wl.rs). The callback gets the timer, to remove once done.
void *oxide_event_loop_add_timer(struct wl_event_loop *loop, int delay_ms,
        oxide_callback callback, void *userdata);
void oxide_event_source_remove(void *source);
// Publish virtual-keyboard-unstable-v1 and attach each client-created virtual
// keyboard to `seat`. Its keys are offered to `key_callback` like hardware
// ones, flagged `is_virtual`; Rust decides whether they may trigger binds.
void oxide_virtual_keyboard_setup(struct wl_display *display,
        struct wlr_seat *seat, oxide_key_callback key_callback,
        void *key_userdata);

// Unsubscribe and free a listener returned by one of the add helpers.
void oxide_listener_remove(struct oxide_listener *listener);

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

#endif // OXIN_SHIM_H
