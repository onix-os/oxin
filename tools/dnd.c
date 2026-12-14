// dnd — a window that takes part in drag-and-drop (wl_data_device), for the
// scripted headless checks (tests/headless). Pressing the left button in it
// starts a drag of the text NAME, with a 40x40 red icon under the pointer.
// A drag over it is accepted, and a drop prints "dropped TEXT" once the text
// has arrived. It prints what else happens too, one line each: "enter" and
// "leave" (a drag over it), "cancelled" and "finished" (its own drag ended
// without or with a drop), "key CODE" (a key pressed while it has the
// keyboard, by its code in the keymap of the keyboard that sent it).
// It exits after SECONDS.
//
//   dnd NAME SECONDS [bogus]
//
// With `bogus` it also asks to start a drag as soon as the pointer enters,
// from no press at all, which the compositor must refuse ("cancelled").
//
// Not part of the build; tests/headless/run.sh builds it (wayland-scanner
// headers for xdg-shell, as "xdg-shell.h").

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

#include "xdg-shell.h"

#define BTN_LEFT 0x110
#define MIME "text/plain"

static const char *name;
static bool bogus;
static struct wl_compositor *compositor;
static struct wl_shm *shm;
static struct xdg_wm_base *wm_base;
static struct wl_seat *seat;
static struct wl_data_device_manager *dnd_manager;
static struct wl_data_device *data_device;
static struct wl_surface *surface;
static int width = 200, height = 200;
static bool closed;

// The drop being read: the offer, and the pipe its text comes through.
static struct wl_data_offer *offer;
static int drop_fd = -1;
static char dropped[256];
static size_t dropped_len;

static void say(const char *what) {
    printf("%s\n", what);
    fflush(stdout);
}

// A buffer of `w` x `h` pixels, all `pixel`.
static struct wl_buffer *make_buffer(int w, int h, uint32_t pixel, uint32_t format) {
    int stride = w * 4, size = stride * h;
    int fd = memfd_create("dnd", MFD_CLOEXEC);
    if (fd < 0 || ftruncate(fd, size) < 0) {
        fprintf(stderr, "dnd: cannot make a buffer\n");
        exit(1);
    }
    uint32_t *pixels = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    for (int i = 0; i < w * h; i++) {
        pixels[i] = pixel;
    }
    munmap(pixels, size);
    struct wl_shm_pool *pool = wl_shm_create_pool(shm, fd, size);
    struct wl_buffer *buffer = wl_shm_pool_create_buffer(pool, 0, w, h, stride, format);
    wl_shm_pool_destroy(pool);
    close(fd);
    return buffer;
}

// The data source: what a drag from here offers.
static void source_target(void *data, struct wl_data_source *source, const char *mime) {
    (void)data;
    (void)source;
    (void)mime;
}

static void source_send(void *data, struct wl_data_source *source, const char *mime,
        int32_t fd) {
    (void)data;
    (void)source;
    (void)mime;
    if (write(fd, name, strlen(name)) < 0) {
        perror("dnd: send");
    }
    close(fd);
}

static void source_cancelled(void *data, struct wl_data_source *source) {
    (void)data;
    say("cancelled");
    wl_data_source_destroy(source);
}

static void source_drop_performed(void *data, struct wl_data_source *source) {
    (void)data;
    (void)source;
}

static void source_finished(void *data, struct wl_data_source *source) {
    (void)data;
    say("finished");
    wl_data_source_destroy(source);
}

static void source_action(void *data, struct wl_data_source *source, uint32_t action) {
    (void)data;
    (void)source;
    (void)action;
}

static const struct wl_data_source_listener source_listener = {
    .target = source_target,
    .send = source_send,
    .cancelled = source_cancelled,
    .dnd_drop_performed = source_drop_performed,
    .dnd_finished = source_finished,
    .action = source_action,
};

// Start a drag of NAME from a press (or not, with `bogus`) with `serial`.
static void start_drag(uint32_t serial) {
    struct wl_data_source *source = wl_data_device_manager_create_data_source(dnd_manager);
    wl_data_source_add_listener(source, &source_listener, NULL);
    wl_data_source_offer(source, MIME);
    wl_data_source_set_actions(source, WL_DATA_DEVICE_MANAGER_DND_ACTION_COPY);
    struct wl_surface *icon = wl_compositor_create_surface(compositor);
    wl_data_device_start_drag(data_device, source, surface, icon, serial);
    wl_surface_attach(icon, make_buffer(40, 40, 0xffff0000, WL_SHM_FORMAT_ARGB8888), 0, 0);
    wl_surface_damage_buffer(icon, 0, 0, 40, 40);
    wl_surface_commit(icon);
}

// The pointer: a left press starts a drag.
static void pointer_enter(void *data, struct wl_pointer *pointer, uint32_t serial,
        struct wl_surface *s, wl_fixed_t x, wl_fixed_t y) {
    (void)data;
    (void)pointer;
    (void)s;
    (void)x;
    (void)y;
    if (bogus) {
        bogus = false;
        start_drag(serial);
    }
}

