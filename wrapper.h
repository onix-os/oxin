// Bindgen entry point: everything #included here becomes Rust declarations.
//
// wlroots gates its real API behind WLR_USE_UNSTABLE — without this define the
// headers expand to `#error`.
#define WLR_USE_UNSTABLE

#include <wayland-server-core.h>     // wl_display_*, wl_event_loop
#include <signal.h>                  // signal masks for spawned clients
#include <sys/inotify.h>             // config live reload (src/config_watch.rs)
#include <unistd.h>                  // read
#include <xkbcommon/xkbcommon.h>     // xkb_keysym_from_name
#include <wlr/backend/session.h>     // wlr_session (VT switching)
#include <wlr/backend.h>             // wlr_backend_autocreate/start/destroy
#include <wlr/backend/headless.h>    // headless outputs (`0xinctl headless-output`)
#include <wlr/backend/multi.h>       // finding the headless backend among others
#include <wlr/render/allocator.h>    // wlr_allocator_autocreate
#include <wlr/render/wlr_renderer.h> // wlr_renderer_autocreate, init_wl_display
#include <wlr/types/wlr_compositor.h>     // wlr_compositor_create
#include <wlr/types/wlr_subcompositor.h>  // wlr_subcompositor_create
#include <wlr/types/wlr_data_device.h>    // wlr_data_device_manager_create
#include <wlr/types/wlr_primary_selection_v1.h> // wlr_primary_selection_v1_device_manager_create
#include <wlr/types/wlr_primary_selection.h> // wlr_seat_set_primary_selection
#include <wlr/types/wlr_cursor.h>         // wlr_cursor (opaque to Rust)
#include <wlr/types/wlr_input_device.h>   // wlr_input_device (opaque to Rust)
#include <wlr/types/wlr_output.h>         // wlr_output, wlr_output_init_render
#include <wlr/types/wlr_output_layout.h>  // wlr_output_layout_create/add_auto
#include <wlr/types/wlr_scene.h>          // wlr_scene_*
#include <wlr/types/wlr_seat.h>           // wlr_seat (opaque to Rust)
#include <wlr/types/wlr_xdg_shell.h>      // wlr_xdg_shell_create, wlr_xdg_toplevel
#include <wlr/types/wlr_layer_shell_v1.h> // wlr_layer_shell_v1_create, wlr_layer_surface_v1
#include <wlr/types/wlr_output_power_management_v1.h> // wlr_output_power_manager_v1_create
#include <wlr/types/wlr_xdg_decoration_v1.h> // wlr_xdg_decoration_manager_v1_create
#include <wlr/types/wlr_screencopy_v1.h>   // wlr_screencopy_manager_v1_create
#include <wlr/types/wlr_xdg_output_v1.h>   // wlr_xdg_output_manager_v1_create
#include <wlr/types/wlr_viewporter.h>      // wlr_viewporter_create
#include <wlr/types/wlr_fractional_scale_v1.h> // wlr_fractional_scale_manager_v1_create
#include <wlr/types/wlr_pointer_gestures_v1.h> // wlr_pointer_gestures_v1_create
#include <wlr/types/wlr_keyboard.h>       // wlr_keyboard (keycodes, modifiers)
#include <wlr/types/wlr_pointer.h>        // pointer events (motion, button, axis, gestures)
#include <wlr/types/wlr_touch.h>          // touch events
#include <wlr/types/wlr_xcursor_manager.h> // the cursor's own images
#include <wlr/types/wlr_cursor_shape_v1.h> // cursor-shape-v1: a client names a shape we draw
#include <wlr/types/wlr_virtual_keyboard_v1.h> // on-screen keyboards, remote desktops
#include <wlr/types/wlr_session_lock_v1.h> // ext-session-lock-v1
#include <wlr/types/wlr_security_context_v1.h> // which clients are sandboxed (src/sandbox.rs)
#include <wlr/types/wlr_text_input_v3.h>  // text-input-v3 (on-screen keyboard)
#include <wlr/types/wlr_keyboard_shortcuts_inhibit_v1.h> // all keys to a remote desktop
// For programs that drive the session from outside (src/remote_access.rs).
#include <wlr/types/wlr_virtual_pointer_v1.h>
#include <wlr/types/wlr_data_control_v1.h>
#include <wlr/types/wlr_ext_data_control_v1.h>
#include <wlr/types/wlr_ext_image_capture_source_v1.h>
#include <wlr/types/wlr_ext_foreign_toplevel_list_v1.h>
#include <wlr/types/wlr_ext_image_copy_capture_v1.h>
#include <wlr/util/log.h>            // wlr_log_*
// 0xin's own renderer (src/render): the output frame, damage ring, textures.
#include <wlr/render/gles2.h>        // wlr_gles2_texture_get_attribs, wlr_renderer_is_gles2
#include <wlr/render/pass.h>         // wlr_renderer_begin_buffer_pass, wlr_render_pass_submit
#include <wlr/render/swapchain.h>    // wlr_swapchain_acquire
#include <wlr/render/wlr_texture.h>  // wlr_texture_destroy
#include <wlr/types/wlr_buffer.h>    // wlr_client_buffer_get, wlr_buffer_unlock
#include <wlr/interfaces/wlr_buffer.h> // wlr_buffer_impl: pixels drawn on the CPU
#include <wlr/types/wlr_damage_ring.h> // wlr_damage_ring_rotate_buffer
#include <wlr/version.h>             // WLR_VERSION_STR
#include <wlr/xwayland.h>            // X11 apps (src/xwayland.rs)
#include <wlr/backend/libinput.h>    // touchpad settings (src/libinput.rs)
