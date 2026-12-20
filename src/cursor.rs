//! The cursor: pointer motion, buttons and scrolling, hit-tested through the
//! scene to the seat; click and hover focus; the implicit grab a held button
//! makes; the cursor image, and hiding it when the pointer goes unused
//! (`oxin.cursor.hide_after`). Touchpad gestures are `touchpad`'s, touchscreen
//! input `touch`'s; both share this state.
//!
//! The state hangs off `wlr_cursor.data` (`pointer`), made with the cursor,
//! before the `Server` exists; `connect` hands it the Server afterwards.

use crate::state::Server;
use crate::{touch, touchpad, wl, wlr};
use std::ffi::CString;
use std::os::raw::{c_char, c_void};
use std::ptr;
use std::sync::OnceLock;

/// The cursor theme when neither the config nor the session names one.
/// Installed on nearly every Linux desktop; where it is missing, wlroots
/// falls back to its own built-in cursors.
const DEFAULT_THEME: &str = "Adwaita";
const DEFAULT_SIZE: u32 = 24;

/// `XCURSOR_THEME` and `XCURSOR_SIZE` as 0xin was started with them, read
/// before `set_theme` sets its own: what the session asked for.
static SESSION_THEME: OnceLock<(Option<String>, Option<u32>)> = OnceLock::new();

pub(crate) struct Pointer {
    /// Null until `connect`: no focus or grab hooks run before then.
    pub(crate) server: *mut Server,
    pub(crate) cursor: *mut wlr::wlr_cursor,
    cursor_mgr: *mut wlr::wlr_xcursor_manager,
    scene: *mut wlr::wlr_scene,
    pub(crate) seat: *mut wlr::wlr_seat,
    pub(crate) output_layout: *mut wlr::wlr_output_layout,
    pub(crate) event_loop: *mut wlr::wl_event_loop,
    /// `oxin.focus_follows_mouse`: entering a window focuses it, as a click
    /// would (see `maybe_hover_focus`).
    focus_follows_mouse: bool,
    /// The screen changed under the pointer (`screen_changed`): where
    /// keyboard focus went (null: nowhere), and the window the pointer was
    /// over when what now shows was last left (null: none).
    screen_changed: Option<(*mut wlr::wlr_surface, *mut wlr::wlr_surface)>,
    /// The theme and size `cursor_mgr` loaded (`set_theme`).
    theme: (String, u32),
    /// The implicit grab: from a button press on a surface until the last
    /// button is released, motion goes to that surface, even outside it (a
    /// text selection, a scrollbar drag). The surface's layout origin is kept
    /// from the press, as touch points keep theirs from touch-down.
    press_held: bool,
    press_origin: (f64, f64),
    /// The scene buffer drawing that surface, re-read on every motion so a
    /// window that moves mid-drag is followed; null once destroyed.
    press_buffer: *mut wlr::wlr_scene_buffer,
    press_buffer_destroy: *mut wl::Listener,
    /// The configured gesture triggers (bit n = trigger n, see
    /// `config::GestureTrigger`), and what applies now: none while locked.
    pub(crate) gesture_mask: u32,
    configured_gesture_mask: u32,
    pub(crate) keyboard_visible: bool,
    pub(crate) keyboard_height: i32,
    /// Whether a pointer grab (`Server::grab`) is on, kept by
    /// `input::set_grab`: a warp needs to know without borrowing the
    /// `Server`, which whoever warped still holds.
    grabbing: bool,
    pub(crate) touch: touch::Touch,
    pub(crate) touchpad: touchpad::Touchpad,
    /// The touchpads plugged in, and their libinput devices, for
    /// `oxin.touchpad` (`crate::libinput`).
    pads: Vec<(*mut wlr::wlr_input_device, *mut wlr::libinput_device)>,
    /// `oxin.touchpad`, as it was last set (`set_touchpad`).
    pad_settings: crate::config::Touchpad,
    pub(crate) dnd: crate::dnd::Dnd,
    /// What the cursor shows, as last set (`set_image`), shown again when it
    /// comes back from hiding; and the listener that forgets a client's
    /// surface when it goes.
    image: Image,
    image_destroy: *mut wl::Listener,
    /// `oxin.cursor.hide_after`, in ms (0: never), when the pointer was last
    /// used (`now_msec`), and whether the cursor is hidden for it. The timer
    /// runs while it shows; it checks how long it has really been, so using
    /// the pointer needn't touch it (motion comes hundreds of times a
    /// second).
    hide_after: u32,
    last_used: u32,
    hidden: bool,
    hide_timer: *mut wl::Source,
}

/// A cursor image.
#[derive(Clone, Copy)]
enum Image {
    /// One of the theme's, by name: ours ("default", "grabbing") or one a
    /// client named through cursor-shape. Both are static strings.
    Named(*const c_char),
    /// A client's own surface and hotspot; a null surface is no cursor at
    /// all (a terminal hides it while you type).
    Surface(*mut wlr::wlr_surface, i32, i32),
}