static void pointer_leave(void *data, struct wl_pointer *pointer, uint32_t serial,
        struct wl_surface *s) {
    (void)data;
    (void)pointer;
    (void)serial;
    (void)s;
}

static void pointer_motion(void *data, struct wl_pointer *pointer, uint32_t time,
        wl_fixed_t x, wl_fixed_t y) {
    (void)data;
    (void)pointer;
    (void)time;
    (void)x;
    (void)y;
}

static void pointer_button(void *data, struct wl_pointer *pointer, uint32_t serial,
        uint32_t time, uint32_t button, uint32_t state) {
    (void)data;
    (void)pointer;
    (void)time;
    if (button == BTN_LEFT && state == WL_POINTER_BUTTON_STATE_PRESSED) {
        start_drag(serial);
    }
}

static void pointer_axis(void *data, struct wl_pointer *pointer, uint32_t time,
        uint32_t axis, wl_fixed_t value) {
    (void)data;
    (void)pointer;
    (void)time;
    (void)axis;
    (void)value;
}

static const struct wl_pointer_listener pointer_listener = {
    .enter = pointer_enter,
    .leave = pointer_leave,
    .motion = pointer_motion,
    .button = pointer_button,
    .axis = pointer_axis,
};

// The keyboard: say when a key is pressed here.
static void keyboard_keymap(void *data, struct wl_keyboard *keyboard, uint32_t format,
        int32_t fd, uint32_t size) {
    (void)data;
    (void)keyboard;
    (void)format;
    (void)size;
    close(fd);
}

static void keyboard_enter(void *data, struct wl_keyboard *keyboard, uint32_t serial,
        struct wl_surface *s, struct wl_array *keys) {
    (void)data;
    (void)keyboard;
    (void)serial;
    (void)s;
    (void)keys;
}

static void keyboard_leave(void *data, struct wl_keyboard *keyboard, uint32_t serial,
        struct wl_surface *s) {
    (void)data;
    (void)keyboard;
    (void)serial;
    (void)s;
}

static void keyboard_key(void *data, struct wl_keyboard *keyboard, uint32_t serial,
        uint32_t time, uint32_t key, uint32_t state) {
    (void)data;
    (void)keyboard;
    (void)serial;
    (void)time;
    (void)key;
    if (state == WL_KEYBOARD_KEY_STATE_PRESSED) {
        printf("key %u\n", key);
        fflush(stdout);
    }
}

static void keyboard_modifiers(void *data, struct wl_keyboard *keyboard, uint32_t serial,
        uint32_t depressed, uint32_t latched, uint32_t locked, uint32_t group) {
    (void)data;
    (void)keyboard;
    (void)serial;
    (void)depressed;
    (void)latched;
    (void)locked;
    (void)group;
}

static const struct wl_keyboard_listener keyboard_listener = {
    .keymap = keyboard_keymap,
    .enter = keyboard_enter,
    .leave = keyboard_leave,
    .key = keyboard_key,
    .modifiers = keyboard_modifiers,
};

// The data device: drags coming over this window.
static void device_data_offer(void *data, struct wl_data_device *device,
        struct wl_data_offer *new_offer) {
    (void)data;
    (void)device;
    (void)new_offer;
}

static void device_enter(void *data, struct wl_data_device *device, uint32_t serial,
        struct wl_surface *s, wl_fixed_t x, wl_fixed_t y, struct wl_data_offer *o) {
    (void)data;
    (void)device;
    (void)s;
    (void)x;
    (void)y;
    say("enter");
    offer = o;
    if (offer != NULL) {
        wl_data_offer_accept(offer, serial, MIME);
        wl_data_offer_set_actions(offer, WL_DATA_DEVICE_MANAGER_DND_ACTION_COPY,
                WL_DATA_DEVICE_MANAGER_DND_ACTION_COPY);
    }
}

static void device_leave(void *data, struct wl_data_device *device) {
    (void)data;
    (void)device;
    say("leave");
    if (offer != NULL && drop_fd < 0) {
        wl_data_offer_destroy(offer);
    }
    if (drop_fd < 0) {
        offer = NULL;
    }
}

static void device_motion(void *data, struct wl_data_device *device, uint32_t time,
        wl_fixed_t x, wl_fixed_t y) {
    (void)data;
    (void)device;
    (void)time;
    (void)x;
    (void)y;
}

// Dropped here: ask for the text, read in the main loop (the source may be
// this very window, which has to answer first).
static void device_drop(void *data, struct wl_data_device *device) {
    (void)data;
    (void)device;
    if (offer == NULL) {
        return;
    }
    int fds[2];
    if (pipe(fds) < 0) {
        perror("dnd: pipe");
        return;
    }
    wl_data_offer_receive(offer, MIME, fds[1]);
    close(fds[1]);
    drop_fd = fds[0];
    dropped_len = 0;
}

static void device_selection(void *data, struct wl_data_device *device,
        struct wl_data_offer *o) {
    (void)data;
    (void)device;
    if (o != NULL) {
        wl_data_offer_destroy(o);
    }
}

