// vptr — a wlr-virtual-pointer client for scripted headless checks (see
// notes/running-and-verifying.md). wlrctl moves the pointer but cannot hold a
// button; this can press, drag and release in one run.
//
//   vptr m DX DY    relative motion
//   vptr p | r      press | release the left button
//   vptr P | R      press | release the right button
//   vptr s MS       sleep MS milliseconds
//
// Steps run in order, one frame each: `vptr p s 150 m 100 0 s 80 r`. Keep a
// press and its release in one run — when vptr exits its device goes away and
// wlroots releases any button still held.
//
// Not part of the build. Inside `nix develop`, into a temporary directory:
//   X=$(nix build --no-link --print-out-paths nixpkgs#wlr-protocols)/share/wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml
//   D=$(mktemp -d)
//   wayland-scanner client-header "$X" "$D/vp.h"
//   wayland-scanner private-code "$X" "$D/vp.c"
//   cc -I"$D" -o "$D/vptr" tools/vptr.c "$D/vp.c" $(pkg-config --cflags --libs wayland-client)

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>

#include "vp.h"

#define BTN_LEFT 0x110
#define BTN_RIGHT 0x111

static struct zwlr_virtual_pointer_manager_v1 *manager;

static void handle_global(void *data, struct wl_registry *registry,
        uint32_t name, const char *interface, uint32_t version) {
    (void)data;
    (void)version;
    if (strcmp(interface, zwlr_virtual_pointer_manager_v1_interface.name) == 0) {
        manager = wl_registry_bind(registry, name,
                &zwlr_virtual_pointer_manager_v1_interface, 1);
    }
}

static void handle_global_remove(void *data, struct wl_registry *registry,
        uint32_t name) {
    (void)data;
    (void)registry;
    (void)name;
}

static const struct wl_registry_listener registry_listener = {
    .global = handle_global,
    .global_remove = handle_global_remove,
};

static uint32_t now_msec(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint32_t)(t.tv_sec * 1000 + t.tv_nsec / 1000000);
}

int main(int argc, char **argv) {
    struct wl_display *display = wl_display_connect(NULL);
    if (display == NULL) {
        fprintf(stderr, "vptr: cannot connect to the Wayland display\n");
        return 1;
    }
    struct wl_registry *registry = wl_display_get_registry(display);
    wl_registry_add_listener(registry, &registry_listener, NULL);
    wl_display_roundtrip(display);
    if (manager == NULL) {
        fprintf(stderr, "vptr: compositor has no zwlr_virtual_pointer_manager_v1\n");
        return 1;
    }
    struct zwlr_virtual_pointer_v1 *pointer =
            zwlr_virtual_pointer_manager_v1_create_virtual_pointer(manager, NULL);

    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "m") == 0 && i + 2 < argc) {
            double dx = atof(argv[i + 1]), dy = atof(argv[i + 2]);
            i += 2;
            zwlr_virtual_pointer_v1_motion(pointer, now_msec(),
                    wl_fixed_from_double(dx), wl_fixed_from_double(dy));
        } else if (strlen(argv[i]) == 1 && strchr("prPR", argv[i][0]) != NULL) {
            char step = argv[i][0];
            zwlr_virtual_pointer_v1_button(pointer, now_msec(),
                    step == 'p' || step == 'r' ? BTN_LEFT : BTN_RIGHT,
                    step == 'p' || step == 'P' ? WL_POINTER_BUTTON_STATE_PRESSED
                                               : WL_POINTER_BUTTON_STATE_RELEASED);
        } else if (strcmp(argv[i], "s") == 0 && i + 1 < argc) {
            usleep((useconds_t)atoi(argv[++i]) * 1000);
            continue;
        } else {
            fprintf(stderr, "vptr: unknown step '%s'\n", argv[i]);
            return 2;
        }
        zwlr_virtual_pointer_v1_frame(pointer);
        wl_display_roundtrip(display);
    }

    zwlr_virtual_pointer_v1_destroy(pointer);
    wl_display_roundtrip(display);
    wl_display_disconnect(display);
    return 0;
}