/// The pointer state of `cursor`. Used through the raw pointer, never a
/// `&mut` held across a call out: a grab or a gesture runs policy code that
/// may come straight back here (a re-tile rebases the cursor).
pub(crate) unsafe fn pointer(cursor: *mut wlr::wlr_cursor) -> *mut Pointer {
    (*cursor).data as *mut Pointer
}

/// Make the cursor over `layout`, its events routed through scene
/// hit-testing to `seat`.
pub(crate) unsafe fn setup(
    layout: *mut wlr::wlr_output_layout,
    scene: *mut wlr::wlr_scene,
    seat: *mut wlr::wlr_seat,
    event_loop: *mut wlr::wl_event_loop,
) -> *mut wlr::wlr_cursor {
    let cursor = wlr::wlr_cursor_create();
    wlr::wlr_cursor_attach_output_layout(cursor, layout);
    SESSION_THEME.get_or_init(|| {
        let var = |name| std::env::var(name).ok().filter(|v: &String| !v.is_empty());
        (
            var("XCURSOR_THEME"),
            var("XCURSOR_SIZE").and_then(|s| s.parse().ok()),
        )
    });
    // Until the config is read (`set_theme`), which is before any pointer
    // shows up.
    let cursor_mgr = wlr::wlr_xcursor_manager_create(ptr::null(), DEFAULT_SIZE);
    wlr::wlr_xcursor_manager_load(cursor_mgr, 1.0);
    let p = Box::into_raw(Box::new(Pointer {
        server: ptr::null_mut(),
        cursor,
        cursor_mgr,
        scene,
        seat,
        output_layout: layout,
        event_loop,
        focus_follows_mouse: false,
        screen_changed: None,
        theme: (String::new(), 0),
        press_held: false,
        press_origin: (0.0, 0.0),
        press_buffer: ptr::null_mut(),
        press_buffer_destroy: ptr::null_mut(),
        gesture_mask: 0,
        configured_gesture_mask: 0,
        keyboard_visible: false,
        keyboard_height: 0,
        grabbing: false,
        touch: touch::Touch::default(),
        touchpad: touchpad::Touchpad::default(),
        pads: Vec::new(),
        pad_settings: crate::config::Touchpad::default(),
        dnd: crate::dnd::Dnd::new(),
        image: Image::Named(c"default".as_ptr()),
        image_destroy: ptr::null_mut(),
        hide_after: 0,
        last_used: 0,
        hidden: false,
        hide_timer: ptr::null_mut(),
    }));
    (*cursor).data = p as *mut c_void;
    let ud = p as *mut c_void;
    let events = &mut (*cursor).events;
    wl::listen(&mut events.motion, handle_motion, ud);
    wl::listen(&mut events.motion_absolute, handle_motion_absolute, ud);
    wl::listen(&mut events.button, handle_button, ud);
    wl::listen(&mut events.axis, handle_axis, ud);
    wl::listen(&mut events.frame, handle_frame, ud);
    wl::listen(
        &mut (*seat).events.request_set_cursor,
        handle_request_set_cursor,
        ud,
    );
    touch::listen(cursor, ud);
    touchpad::listen(cursor, ud);
    cursor
}

/// The cursor theme and size to use: the config's (`oxin.cursor`), else the
/// session's (`XCURSOR_THEME`, `XCURSOR_SIZE`), else Adwaita at 24.
fn pick_theme(
    theme: Option<&str>,
    size: Option<u32>,
    session: &(Option<String>, Option<u32>),
) -> (String, u32) {
    (
        theme
            .or(session.0.as_deref())
            .unwrap_or(DEFAULT_THEME)
            .to_string(),
        size.or(session.1).unwrap_or(DEFAULT_SIZE),
    )
}

/// Draw the cursor from `oxin.cursor`'s theme and size (see `pick_theme`),
/// and hand them to the apps 0xin starts from now on, so the cursors they
/// draw themselves match ours. Nothing to do when they have not changed.
/// The image becomes the arrow until a client sets its own again.
pub(crate) unsafe fn set_theme(
    cursor: *mut wlr::wlr_cursor,
    theme: Option<&str>,
    size: Option<u32>,
) {
    let p = pointer(cursor);
    let session = SESSION_THEME.get_or_init(|| (None, None));
    let (theme, size) = pick_theme(theme, size, session);
    if (*p).theme == (theme.clone(), size) {
        return;
    }
    let Ok(name) = CString::new(theme.as_str()) else {
        return;
    };
    let mgr = wlr::wlr_xcursor_manager_create(name.as_ptr(), size);
    wlr::wlr_xcursor_manager_load(mgr, 1.0);
    // The cursor leaves the old manager's images before that goes (a hidden
    // one shows none).
    let old = (*p).cursor_mgr;
    (*p).cursor_mgr = mgr;
    set_image(p, Image::Named(c"default".as_ptr()));
    wlr::wlr_xcursor_manager_destroy(old);
    std::env::set_var("XCURSOR_THEME", &theme);
    std::env::set_var("XCURSOR_SIZE", size.to_string());
    eprintln!("0xin: cursor theme {theme}, size {size}");
    (*p).theme = (theme, size);
}

