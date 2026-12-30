/* A lock screen for tests: a green surface on every output, no password.
 * Prints "key" for every key press it gets.
 *
 *   locker MS1 MS2
 *
 * After MS1 milliseconds it destroys the surface that has the keyboard, as
 * happens when that surface's monitor is unplugged, and prints "dropped";
 * after MS2 (from the start) it unlocks and exits. */
#define _GNU_SOURCE
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>
#include "lock.h"

#define MAX_OUTPUTS 8

struct screen {
	struct wl_output *output;
	struct wl_surface *surface;
	struct ext_session_lock_surface_v1 *lock_surface;
};

static struct wl_compositor *compositor;
static struct wl_shm *shm;
static struct wl_seat *seat;
static struct ext_session_lock_manager_v1 *manager;
static struct screen screens[MAX_OUTPUTS];
static int n_screens;
static struct wl_surface *focused;
static int finished;

static void configure(void *data, struct ext_session_lock_surface_v1 *ls,
		uint32_t serial, uint32_t w, uint32_t h) {
	struct screen *s = data;
	size_t size = (size_t)w * h * 4;
	int fd = memfd_create("locker", MFD_CLOEXEC);
	if (fd < 0 || ftruncate(fd, size) < 0) exit(1);
	uint32_t *px = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	if (px == MAP_FAILED) exit(1);
	for (size_t i = 0; i < (size_t)w * h; i++) px[i] = 0xff00ff00;
	munmap(px, size);
	struct wl_shm_pool *pool = wl_shm_create_pool(shm, fd, size);
	struct wl_buffer *buffer = wl_shm_pool_create_buffer(pool, 0, w, h, w * 4,
		WL_SHM_FORMAT_XRGB8888);
	wl_shm_pool_destroy(pool);
	close(fd);
	ext_session_lock_surface_v1_ack_configure(ls, serial);
	wl_surface_attach(s->surface, buffer, 0, 0);
	wl_surface_damage(s->surface, 0, 0, w, h);
	wl_surface_commit(s->surface);
}
static const struct ext_session_lock_surface_v1_listener surface_listener = {
	.configure = configure,
};

static void locked(void *d, struct ext_session_lock_v1 *l) { puts("locked"); }
static void lock_finished(void *d, struct ext_session_lock_v1 *l) { finished = 1; }
static const struct ext_session_lock_v1_listener lock_listener = {
	.locked = locked, .finished = lock_finished,
};

static void keymap(void *d, struct wl_keyboard *k, uint32_t f, int32_t fd, uint32_t s) {
	close(fd);
}
static void enter(void *d, struct wl_keyboard *k, uint32_t serial,
		struct wl_surface *surface, struct wl_array *keys) {
	focused = surface;
}
static void leave(void *d, struct wl_keyboard *k, uint32_t serial,
		struct wl_surface *surface) {
	if (focused == surface) focused = NULL;
}
static void key(void *d, struct wl_keyboard *k, uint32_t serial, uint32_t time,
		uint32_t code, uint32_t state) {
	if (state == WL_KEYBOARD_KEY_STATE_PRESSED) puts("key");
}
static void modifiers(void *d, struct wl_keyboard *k, uint32_t s, uint32_t a,
		uint32_t b, uint32_t c, uint32_t g) {}
static const struct wl_keyboard_listener keyboard_listener = {
	.keymap = keymap, .enter = enter, .leave = leave, .key = key,
	.modifiers = modifiers,
};

static void global(void *d, struct wl_registry *r, uint32_t name,
		const char *iface, uint32_t version) {
	if (!strcmp(iface, wl_compositor_interface.name))
		compositor = wl_registry_bind(r, name, &wl_compositor_interface, 4);
	else if (!strcmp(iface, wl_shm_interface.name))
		shm = wl_registry_bind(r, name, &wl_shm_interface, 1);
	else if (!strcmp(iface, wl_seat_interface.name))
		seat = wl_registry_bind(r, name, &wl_seat_interface, 1);
	else if (!strcmp(iface, ext_session_lock_manager_v1_interface.name))
		manager = wl_registry_bind(r, name, &ext_session_lock_manager_v1_interface, 1);
	else if (!strcmp(iface, wl_output_interface.name) && n_screens < MAX_OUTPUTS)
		screens[n_screens++].output = wl_registry_bind(r, name, &wl_output_interface, 1);
}
static void global_remove(void *d, struct wl_registry *r, uint32_t name) {}
static const struct wl_registry_listener registry_listener = {
	.global = global, .global_remove = global_remove,
};

static long now_ms(void) {
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return t.tv_sec * 1000L + t.tv_nsec / 1000000;
}

/* Handle events until `until`; 0 if the connection or the lock is gone. */
static int run(struct wl_display *display, long until) {
	while (!finished) {
		while (wl_display_prepare_read(display) != 0)
			if (wl_display_dispatch_pending(display) < 0) return 0;
		wl_display_flush(display);
		long left = until - now_ms();
		struct pollfd pfd = { wl_display_get_fd(display), POLLIN, 0 };
		if (left <= 0 || poll(&pfd, 1, left) <= 0) {
			wl_display_cancel_read(display);
			return 1;
		}
		if (wl_display_read_events(display) < 0) return 0;
		if (wl_display_dispatch_pending(display) < 0) return 0;
	}
	return 0;
}

int main(int argc, char **argv) {
	if (argc != 3) {
		fprintf(stderr, "usage: locker MS1 MS2\n");
		return 2;
	}
	setvbuf(stdout, NULL, _IOLBF, 0);
	long start = now_ms();
	struct wl_display *display = wl_display_connect(NULL);
	if (!display) return 1;
	wl_registry_add_listener(wl_display_get_registry(display), &registry_listener, NULL);
	wl_display_roundtrip(display);
	if (!compositor || !shm || !seat || !manager) return 1;
	wl_keyboard_add_listener(wl_seat_get_keyboard(seat), &keyboard_listener, NULL);
	struct ext_session_lock_v1 *lock = ext_session_lock_manager_v1_lock(manager);
	ext_session_lock_v1_add_listener(lock, &lock_listener, NULL);
	for (int i = 0; i < n_screens; i++) {
		struct screen *s = &screens[i];
		s->surface = wl_compositor_create_surface(compositor);
		s->lock_surface = ext_session_lock_v1_get_lock_surface(lock, s->surface, s->output);
		ext_session_lock_surface_v1_add_listener(s->lock_surface, &surface_listener, s);
	}
	if (!run(display, start + atol(argv[1]))) return 1;
	for (int i = 0; i < n_screens; i++) {
		if (focused && screens[i].surface == focused) {
			focused = NULL;
			ext_session_lock_surface_v1_destroy(screens[i].lock_surface);
			wl_surface_destroy(screens[i].surface);
			puts("dropped");
			break;
		}
	}
	if (!run(display, start + atol(argv[2]))) return 1;
	ext_session_lock_v1_unlock_and_destroy(lock);
	wl_display_roundtrip(display);
	return 0;
}