static const struct wl_data_device_listener device_listener = {
    .data_offer = device_data_offer,
    .enter = device_enter,
    .leave = device_leave,
    .motion = device_motion,
    .drop = device_drop,
    .selection = device_selection,
};

// The dropped text has come, all of it.
static void read_drop(void) {
    ssize_t n = read(drop_fd, dropped + dropped_len, sizeof(dropped) - 1 - dropped_len);
    if (n > 0) {
        dropped_len += (size_t)n;
        return;
    }
    close(drop_fd);
    drop_fd = -1;
    dropped[dropped_len] = '\0';
    printf("dropped %s\n", dropped);
    fflush(stdout);
    wl_data_offer_finish(offer);
    wl_data_offer_destroy(offer);
    offer = NULL;
}

static void handle_global(void *data, struct wl_registry *registry,
        uint32_t id, const char *interface, uint32_t version) {
    (void)data;
    (void)version;
    if (strcmp(interface, wl_compositor_interface.name) == 0) {
        compositor = wl_registry_bind(registry, id, &wl_compositor_interface, 4);
    } else if (strcmp(interface, wl_shm_interface.name) == 0) {
        shm = wl_registry_bind(registry, id, &wl_shm_interface, 1);
    } else if (strcmp(interface, xdg_wm_base_interface.name) == 0) {
        wm_base = wl_registry_bind(registry, id, &xdg_wm_base_interface, 1);
    } else if (strcmp(interface, wl_seat_interface.name) == 0 && seat == NULL) {
        seat = wl_registry_bind(registry, id, &wl_seat_interface, 1);
    } else if (strcmp(interface, wl_data_device_manager_interface.name) == 0) {
        dnd_manager = wl_registry_bind(registry, id, &wl_data_device_manager_interface, 3);
    }
}

static void handle_global_remove(void *data, struct wl_registry *registry, uint32_t id) {
    (void)data;
    (void)registry;
    (void)id;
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

// A plain mid grey frame of the configured size.
static void draw(void) {
    wl_surface_attach(surface, make_buffer(width, height, 0xff808080, WL_SHM_FORMAT_XRGB8888),
            0, 0);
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

static long now_msec(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000 + t.tv_nsec / 1000000;
}

int main(int argc, char **argv) {
    name = argc > 1 ? argv[1] : "dnd";
    long seconds = argc > 2 ? atol(argv[2]) : 10;
    bogus = argc > 3 && strcmp(argv[3], "bogus") == 0;
    struct wl_display *display = wl_display_connect(NULL);
    if (display == NULL) {
        fprintf(stderr, "dnd: cannot connect to the Wayland display\n");
        return 1;
    }
    struct wl_registry *registry = wl_display_get_registry(display);
    wl_registry_add_listener(registry, &registry_listener, NULL);
    wl_display_roundtrip(display);
    if (compositor == NULL || shm == NULL || wm_base == NULL || seat == NULL ||
            dnd_manager == NULL) {
        fprintf(stderr, "dnd: a global is missing\n");
        return 1;
    }
    xdg_wm_base_add_listener(wm_base, &wm_base_listener, NULL);
    wl_pointer_add_listener(wl_seat_get_pointer(seat), &pointer_listener, NULL);
    wl_keyboard_add_listener(wl_seat_get_keyboard(seat), &keyboard_listener, NULL);
    data_device = wl_data_device_manager_get_data_device(dnd_manager, seat);
    wl_data_device_add_listener(data_device, &device_listener, NULL);

    surface = wl_compositor_create_surface(compositor);
    struct xdg_surface *xdg_surface = xdg_wm_base_get_xdg_surface(wm_base, surface);
    xdg_surface_add_listener(xdg_surface, &xdg_surface_listener, NULL);
    struct xdg_toplevel *toplevel = xdg_surface_get_toplevel(xdg_surface);
    xdg_toplevel_add_listener(toplevel, &toplevel_listener, NULL);
    xdg_toplevel_set_app_id(toplevel, "dnd");
    wl_surface_commit(surface);

    long end = now_msec() + seconds * 1000;
    while (!closed && now_msec() < end) {
        while (wl_display_prepare_read(display) != 0) {
            wl_display_dispatch_pending(display);
        }
        wl_display_flush(display);
        struct pollfd p[2] = {
            {.fd = wl_display_get_fd(display), .events = POLLIN},
            {.fd = drop_fd, .events = POLLIN},
        };
        if (poll(p, drop_fd < 0 ? 1 : 2, (int)(end - now_msec())) > 0 &&
                (p[0].revents & POLLIN)) {
            if (wl_display_read_events(display) < 0) {
                break;
            }
        } else {
            wl_display_cancel_read(display);
        }
        wl_display_dispatch_pending(display);
        if (drop_fd >= 0 && (p[1].revents & (POLLIN | POLLHUP))) {
            read_drop();
        }
    }
    wl_display_disconnect(display);
    return 0;
}