/// The theme's arrow, as pixels: what X11 apps show where they set no
/// cursor of their own (`xwayland::set_cursor`). None if the theme has none.
pub(crate) unsafe fn arrow_image(
    cursor: *mut wlr::wlr_cursor,
) -> Option<*mut wlr::wlr_xcursor_image> {
    let p = pointer(cursor);
    let arrow = wlr::wlr_xcursor_manager_get_xcursor((*p).cursor_mgr, c"default".as_ptr(), 1.0);
    if arrow.is_null() || (*arrow).image_count == 0 {
        return None;
    }
    Some(*(*arrow).images)
}

/// Hand the pointer the Server, once it exists: from now on clicks, hovers,
/// grabs and gestures reach the policy code.
pub(crate) unsafe fn connect(cursor: *mut wlr::wlr_cursor, server: *mut Server) {
    (*pointer(cursor)).server = server;
}

/// Which gesture triggers are bound (`Config::gesture_mask`), and the
/// on-screen keyboard's height before its surface has mapped.
pub(crate) unsafe fn set_gestures(cursor: *mut wlr::wlr_cursor, mask: u32, keyboard_height: i32) {
    let p = pointer(cursor);
    (*p).gesture_mask = mask;
    (*p).configured_gesture_mask = mask;
    (*p).keyboard_height = keyboard_height;
}

/// While locked no compositor gesture runs, and touch sequences in progress
/// are cancelled; unlocked, the configured gestures come back.
pub(crate) unsafe fn set_locked(cursor: *mut wlr::wlr_cursor, locked: bool) {
    let p = pointer(cursor);
    (*p).gesture_mask = if locked {
        0
    } else {
        (*p).configured_gesture_mask
    };
    if locked {
        touch::cancel_all(p);
    }
}

pub(crate) unsafe fn set_keyboard_visible(cursor: *mut wlr::wlr_cursor, visible: bool) {
    (*pointer(cursor)).keyboard_visible = visible;
}

/// The on-screen keyboard's real height, once its exclusive zone is known.
pub(crate) unsafe fn set_keyboard_height(cursor: *mut wlr::wlr_cursor, height: i32) {
    if height > 0 {
        (*pointer(cursor)).keyboard_height = height;
    }
}

/// Whether a pointer grab is on (see `Pointer::grabbing`).
pub(crate) unsafe fn set_grabbing(cursor: *mut wlr::wlr_cursor, on: bool) {
    if !cursor.is_null() {
        (*pointer(cursor)).grabbing = on;
    }
}

pub(crate) unsafe fn set_focus_follows_mouse(cursor: *mut wlr::wlr_cursor, on: bool) {
    (*pointer(cursor)).focus_follows_mouse = on;
}

/// Move the cursor to layout (x, y), and update pointer focus as a motion
/// would. Not a hand movement, so it never moves keyboard focus.
pub(crate) unsafe fn warp(cursor: *mut wlr::wlr_cursor, x: f64, y: f64) {
    wlr::wlr_cursor_warp(cursor, ptr::null_mut(), x, y);
    process_motion(pointer(cursor), now_msec(), false);
}

/// A workspace shows again under the pointer (a switch, the special
/// workspace opening or closing), and keyboard focus has gone where that
/// gives it; `hovered` is the window the pointer was over when it was last
/// left. With `focus_follows_mouse`, the first time the hand moves the
/// pointer after that, it enters the window it is over unless that is
/// `hovered`: then the hand moved the pointer onto it while something else
/// was shown, and it gets focus. Over the same window as when the workspace
/// was left, nothing changes, as for a window moving under a resting
/// pointer (`rebase`), and the keyboard's choice stands.
pub(crate) unsafe fn screen_changed(cursor: *mut wlr::wlr_cursor, hovered: *mut wlr::wlr_surface) {
    let p = pointer(cursor);
    (*p).screen_changed = Some(((*(*p).seat).keyboard_state.focused_surface, hovered));
}

/// The screen changed under the pointer, but keyboard focus went to a
/// window chosen on purpose (one carried to another workspace): the pointer
/// mustn't take it (`screen_changed`).
pub(crate) unsafe fn keep_focus(cursor: *mut wlr::wlr_cursor) {
    (*pointer(cursor)).screen_changed = None;
}

