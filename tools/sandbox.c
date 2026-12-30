/* Runs a program as a sandboxed app, the way Flatpak does for the
 * compositor's side of it (security-context-v1): the program gets a Wayland
 * socket of its own, which 0xin was told belongs to a sandbox. Nothing else
 * about it is sandboxed.
 *
 *   sandbox PROGRAM [ARG...]
 *
 * Exits as the program does. */
#define _GNU_SOURCE
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>
#include <wayland-client.h>
#include "context.h"

static struct wp_security_context_manager_v1 *manager;

static void global(void *d, struct wl_registry *r, uint32_t name,
		const char *iface, uint32_t version) {
	if (!strcmp(iface, wp_security_context_manager_v1_interface.name))
		manager = wl_registry_bind(r, name, &wp_security_context_manager_v1_interface, 1);
}
static void global_remove(void *d, struct wl_registry *r, uint32_t name) {}
static const struct wl_registry_listener registry_listener = {
	.global = global, .global_remove = global_remove,
};

int main(int argc, char **argv) {
	if (argc < 2) {
		fprintf(stderr, "usage: sandbox PROGRAM [ARG...]\n");
		return 2;
	}
	struct wl_display *display = wl_display_connect(NULL);
	if (!display) return 1;
	wl_registry_add_listener(wl_display_get_registry(display), &registry_listener, NULL);
	wl_display_roundtrip(display);
	if (!manager) {
		fprintf(stderr, "sandbox: no security-context-v1\n");
		return 1;
	}

	const char *dir = getenv("XDG_RUNTIME_DIR");
	struct sockaddr_un addr = { .sun_family = AF_UNIX };
	int n = snprintf(addr.sun_path, sizeof(addr.sun_path), "%s/0xin-test-sandbox-%d",
		dir ? dir : "", (int)getpid());
	if (!dir || n >= (int)sizeof(addr.sun_path)) return 1;
	int sock = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	int alive[2]; /* the context ends when our end of this closes */
	if (sock < 0 || pipe2(alive, O_CLOEXEC) < 0) return 1;
	if (bind(sock, (struct sockaddr *)&addr, sizeof(addr)) < 0 || listen(sock, 8) < 0) {
		perror("sandbox");
		return 1;
	}
	struct wp_security_context_v1 *context =
		wp_security_context_manager_v1_create_listener(manager, sock, alive[0]);
	wp_security_context_v1_set_sandbox_engine(context, "0xin.test");
	wp_security_context_v1_set_app_id(context, "test");
	wp_security_context_v1_commit(context);
	int status = 1;
	if (wl_display_roundtrip(display) >= 0) {
		pid_t pid = fork();
		if (pid == 0) {
			setenv("WAYLAND_DISPLAY", addr.sun_path, 1);
			execvp(argv[1], argv + 1);
			perror(argv[1]);
			_exit(127);
		}
		int ws;
		if (pid > 0 && waitpid(pid, &ws, 0) == pid)
			status = WIFEXITED(ws) ? WEXITSTATUS(ws) : 128 + WTERMSIG(ws);
	}
	unlink(addr.sun_path);
	return status;
}
