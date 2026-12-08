#define WLR_USE_UNSTABLE
// What the remaining C files share: the listener glue, and the timers the
// touch code arms. Rust has its own of both (src/wl.rs).
#include <stdlib.h>
#include <wayland-server.h>

#include "oxide_shim_internal.h"

struct oxide_timer_source {
    oxide_callback callback;
    void *userdata;
    struct wl_event_source *source;
};

static int handle_timer(void *data) {
    struct oxide_timer_source *timer = data;
    timer->callback(timer->userdata, timer);
    return 0;
}

void *oxide_event_loop_add_timer(struct wl_event_loop *loop, int delay_ms,
        oxide_callback callback, void *userdata) {
    struct oxide_timer_source *timer = calloc(1, sizeof(*timer));
    timer->callback = callback;
    timer->userdata = userdata;
    timer->source = wl_event_loop_add_timer(loop, handle_timer, timer);
    if (timer->source == NULL ||
            wl_event_source_timer_update(timer->source, delay_ms) < 0) {
        if (timer->source != NULL) {
            wl_event_source_remove(timer->source);
        }
        free(timer);
        return NULL;
    }
    return timer;
}

void oxide_event_source_remove(void *source) {
    struct oxide_timer_source *timer = source;
    if (timer == NULL) {
        return;
    }
    wl_event_source_remove(timer->source);
    free(timer);
}

// --- listener glue -----------------------------------------------------

static void oxide_listener_notify(struct wl_listener *listener, void *data) {
    struct oxide_listener *l = wl_container_of(listener, l, listener);
    l->callback(l->userdata, data);
}

struct oxide_listener *signal_add(struct wl_signal *signal,
        oxide_callback callback, void *userdata) {
    struct oxide_listener *l = calloc(1, sizeof(*l));
    l->listener.notify = oxide_listener_notify;
    l->callback = callback;
    l->userdata = userdata;
    wl_signal_add(signal, &l->listener);
    return l;
}

// Unsubscribe and free a listener. Each per-window listener must be removed
// before its object is destroyed (wlroots asserts an empty destroy list).
void oxide_listener_remove(struct oxide_listener *l) {
    wl_list_remove(&l->listener.link);
    free(l);
}