/// The screen changed under a resting pointer (`screen_changed`) and is
/// done changing: with `focus_follows_mouse`, a window the hand moved the
/// pointer onto while what now shows was away gets focus now, without
/// waiting for the hand to move again. Over the window it was over when
/// that was left, nothing changes. For once the action that changed the
/// screen is done (it may still pick focus itself, `keep_focus`), and again
/// as a slide ends: what is under the pointer during one isn't where it
/// stays.
pub(crate) unsafe fn settle(server: &mut Server) {
    let p = pointer(server.cursor);
    let seat = (*p).seat;
    let Some((focused, hovered)) = (*p).screen_changed else {
        return;
    };
    if !(*p).focus_follows_mouse
        || (*seat).pointer_state.button_count > 0
        || !server.slides.is_empty()
    {
        return;
    }
    (*p).screen_changed = None;
    // A key that moved focus since has chosen, and that stands; so does a
    // lock or layer surface holding the keyboard.
    let now = (*seat).keyboard_state.focused_surface;
    if now != focused
        || (!now.is_null() && !crate::window::is_window(wlr::wlr_surface_get_root_surface(now)))
    {
        return;
    }
    let Some(surface) = surface_under(server.cursor) else {
        return;
    };
    let root = wlr::wlr_surface_get_root_surface(surface);
    if root == hovered || !crate::window::is_window(root) {
        return;
    }
    crate::seat::keyboard_enter(seat, root);
    crate::input::click_focus(server, root);
}

/// For the first hand movement since the screen changed under the pointer
/// (`screen_changed`), with keyboard focus still where that left it: the
/// window the pointer was over when what now shows was last left, to count
/// an enter from. It uses that up. A key that moved focus since then has
/// chosen, and that stands. Not while a workspace still slides: what is
/// under the pointer then isn't where it stays.
unsafe fn first_since_screen_changed(p: *mut Pointer) -> Option<*mut wlr::wlr_surface> {
    let (focused, hovered) = (*p).screen_changed?;
    if !(*p).server.is_null() && Server::with((*p).server, |server| !server.slides.is_empty()) {
        return None;
    }
    (*p).screen_changed = None;
    ((*(*p).seat).keyboard_state.focused_surface == focused).then_some(hovered)
}

/// Look again at what is under a resting cursor after the layout changed
/// (windows opened, closed or moved; a workspace switched): pointer focus
/// and the cursor image follow, keyboard focus stays. Not while a button is
/// held: that stays with the window it was pressed in.
pub(crate) unsafe fn rebase(cursor: *mut wlr::wlr_cursor) {
    let p = pointer(cursor);
    if (*(*p).seat).pointer_state.button_count > 0 {
        return;
    }
    pointer_update(p, now_msec(), false);
}

/// A drag has just taken the pointer (`dnd`): offer it to whatever is under
/// the cursor now.
pub(crate) unsafe fn drag_enter(p: *mut Pointer) {
    pointer_update(p, now_msec(), false);
}

/// Milliseconds on the monotonic clock, as input events are stamped.
pub(crate) fn now_msec() -> u32 {
    let mut now = std::mem::MaybeUninit::<wlr::timespec>::zeroed();
    // SAFETY: clock_gettime writes the timespec; MONOTONIC always exists.
    let now = unsafe {
        wlr::clock_gettime(wlr::CLOCK_MONOTONIC as _, now.as_mut_ptr());
        now.assume_init()
    };
    (now.tv_sec as u64 * 1000 + now.tv_nsec as u64 / 1_000_000) as u32
}

/// The surface at layout (lx, ly), its surface-local position, and the scene
/// buffer drawing it (whose position is the surface's origin). None over the
/// bare background.
unsafe fn scene_surface_at(
    p: *mut Pointer,
    lx: f64,
    ly: f64,
) -> Option<(*mut wlr::wlr_surface, f64, f64, *mut wlr::wlr_scene_buffer)> {
    let (mut sx, mut sy) = (0.0, 0.0);
    let node = wlr::wlr_scene_node_at(&mut (*(*p).scene).tree.node, lx, ly, &mut sx, &mut sy);
    if node.is_null() || (*node).type_ != wlr::wlr_scene_node_type_WLR_SCENE_NODE_BUFFER {
        return None;
    }
    let buffer = wlr::wlr_scene_buffer_from_node(node);
    let scene_surface = wlr::wlr_scene_surface_try_from_buffer(buffer);
    if scene_surface.is_null() {
        return None;
    }
    Some(((*scene_surface).surface, sx, sy, buffer))
}

/// The surface at layout (lx, ly) and its surface-local position; None over
/// the bare background.
pub(crate) unsafe fn surface_at(
    p: *mut Pointer,
    lx: f64,
    ly: f64,
) -> Option<(*mut wlr::wlr_surface, f64, f64)> {
    scene_surface_at(p, lx, ly).map(|(surface, sx, sy, _)| (surface, sx, sy))
}

