/*
 * An X11 window for the headless tests (tests/headless/scenarios/x11.sh),
 * shown through 0xin's Xwayland: one colour, with a WM_CLASS of its own,
 * printing what the X server tells it, one line each:
 *
 *   configure X Y W H   where the window is (ConfigureNotify, root coords)
 *   key N               a key pressed in it (X keycode)
 *   closed              the window manager asked it to close; it exits 0
 *
 * x11win [--class NAME] [--color RRGGBB] [--fullscreen] [--or X Y W H]
 *
 * --or makes an override-redirect window at X Y, W×H, typed as a popup menu
 * (as toolkits type theirs).
 * Exits 1 when there is no X display to connect to.
 */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <xcb/xcb.h>

static xcb_atom_t atom(xcb_connection_t *c, const char *name) {
    xcb_intern_atom_reply_t *r =
        xcb_intern_atom_reply(c, xcb_intern_atom(c, 0, strlen(name), name), NULL);
    xcb_atom_t a = r ? r->atom : XCB_ATOM_NONE;
    free(r);
    return a;
}

int main(int argc, char **argv) {
    const char *class = "x11win";
    uint32_t color = 0x20c040;
    int fullscreen = 0, or = 0;
    int x = 0, y = 0, w = 400, h = 300;
    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "--class") && i + 1 < argc) {
            class = argv[++i];
        } else if (!strcmp(argv[i], "--color") && i + 1 < argc) {
            color = strtoul(argv[++i], NULL, 16);
        } else if (!strcmp(argv[i], "--fullscreen")) {
            fullscreen = 1;
        } else if (!strcmp(argv[i], "--or") && i + 4 < argc) {
            or = 1;
            x = atoi(argv[++i]);
            y = atoi(argv[++i]);
            w = atoi(argv[++i]);
            h = atoi(argv[++i]);
        } else {
            fprintf(stderr, "x11win: unknown argument %s\n", argv[i]);
            return 2;
        }
    }

    xcb_connection_t *c = xcb_connect(NULL, NULL);
    if (xcb_connection_has_error(c)) {
        fprintf(stderr, "x11win: no X display\n");
        return 1;
    }
    setvbuf(stdout, NULL, _IOLBF, 0);
    xcb_screen_t *screen = xcb_setup_roots_iterator(xcb_get_setup(c)).data;
    xcb_window_t win = xcb_generate_id(c);
    uint32_t values[] = {
        color,
        (uint32_t)or,
        XCB_EVENT_MASK_KEY_PRESS | XCB_EVENT_MASK_STRUCTURE_NOTIFY,
    };
    xcb_create_window(c, XCB_COPY_FROM_PARENT, win, screen->root, x, y, w, h, 0,
                      XCB_WINDOW_CLASS_INPUT_OUTPUT, screen->root_visual,
                      XCB_CW_BACK_PIXEL | XCB_CW_OVERRIDE_REDIRECT | XCB_CW_EVENT_MASK,
                      values);

    /* WM_CLASS is "instance\0class\0". */
    char wm_class[256];
    int n = snprintf(wm_class, sizeof wm_class, "%s%c%s", class, '\0', class) + 1;
    xcb_change_property(c, XCB_PROP_MODE_REPLACE, win, XCB_ATOM_WM_CLASS, XCB_ATOM_STRING, 8,
                        n, wm_class);
    xcb_change_property(c, XCB_PROP_MODE_REPLACE, win, XCB_ATOM_WM_NAME, XCB_ATOM_STRING, 8,
                        strlen(class), class);
    xcb_atom_t protocols = atom(c, "WM_PROTOCOLS");
    xcb_atom_t delete_window = atom(c, "WM_DELETE_WINDOW");
    xcb_change_property(c, XCB_PROP_MODE_REPLACE, win, protocols, XCB_ATOM_ATOM, 32, 1,
                        &delete_window);
    if (or) {
        xcb_atom_t type = atom(c, "_NET_WM_WINDOW_TYPE");
        xcb_atom_t menu = atom(c, "_NET_WM_WINDOW_TYPE_POPUP_MENU");
        xcb_change_property(c, XCB_PROP_MODE_REPLACE, win, type, XCB_ATOM_ATOM, 32, 1, &menu);
    }
    if (fullscreen) {
        xcb_atom_t state = atom(c, "_NET_WM_STATE");
        xcb_atom_t full = atom(c, "_NET_WM_STATE_FULLSCREEN");
        xcb_change_property(c, XCB_PROP_MODE_REPLACE, win, state, XCB_ATOM_ATOM, 32, 1, &full);
    }
    xcb_map_window(c, win);
    xcb_flush(c);

    xcb_generic_event_t *ev;
    while ((ev = xcb_wait_for_event(c))) {
        switch (ev->response_type & ~0x80) {
        case XCB_CONFIGURE_NOTIFY: {
            xcb_configure_notify_event_t *e = (xcb_configure_notify_event_t *)ev;
            printf("configure %d %d %d %d\n", e->x, e->y, e->width, e->height);
            break;
        }
        case XCB_KEY_PRESS:
            printf("key %d\n", ((xcb_key_press_event_t *)ev)->detail);
            break;
        case XCB_CLIENT_MESSAGE: {
            xcb_client_message_event_t *e = (xcb_client_message_event_t *)ev;
            if (e->type == protocols && e->data.data32[0] == delete_window) {
                printf("closed\n");
                free(ev);
                xcb_disconnect(c);
                return 0;
            }
            break;
        }
        }
        free(ev);
    }
    return 0;
}
