// grabkeys — a window that asks for every key (keyboard-shortcuts-inhibit-v1),
// as a remote-desktop viewer does, for the scripted headless checks
// (tests/headless). It prints "active" or "inactive" whenever the compositor
// grants or withdraws that, and exits after SECONDS. With `fullscreen` it
// also asks for fullscreen before its first commit.
//
//   grabkeys SECONDS [fullscreen]
//
// Not part of the build; tests/headless/run.sh builds it (wayland-scanner
// headers for xdg-shell and keyboard-shortcuts-inhibit-unstable-v1, as
// "xdg-shell.h" and "inhibit.h").

#define _GNU_SOURCE
#include <poll.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>

#include "inhibit.h"
#include "xdg-shell.h"

static struct wl_compositor *compositor;
static struct wl_shm *shm;
static struct xdg_wm_base *wm_base;
static struct wl_seat *seat;
static struct zwp_keyboard_shortcuts_inhibit_manager_v1 *inhibit_manager;
static struct wl_surface *surface;
static int width = 200, height = 200;
static bool closed;

static void handle_global(void *data, struct wl_registry *registry,
        uint32_t name, const char *interface, uint32_t version) {
    (void)data;
    (void)version;
    if (strcmp(interface, wl_compositor_interface.name) == 0) {
        compositor = wl_registry_bind(registry, name, &wl_compositor_interface, 4);
    } else if (strcmp(interface, wl_shm_interface.name) == 0) {
        shm = wl_registry_bind(registry, name, &wl_shm_interface, 1);
    } else if (strcmp(interface, xdg_wm_base_interface.name) == 0) {
        wm_base = wl_registry_bind(registry, name, &xdg_wm_base_interface, 1);
    } else if (strcmp(interface, wl_seat_interface.name) == 0 && seat == NULL) {
        seat = wl_registry_bind(registry, name, &wl_seat_interface, 1);
    } else if (strcmp(interface,
            zwp_keyboard_shortcuts_inhibit_manager_v1_interface.name) == 0) {
        inhibit_manager = wl_registry_bind(registry, name,
                &zwp_keyboard_shortcuts_inhibit_manager_v1_interface, 1);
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

static void handle_ping(void *data, struct xdg_wm_base *base, uint32_t serial) {
    (void)data;
    xdg_wm_base_pong(base, serial);
}

static const struct xdg_wm_base_listener wm_base_listener = {
    .ping = handle_ping,
};

// A plain dark grey frame of the configured size.
static void draw(void) {
    int stride = width * 4, size = stride * height;
    int fd = memfd_create("grabkeys", MFD_CLOEXEC);
    if (fd < 0 || ftruncate(fd, size) < 0) {
        fprintf(stderr, "grabkeys: cannot make a buffer\n");
        exit(1);
    }
    uint32_t *pixels = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    for (int i = 0; i < width * height; i++) {
        pixels[i] = 0xff303030;
    }
    munmap(pixels, size);
    struct wl_shm_pool *pool = wl_shm_create_pool(shm, fd, size);
    struct wl_buffer *buffer = wl_shm_pool_create_buffer(pool, 0, width, height,
            stride, WL_SHM_FORMAT_XRGB8888);
    wl_shm_pool_destroy(pool);
    close(fd);
    wl_surface_attach(surface, buffer, 0, 0);
    wl_surface_damage_buffer(surface, 0, 0, width, height);
    wl_surface_commit(surface);
}

static void handle_surface_configure(void *data, struct xdg_surface *xdg_surface,
        uint32_t serial) {
    (void)data;
    xdg_surface_ack_configure(xdg_surface, serial);
    draw();
}

static const struct xdg_surface_listener xdg_surface_listener = {
    .configure = handle_surface_configure,
};

static void handle_toplevel_configure(void *data, struct xdg_toplevel *toplevel,
        int32_t w, int32_t h, struct wl_array *states) {
    (void)data;
    (void)toplevel;
    (void)states;
    if (w > 0 && h > 0) {
        width = w;
        height = h;
    }
}

static void handle_toplevel_close(void *data, struct xdg_toplevel *toplevel) {
    (void)data;
    (void)toplevel;
    closed = true;
}

static const struct xdg_toplevel_listener toplevel_listener = {
    .configure = handle_toplevel_configure,
    .close = handle_toplevel_close,
};

static void handle_active(void *data,
        struct zwp_keyboard_shortcuts_inhibitor_v1 *inhibitor) {
    (void)data;
    (void)inhibitor;
    printf("active\n");
    fflush(stdout);
}

static void handle_inactive(void *data,
        struct zwp_keyboard_shortcuts_inhibitor_v1 *inhibitor) {
    (void)data;
    (void)inhibitor;
    printf("inactive\n");
    fflush(stdout);
}

static const struct zwp_keyboard_shortcuts_inhibitor_v1_listener inhibitor_listener = {
    .active = handle_active,
    .inactive = handle_inactive,
};

static long now_msec(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000 + t.tv_nsec / 1000000;
}

int main(int argc, char **argv) {
    long seconds = argc > 1 ? atol(argv[1]) : 10;
    bool fullscreen = argc > 2 && strcmp(argv[2], "fullscreen") == 0;
    struct wl_display *display = wl_display_connect(NULL);
    if (display == NULL) {
        fprintf(stderr, "grabkeys: cannot connect to the Wayland display\n");
        return 1;
    }
    struct wl_registry *registry = wl_display_get_registry(display);
    wl_registry_add_listener(registry, &registry_listener, NULL);
    wl_display_roundtrip(display);
    if (compositor == NULL || shm == NULL || wm_base == NULL || seat == NULL ||
            inhibit_manager == NULL) {
        fprintf(stderr, "grabkeys: a global is missing (no shortcuts inhibit?)\n");
        return 1;
    }
    xdg_wm_base_add_listener(wm_base, &wm_base_listener, NULL);

    surface = wl_compositor_create_surface(compositor);
    struct xdg_surface *xdg_surface = xdg_wm_base_get_xdg_surface(wm_base, surface);
    xdg_surface_add_listener(xdg_surface, &xdg_surface_listener, NULL);
    struct xdg_toplevel *toplevel = xdg_surface_get_toplevel(xdg_surface);
    xdg_toplevel_add_listener(toplevel, &toplevel_listener, NULL);
    xdg_toplevel_set_app_id(toplevel, "grabkeys");
    if (fullscreen) {
        xdg_toplevel_set_fullscreen(toplevel, NULL);
    }
    wl_surface_commit(surface);

    struct zwp_keyboard_shortcuts_inhibitor_v1 *inhibitor =
            zwp_keyboard_shortcuts_inhibit_manager_v1_inhibit_shortcuts(
                    inhibit_manager, surface, seat);
    zwp_keyboard_shortcuts_inhibitor_v1_add_listener(inhibitor,
            &inhibitor_listener, NULL);

    long end = now_msec() + seconds * 1000;
    while (!closed && now_msec() < end) {
        while (wl_display_prepare_read(display) != 0) {
            wl_display_dispatch_pending(display);
        }
        wl_display_flush(display);
        struct pollfd p = {.fd = wl_display_get_fd(display), .events = POLLIN};
        if (poll(&p, 1, (int)(end - now_msec())) > 0) {
            if (wl_display_read_events(display) < 0) {
                break;
            }
        } else {
            wl_display_cancel_read(display);
        }
        wl_display_dispatch_pending(display);
    }
    wl_display_disconnect(display);
    return 0;
}