/// The surface under the cursor where it rests now; None over the bare
/// background.
pub(crate) unsafe fn surface_under(cursor: *mut wlr::wlr_cursor) -> Option<*mut wlr::wlr_surface> {
    surface_at(pointer(cursor), (*cursor).x, (*cursor).y).map(|(surface, _, _)| surface)
}

/// Give keyboard focus to what a click, tap or hover landed on, and keep
/// the policy's own focus record in step. Only what can take the keyboard
/// does: windows, a lock screen, a layer surface that asks for keys. An
/// ordinary layer surface (an on-screen keyboard) must not take focus from
/// the app it types into.
pub(crate) unsafe fn focus_surface(p: *mut Pointer, surface: *mut wlr::wlr_surface) {
    if surface.is_null() {
        return;
    }
    let root = wlr::wlr_surface_get_root_surface(surface);
    let layer = wlr::wlr_layer_surface_v1_try_from_wlr_surface(root);
    let focusable = crate::window::is_window(root)
        || crate::xwayland::wants_keys(root)
        || !wlr::wlr_session_lock_surface_v1_try_from_wlr_surface(root).is_null()
        || (!layer.is_null()
            && (*layer).current.keyboard_interactive
                != wlr::zwlr_layer_surface_v1_keyboard_interactivity_ZWLR_LAYER_SURFACE_V1_KEYBOARD_INTERACTIVITY_NONE);
    if !focusable {
        return;
    }
    crate::seat::keyboard_enter((*p).seat, root);
    if !(*p).server.is_null() {
        Server::with((*p).server, |server| {
            crate::input::click_focus(server, root)
        });
    }
}

/// Focus follows mouse: keyboard focus to the window the pointer has just
/// entered. Only an *enter* counts (the hovered root differs from the one
/// pointer focus was on; wlroots clears that when its surface goes), so
/// moving inside a window or over a gap never undoes keyboard navigation.
/// The first movement after the screen changed under the pointer counts
/// from the window it was over when that workspace was left
/// (`screen_changed`).
/// Only windows are focused this way, never bars, popups or an on-screen
/// keyboard, and hover never takes focus from a lock or layer surface.
unsafe fn maybe_hover_focus(
    p: *mut Pointer,
    prev: *mut wlr::wlr_surface,
    surface: *mut wlr::wlr_surface,
) {
    // A held button is a text selection or a drag leaving its window: focus
    // stays where the press was.
    if !(*p).focus_follows_mouse || (*(*p).seat).pointer_state.button_count > 0 {
        return;
    }
    let root = wlr::wlr_surface_get_root_surface(surface);
    // `hovered` is a root already, and may be gone: compared, not followed.
    let prev_root = match first_since_screen_changed(p) {
        Some(hovered) => hovered,
        None if prev.is_null() => ptr::null_mut(),
        None => wlr::wlr_surface_get_root_surface(prev),
    };
    if root == prev_root || !crate::window::is_window(root) {
        return;
    }
    let focused = (*(*p).seat).keyboard_state.focused_surface;
    if !focused.is_null() && !crate::window::is_window(wlr::wlr_surface_get_root_surface(focused)) {
        return;
    }
    focus_surface(p, root);
}

/// Point the seat's pointer at whatever is under the cursor now.
/// `may_focus` is false when the cursor didn't move by hand (a warp, or the
/// layout changing under it): what is under it then wasn't entered, and
/// mustn't take focus from the window the keyboard picked.
unsafe fn pointer_update(p: *mut Pointer, time: u32, may_focus: bool) {
    let (x, y) = ((*(*p).cursor).x, (*(*p).cursor).y);
    match surface_at(p, x, y) {
        None => {
            // Over the background: our own cursor, nothing focused.
            set_image(p, Image::Named(c"default".as_ptr()));
            wlr::wlr_seat_pointer_clear_focus((*p).seat);
        }
        Some((surface, sx, sy)) => {
            if may_focus {
                maybe_hover_focus(p, (*(*p).seat).pointer_state.focused_surface, surface);
            }
            // Entering another client: the arrow, until it sets its own (as it
            // should on enter). One that sets none, a wallpaper say, then
            // shows the arrow, not what the last client left, which may be no
            // cursor at all: a terminal hides it while you type.
            let focused = (*(*p).seat).pointer_state.focused_client;
            if focused.is_null()
                || (*focused).client != wlr::wl_resource_get_client((*surface).resource)
            {
                set_image(p, Image::Named(c"default".as_ptr()));
            }
            wlr::wlr_seat_pointer_notify_enter((*p).seat, surface, sx, sy);
            wlr::wlr_seat_pointer_notify_motion((*p).seat, time, sx, sy);
        }
    }
}

unsafe fn process_motion(p: *mut Pointer, time: u32, may_focus: bool) {
    let (x, y) = ((*(*p).cursor).x, (*(*p).cursor).y);
    crate::dnd::pointer_moved(p);
    // An active grab owns the cursor: the grabbed window follows it and no
    // client sees enter or motion until the grab ends. Only a hand movement
    // moves the window. A warp or a re-base comes from code that holds the
    // `Server`, so it leaves the grab be.
    if (*p).grabbing && !(*p).server.is_null() {
        if !may_focus {
            return;
        }
        if Server::with((*p).server, |server| {
            crate::input::grab_motion(server, x, y)
        }) {
            set_image(p, Image::Named(c"grabbing".as_ptr()));
            return;
        }
    }
    // A held button keeps the pointer on the surface it was pressed on. Not
    // when wlroots runs a grab of its own (drag-and-drop needs the enters to
    // find its target), nor once that surface has gone.
    let state = &(*(*p).seat).pointer_state;
    if (*p).press_held && !state.focused_surface.is_null() && state.grab == state.default_grab {
        // The window may have moved since the press (a neighbour closed, a
        // dialog opened): follow where its surface is drawn now. A hidden
        // one keeps the last origin it was seen at.
        let (mut lx, mut ly) = (0, 0);
        if !(*p).press_buffer.is_null()
            && wlr::wlr_scene_node_coords(&mut (*(*p).press_buffer).node, &mut lx, &mut ly)
        {
            (*p).press_origin = (lx as f64, ly as f64);
        }
        wlr::wlr_seat_pointer_notify_motion(
            (*p).seat,
            time,
            x - (*p).press_origin.0,
            y - (*p).press_origin.1,
        );
        return;
    }
    pointer_update(p, time, may_focus);
}

/// The implicit grab's surface stops being drawn: keep its last origin.
unsafe fn press_buffer_forget(p: *mut Pointer) {
    wl::remove((*p).press_buffer_destroy);
    (*p).press_buffer_destroy = ptr::null_mut();
    (*p).press_buffer = ptr::null_mut();
}

unsafe extern "C" fn handle_press_buffer_destroy(userdata: *mut c_void, _data: *mut c_void) {
    press_buffer_forget(userdata as *mut Pointer);
}

unsafe extern "C" fn handle_motion(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_pointer_motion_event);
    used(p);
    wlr::wlr_cursor_move((*p).cursor, &mut (*e.pointer).base, e.delta_x, e.delta_y);
    process_motion(p, e.time_msec, true);
}

unsafe extern "C" fn handle_motion_absolute(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_pointer_motion_absolute_event);
    used(p);
    wlr::wlr_cursor_warp_absolute((*p).cursor, &mut (*e.pointer).base, e.x, e.y);
    process_motion(p, e.time_msec, true);
}

unsafe extern "C" fn handle_button(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_pointer_button_event);
    used(p);
    let (x, y) = ((*(*p).cursor).x, (*(*p).cursor).y);
    if e.state == wlr::wl_pointer_button_state_WL_POINTER_BUTTON_STATE_PRESSED {
        // Click to focus: the window under the cursor gets the keyboard.
        let hit = scene_surface_at(p, x, y);
        let surface = hit.map_or(ptr::null_mut(), |(surface, ..)| surface);
        let keyboard = wlr::wlr_seat_get_keyboard((*p).seat);
        focus_surface(p, surface);
        let root = if surface.is_null() {
            ptr::null_mut()
        } else {
            wlr::wlr_surface_get_root_surface(surface)
        };
        // The press may start a grab (Mod+click on a window). A consumed
        // press never reaches the client.
        if !(*p).server.is_null() {
            let mods = if keyboard.is_null() {
                0
            } else {
                wlr::wlr_keyboard_get_modifiers(keyboard)
            };
            if Server::with((*p).server, |server| {
                crate::input::grab_button(server, root, e.button, mods, true, x, y)
            }) {
                // The window leaves the pointer for the grab, so it is
                // entered again (and sets its own cursor over ours) when the
                // grab ends. Not while a held button keeps it on another.
                set_image(p, Image::Named(c"grabbing".as_ptr()));
                if (*(*p).seat).pointer_state.button_count == 0 {
                    wlr::wlr_seat_pointer_clear_focus((*p).seat);
                }
                return;
            }
        }
        // The first button down starts the implicit grab, on what is under
        // the cursor, even if pointer focus hadn't caught up with it.
        if (*(*p).seat).pointer_state.button_count == 0 {
            match hit {
                None => wlr::wlr_seat_pointer_clear_focus((*p).seat),
                Some((surface, sx, sy, buffer)) => {
                    if surface != (*(*p).seat).pointer_state.focused_surface {
                        wlr::wlr_seat_pointer_notify_enter((*p).seat, surface, sx, sy);
                    }
                    (*p).press_held = true;
                    (*p).press_origin = (x - sx, y - sy);
                    press_buffer_forget(p);
                    (*p).press_buffer = buffer;
                    (*p).press_buffer_destroy = wl::listen(
                        &mut (*buffer).node.events.destroy,
                        handle_press_buffer_destroy,
                        userdata,
                    );
                }
            }
        }
    } else if !(*p).server.is_null()
        && Server::with((*p).server, |server| {
            crate::input::grab_button(server, ptr::null_mut(), e.button, 0, false, x, y)
        })
    {
        // A release ends an active grab and goes with it: the client never
        // saw the press. The pointer goes back to what is under it, whose
        // cursor replaces the grab's. Not a hover focus: a drag ending over
        // a neighbour doesn't pick it.
        if (*(*p).seat).pointer_state.button_count == 0 {
            pointer_update(p, e.time_msec, false);
        }
        return;
    }
    wlr::wlr_seat_pointer_notify_button((*p).seat, e.time_msec, e.button, e.state);
    // The last button up ends the implicit grab: the pointer enters what it
    // was released over (focusing it, with focus_follows_mouse).
    if e.state == wlr::wl_pointer_button_state_WL_POINTER_BUTTON_STATE_RELEASED
        && (*(*p).seat).pointer_state.button_count == 0
        && (*p).press_held
    {
        (*p).press_held = false;
        press_buffer_forget(p);
        pointer_update(p, e.time_msec, true);
    }
}

unsafe extern "C" fn handle_axis(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_pointer_axis_event);
    used(p);
    // A touchpad's scrolling, times `oxin.touchpad.scroll_factor`.
    let mut delta = e.delta;
    if let Some(factor) = (*p).pad_settings.scroll_factor {
        let device: *mut wlr::wlr_input_device = &mut (*e.pointer).base;
        if (*p).pads.iter().any(|&(d, _)| d == device) {
            delta *= factor;
        }
    }
    wlr::wlr_seat_pointer_notify_axis(
        (*p).seat,
        e.time_msec,
        e.orientation,
        delta,
        e.delta_discrete,
        e.source,
        e.relative_direction,
    );
}

unsafe extern "C" fn handle_frame(userdata: *mut c_void, _data: *mut c_void) {
    wlr::wlr_seat_pointer_notify_frame((*(userdata as *mut Pointer)).seat);
}

/// A client sets the cursor image over its own surfaces (an I-beam over
/// text, none for a video); honoured only from the client with pointer
/// focus, so a window can't change the cursor over another, and not during
/// a grab, which shows its own.
unsafe extern "C" fn handle_request_set_cursor(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_seat_pointer_request_set_cursor_event);
    if may_set_cursor(p, e.seat_client) {
        set_image(p, Image::Surface(e.surface, e.hotspot_x, e.hotspot_y));
    }
}

/// Show `image` from now on: at once, or when the cursor comes back from
/// hiding. Every image change goes through here.
unsafe fn set_image(p: *mut Pointer, image: Image) {
    wl::remove((*p).image_destroy);
    (*p).image_destroy = ptr::null_mut();
    if let Image::Surface(surface, ..) = image {
        if !surface.is_null() {
            (*p).image_destroy = wl::listen_once(
                &mut (*surface).events.destroy,
                handle_image_destroy,
                p as *mut c_void,
            );
        }
    }
    (*p).image = image;
    if !(*p).hidden {
        show_image(p);
    }
}

unsafe fn show_image(p: *mut Pointer) {
    match (*p).image {
        Image::Named(name) => wlr::wlr_cursor_set_xcursor((*p).cursor, (*p).cursor_mgr, name),
        Image::Surface(surface, x, y) => wlr::wlr_cursor_set_surface((*p).cursor, surface, x, y),
    }
}

/// The client's cursor surface went: nothing to show again for it.
unsafe extern "C" fn handle_image_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let p = userdata as *mut Pointer;
    (*p).image_destroy = ptr::null_mut();
    (*p).image = Image::Surface(ptr::null_mut(), 0, 0);
}

/// The pointer was used (moved, clicked, scrolled, a touchpad gesture): a
/// hidden cursor shows again, and the time until it hides counts from now.
pub(crate) unsafe fn used(p: *mut Pointer) {
    if (*p).hide_after == 0 {
        return;
    }
    (*p).last_used = now_msec();
    if (*p).hidden {
        (*p).hidden = false;
        show_image(p);
        wl::rearm((*p).hide_timer, (*p).hide_after as i32);
    }
}

/// Hide the cursor if the pointer has gone unused long enough; else look
/// again when it will have.
unsafe extern "C" fn handle_hide_timer(userdata: *mut c_void, _source: *mut c_void) {
    let p = userdata as *mut Pointer;
    if (*p).hide_after == 0 || (*p).hidden {
        return;
    }
    let idle = now_msec().wrapping_sub((*p).last_used);
    if idle >= (*p).hide_after {
        (*p).hidden = true;
        wlr::wlr_cursor_unset_image((*p).cursor);
    } else {
        wl::rearm((*p).hide_timer, ((*p).hide_after - idle) as i32);
    }
}

/// `oxin.cursor.hide_after`: hide the cursor after this many ms of the
/// pointer going unused; 0 never hides it (and shows it, if hidden).
pub(crate) unsafe fn set_hide_after(cursor: *mut wlr::wlr_cursor, ms: u32) {
    let p = pointer(cursor);
    (*p).hide_after = ms;
    if ms == 0 {
        wl::remove_source((*p).hide_timer);
        (*p).hide_timer = ptr::null_mut();
        if (*p).hidden {
            (*p).hidden = false;
            show_image(p);
        }
        return;
    }
    // Counted from now, shown or not.
    (*p).last_used = now_msec();
    if (*p).hide_timer.is_null() {
        (*p).hide_timer = wl::add_timer(
            (*p).event_loop,
            ms as i32,
            handle_hide_timer,
            p as *mut c_void,
        );
    } else if !(*p).hidden {
        wl::rearm((*p).hide_timer, ms as i32);
    }
}

/// Whether `client` may set the cursor image now: it has pointer focus, and
/// no grab shows the grab hand.
unsafe fn may_set_cursor(p: *mut Pointer, client: *mut wlr::wlr_seat_client) -> bool {
    !(*p).grabbing && client == (*(*p).seat).pointer_state.focused_client
}

/// cursor-shape-v1's requests reach the pointer, as `request_set_cursor`'s do.
pub(crate) unsafe fn listen_cursor_shape(
    cursor: *mut wlr::wlr_cursor,
    manager: *mut wlr::wlr_cursor_shape_manager_v1,
) {
    wl::listen(
        &mut (*manager).events.request_set_shape,
        handle_request_set_shape,
        (*cursor).data,
    );
}

/// A client names the shape it wants over its own surfaces ("text",
/// "pointer"), drawn from our cursor theme. As `handle_request_set_cursor`,
/// and only for the pointer, not a tablet tool.
unsafe extern "C" fn handle_request_set_shape(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_cursor_shape_manager_v1_request_set_shape_event);
    if e.device_type
        == wlr::wlr_cursor_shape_manager_v1_device_type_WLR_CURSOR_SHAPE_MANAGER_V1_DEVICE_TYPE_POINTER
        && may_set_cursor(p, e.seat_client)
    {
        set_image(p, Image::Named(wlr::wlr_cursor_shape_v1_name(e.shape)));
    }
}

/// Start using a pointer device (mouse, touchpad). A touchpad gets
/// `oxin.touchpad` first.
pub(crate) unsafe fn add_pointer(cursor: *mut wlr::wlr_cursor, device: *mut wlr::wlr_input_device) {
    let p = pointer(cursor);
    let dev = crate::libinput::touchpad(device);
    if dev.is_null() {
        eprintln!("0xin: pointer attached");
    } else {
        crate::libinput::apply(device, dev, &(*p).pad_settings);
        (*p).pads.push((device, dev));
        let pad = Box::into_raw(Box::new((p, device)));
        wl::listen_once(
            &mut (*device).events.destroy,
            handle_pad_destroy,
            pad as *mut c_void,
        );
        eprintln!("0xin: touchpad attached: {}", crate::libinput::name(device));
    }
    wlr::wlr_cursor_attach_input_device(cursor, device);
}

/// A touchpad is gone (unplugged, or the session ending).
unsafe extern "C" fn handle_pad_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let (p, device) = *Box::from_raw(userdata as *mut (*mut Pointer, *mut wlr::wlr_input_device));
    (*p).pads.retain(|&(d, _)| d != device);
}

/// `oxin.touchpad`, at startup and on a reload: on every touchpad plugged
/// in, when it changed, and on those plugged in later.
pub(crate) unsafe fn set_touchpad(
    cursor: *mut wlr::wlr_cursor,
    settings: &crate::config::Touchpad,
) {
    let p = pointer(cursor);
    if (*p).pad_settings == *settings {
        return;
    }
    (*p).pad_settings = settings.clone();
    for &(device, dev) in &(*p).pads {
        crate::libinput::apply(device, dev, settings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_names_the_cursor_theme_else_the_session_else_adwaita() {
        let session = (Some("Breeze".to_string()), Some(32));
        let none = (None, None);
        assert_eq!(
            pick_theme(Some("Bibata"), Some(48), &session),
            ("Bibata".to_string(), 48)
        );
        assert_eq!(pick_theme(None, None, &session), ("Breeze".to_string(), 32));
        assert_eq!(
            pick_theme(None, Some(40), &session),
            ("Breeze".to_string(), 40)
        );
        assert_eq!(pick_theme(None, None, &none), ("Adwaita".to_string(), 24));
    }
}
