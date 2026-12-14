//! Touchscreen input: touches forwarded to clients, and the compositor's own
//! touch gestures recognized on the way.
//!
//! Every touch point is one of these kinds, decided at touch-down:
//!
//! - a client touch, forwarded to the surface it landed on, which it keeps
//!   until it lifts; it may still turn into an edge swipe (`to_top_candidate`,
//!   `to_edge_candidate`), which cancels it for the client;
//! - the bottom-edge handle (swipe up: show the on-screen keyboard);
//! - a left or right edge strip (swipe in: back/forward; along: volume or
//!   workspace steps);
//! - the top edge (along: brightness steps; down: a trigger);
//! - bare background, a candidate for a multi-finger gesture;
//! - held on the visible keyboard: a keypress or the start of a swipe down
//!   to hide it, which only time or travel can tell apart;
//! - the held second finger of an undecided two-finger pair.
//!
//! Two or three fingers make swipes (`Multi`); two fingers tapped twice in
//! one spot make the double tap. A second finger is held back until motion
//! shows a swipe (the compositor's) or a pinch (the client's, which then
//! gets both fingers).
//!
//! Trigger numbers are `config::GestureTrigger`'s; bit n of the pointer's
//! `gesture_mask` is set when trigger n is bound.

use crate::cursor::{focus_surface, surface_at, Pointer};
use crate::{wl, wlr};
use std::os::raw::c_void;
use std::ptr;

/// Max travel for a touch to still count as a tap, and the max time and
/// distance between two taps for them to be a double tap.
const TAP_DRAG_PX: f64 = 24.0;
const DOUBLE_TAP_MS: u32 = 400;
const DOUBLE_TAP_PX: f64 = 100.0;
/// How long a touch on the visible keyboard is held before it is forwarded
/// as a keypress, giving a swipe down to hide the keyboard the chance to
/// claim it first. Long enough for an unhurried swipe (the keyboard is only
/// ~125 logical px tall), short enough not to make taps feel slow.
const KEYBOARD_HOLD_MS: i32 = 220;
/// Change in two fingers' separation that makes them a pinch.
const PINCH_PX: f64 = 40.0;
/// Width of the edge strips, and how far in a swipe must start and travel.
const EDGE_PX: f64 = 28.0;
const SWIPE_PX: f64 = 70.0;

// Trigger numbers.
const BOTTOM_UP: u32 = 0;
const BOTTOM_DOWN: u32 = 1;
const EDGE_LEFT_IN: u32 = 2;
const EDGE_RIGHT_IN: u32 = 3;
const TOP_RIGHT: u32 = 4;
const TOP_LEFT: u32 = 5;
const TOP_DOWN: u32 = 6;
const TO_TOP: u32 = 7;
const TWO_UP: u32 = 8;
const THREE_UP: u32 = 12;
const DOUBLE_TAP: u32 = 16;
const EDGE_LEFT_UP: u32 = 17;
const EDGE_LEFT_DOWN: u32 = 18;
const TO_LEFT: u32 = 19;
const TO_RIGHT: u32 = 20;
const EDGE_RIGHT_UP: u32 = 21;
const EDGE_RIGHT_DOWN: u32 = 22;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Client,
    KeyboardHandle,
    Edge,
    Top,
    Background,
    KeyboardHold,
    PendingSecond,
}

struct Point {
    touch_id: i32,
    touch: *mut wlr::wlr_touch,
    kind: Kind,
    /// Client touches: the client, and layout minus surface position.
    client: *mut wlr::wlr_seat_client,
    offset: (f64, f64),
    start: (f64, f64),
    /// Where and when it was last seen: a held point, once released, catches
    /// the client up to here.
    last: (f64, f64),
    last_time: u32,
    /// A held point's true down time, for the touch-down it sends late.
    hold_time: u32,
    /// The keyboard hold's timer; null once fired or cancelled.
    hold_timer: *mut wl::Source,
    owner: *mut Pointer,
    fired: bool,
    to_top_candidate: bool,
    to_edge_candidate: bool,
    /// Stepped gestures: steps fired so far, signed, so moving back walks
    /// them back (see `step_toward`).
    steps: i32,
    /// Edge strips: -1 left, +1 right. Top edge: nonzero once committed to
    /// the horizontal (brightness) axis.
    edge: i32,
    /// Edge strips: committed to the vertical axis (volume, workspace).
    vlock: bool,
}

impl Point {
    fn new(touch_id: i32, touch: *mut wlr::wlr_touch, kind: Kind, at: (f64, f64)) -> Point {
        Point {
            touch_id,
            touch,
            kind,
            client: ptr::null_mut(),
            offset: (0.0, 0.0),
            start: at,
            last: at,
            last_time: 0,
            hold_time: 0,
            hold_timer: ptr::null_mut(),
            owner: ptr::null_mut(),
            fired: false,
            to_top_candidate: false,
            to_edge_candidate: false,
            steps: 0,
            edge: 0,
            vlock: false,
        }
    }
}

/// Two or three fingers being tracked as one gesture.
#[derive(Default)]
struct Multi {
    /// Promoted: the fingers are the compositor's, no longer the client's.
    active: bool,
    fired: bool,
    count: usize,
    down_count: usize,
    ids: [i32; 3],
    down: [bool; 3],
    start: [(f64, f64); 3],
    now: [(f64, f64); 3],
}

/// The touch half of the pointer state (`cursor::Pointer::touch`).
pub(crate) struct Touch {
    points: Vec<*mut Point>,
    devices: usize,
    multi: Multi,
    /// An undecided two-finger pair: the first finger still a live client
    /// touch (or background candidate), the second held back.
    pending: bool,
    pending_first: *mut Point,
    pending_second: *mut Point,
    /// The last two-finger tap, for matching the second of a double tap.
    last_tap_surface: *mut wlr::wlr_surface,
    last_tap: (f64, f64),
    last_tap_time: u32,
}

impl Default for Touch {
    fn default() -> Self {
        Touch {
            points: Vec::new(),
            devices: 0,
            multi: Multi::default(),
            pending: false,
            pending_first: ptr::null_mut(),
            pending_second: ptr::null_mut(),
            last_tap_surface: ptr::null_mut(),
            last_tap: (0.0, 0.0),
            last_tap_time: 0,
        }
    }
}

pub(crate) unsafe fn listen(cursor: *mut wlr::wlr_cursor, pointer: *mut c_void) {
    let events = &mut (*cursor).events;
    wl::listen(&mut events.touch_down, handle_down, pointer);
    wl::listen(&mut events.touch_motion, handle_motion, pointer);
    wl::listen(&mut events.touch_up, handle_up, pointer);
    wl::listen(&mut events.touch_cancel, handle_cancel, pointer);
    wl::listen(&mut events.touch_frame, handle_frame, pointer);
}

// --- the pure parts --------------------------------------------------------

/// The bottom-edge handle's touch target on an output with box `b`: wider
/// and taller than the handle, upward only from the bottom edge.
fn keyboard_handle_hit(b: &wlr::wlr_box, lx: f64, ly: f64) -> bool {
    let center_x = b.x as f64 + b.width as f64 / 2.0;
    let handle_y = (b.y + b.height - 10) as f64;
    (center_x - 100.0..=center_x + 100.0).contains(&lx)
        && (handle_y - 45.0..=handle_y + 45.0).contains(&ly)
}

/// Which edge strip (x) is in on an output with box `b`: -1 left, 1 right,
/// 0 neither.
fn edge_strip(b: &wlr::wlr_box, lx: f64) -> i32 {
    if lx <= b.x as f64 + EDGE_PX {
        -1
    } else if lx >= (b.x + b.width) as f64 - EDGE_PX {
        1
    } else {
        0
    }
}

/// How many steps (5% of `extent` each) a travel of `delta` is.
fn steps(delta: f64, extent: i32) -> i32 {
    if extent > 0 {
        (delta * 20.0 / extent as f64) as i32
    } else {
        0
    }
}

/// Fingers that moved together far enough to be a swipe: the direction
/// (0 up, 1 down, 2 left, 3 right) their average moved in, when it moved at
/// least 70px and every finger moved at least 35px that way (one moving
/// finger next to a resting one is not a swipe).
fn swipe_direction(start: &[(f64, f64)], now: &[(f64, f64)]) -> Option<u32> {
    let n = start.len() as f64;
    let moved: Vec<(f64, f64)> = start
        .iter()
        .zip(now)
        .map(|(s, c)| (c.0 - s.0, c.1 - s.1))
        .collect();
    let dx = moved.iter().map(|m| m.0).sum::<f64>() / n;
    let dy = moved.iter().map(|m| m.1).sum::<f64>() / n;
    let (direction, distance) = if dx.abs() > dy.abs() {
        (if dx < 0.0 { 2 } else { 3 }, dx.abs())
    } else {
        (if dy < 0.0 { 0 } else { 1 }, dy.abs())
    };
    if distance < SWIPE_PX {
        return None;
    }
    let along = |m: &(f64, f64)| match direction {
        0 => -m.1,
        1 => m.1,
        2 => -m.0,
        _ => m.0,
    };
    moved
        .iter()
        .all(|m| along(m) >= SWIPE_PX / 2.0)
        .then_some(direction)
}

fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

// --- state helpers ---------------------------------------------------------

unsafe fn bound(p: *mut Pointer, trigger: u32) -> bool {
    (*p).gesture_mask & (1 << trigger) != 0
}

unsafe fn fire(p: *mut Pointer, trigger: u32) {
    if !(*p).server.is_null() {
        crate::state::Server::with((*p).server, |server| crate::input::gesture(server, trigger));
    }
}

/// The box of the output at layout (lx, ly), if there is one.
unsafe fn output_box(p: *mut Pointer, lx: f64, ly: f64) -> Option<wlr::wlr_box> {
    let layout = (*p).output_layout;
    if layout.is_null() {
        return None;
    }
    let output = wlr::wlr_output_layout_output_at(layout, lx, ly);
    if output.is_null() {
        return None;
    }
    let mut b = std::mem::MaybeUninit::<wlr::wlr_box>::zeroed();
    wlr::wlr_output_layout_get_box(layout, output, b.as_mut_ptr());
    Some(b.assume_init())
}

/// Where finger `touch_id` is in the layout, if it is down.
pub(crate) unsafe fn layout_position(p: *mut Pointer, touch_id: i32) -> Option<(f64, f64)> {
    let point = find(p, touch_id);
    (!point.is_null()).then(|| (*point).last)
}

unsafe fn find(p: *mut Pointer, touch_id: i32) -> *mut Point {
    (*p).touch
        .points
        .iter()
        .copied()
        .find(|&point| (*point).touch_id == touch_id)
        .unwrap_or(ptr::null_mut())
}

unsafe fn add(p: *mut Pointer, point: Point) -> *mut Point {
    let point = Box::into_raw(Box::new(point));
    (*p).touch.points.push(point);
    point
}

/// Forget a point (its timer, if any, must be gone already).
unsafe fn drop_point(p: *mut Pointer, point: *mut Point) {
    (*p).touch.points.retain(|&other| other != point);
    drop(Box::from_raw(point));
}

unsafe fn cancel_hold_timer(point: *mut Point) {
    wl::remove_source((*point).hold_timer);
    (*point).hold_timer = ptr::null_mut();
}

/// Cancel everything `client` is being sent: a Wayland touch cancel ends
/// the client's whole sequence, not one finger.
///
/// The client may be gone: a touch keeps its `wlr_seat_client`, and wlroots
/// frees that when the app disconnects (it closed or crashed under a finger).
/// Telling it would read freed memory, so only our points go then.
unsafe fn cancel_client(p: *mut Pointer, client: *mut wlr::wlr_seat_client) {
    if client_alive((*p).seat, client) {
        wlr::wlr_seat_touch_notify_cancel((*p).seat, client);
    }
    for point in (*p).touch.points.clone() {
        if (*point).client == client {
            drop_point(p, point);
        }
    }
}

/// Whether `client` is still one of the seat's clients. Pointers are only
/// compared, never followed: a freed one is just absent. (A new client that
/// landed at the same address would count as alive, and get a cancel it can
/// shrug off — harmless.)
unsafe fn client_alive(seat: *mut wlr::wlr_seat, client: *mut wlr::wlr_seat_client) -> bool {
    let link = std::mem::offset_of!(wlr::wlr_seat_client, link);
    wl::items::<wlr::wlr_seat_client>(&mut (*seat).clients, link).contains(&client)
}

/// End every touch in progress (the screen locked): clients are told, held
/// and gesture points forgotten.
pub(crate) unsafe fn cancel_all(p: *mut Pointer) {
    multi_reset(p);
    // The pending pair's points go with the rest.
    let touch = &mut (*p).touch;
    touch.pending = false;
    touch.pending_first = ptr::null_mut();
    touch.pending_second = ptr::null_mut();
    while let Some(&point) = (*p).touch.points.first() {
        if (*point).client.is_null() {
            cancel_hold_timer(point);
            drop_point(p, point);
        } else {
            cancel_client(p, (*point).client);
        }
    }
}

/// Send a held point's touch-down at last (at where and when it really
/// landed), then catch the client up to where the finger is now: it becomes
/// an ordinary client touch. Left as it was when nothing is under where it
/// landed (the keyboard was hidden meanwhile). Its timer must be gone.
unsafe fn release_hold(p: *mut Pointer, point: *mut Point) {
    let pt = &mut *point;
    let Some((surface, sx, sy)) = surface_at(p, pt.start.0, pt.start.1) else {
        return;
    };
    focus_surface(p, surface);
    let seat = (*p).seat;
    wlr::wlr_seat_touch_notify_down(seat, surface, pt.hold_time, pt.touch_id, sx, sy);
    let seat_point = wlr::wlr_seat_touch_get_point(seat, pt.touch_id);
    if seat_point.is_null() {
        return;
    }
    pt.client = (*seat_point).client;
    pt.offset = (pt.start.0 - sx, pt.start.1 - sy);
    pt.kind = Kind::Client;
    if pt.last != pt.start {
        wlr::wlr_seat_touch_notify_motion(
            seat,
            pt.last_time,
            pt.touch_id,
            pt.last.0 - pt.offset.0,
            pt.last.1 - pt.offset.1,
        );
    }
}

/// The keyboard hold ran out without a swipe or a lift: it was a keypress.
unsafe extern "C" fn handle_hold_timeout(userdata: *mut c_void, _source: *mut c_void) {
    let point = userdata as *mut Point;
    cancel_hold_timer(point);
    release_hold((*point).owner, point);
}

/// Fire triggers until the point's steps reach `target` (within ±20): up
/// with `increase`, down with `decrease`. Moving back mid-swipe undoes
/// steps with the paired trigger, so one touch can dial back and forth.
unsafe fn step_toward(
    p: *mut Pointer,
    point: *mut Point,
    target: i32,
    increase: u32,
    decrease: u32,
) {
    let target = target.clamp(-20, 20);
    while (*point).steps < target {
        (*point).steps += 1;
        if bound(p, increase) {
            fire(p, increase);
        }
    }
    while (*point).steps > target {
        (*point).steps -= 1;
        if bound(p, decrease) {
            fire(p, decrease);
        }
    }
}

// --- multi-finger ----------------------------------------------------------

/// Two/three-finger swipes (8-15) or the double tap (16) are bound.
unsafe fn multi_enabled(p: *mut Pointer) -> bool {
    (*p).gesture_mask & 0x1ff00 != 0
}

unsafe fn multi_index(p: *mut Pointer, touch_id: i32) -> Option<usize> {
    let m = &(*p).touch.multi;
    (0..m.count).find(|&i| m.down[i] && m.ids[i] == touch_id)
}

unsafe fn multi_reset(p: *mut Pointer) {
    let m = &mut (*p).touch.multi;
    m.active = false;
    m.fired = false;
    m.count = 0;
    m.down_count = 0;
}

unsafe fn multi_add(p: *mut Pointer, touch_id: i32, at: (f64, f64)) {
    let m = &mut (*p).touch.multi;
    if m.count >= 3 {
        return;
    }
    let i = m.count;
    m.count += 1;
    m.ids[i] = touch_id;
    m.down[i] = true;
    m.start[i] = at;
    m.now[i] = at;
    m.down_count += 1;
}

/// A second finger joins one live touch: leave the first alone and hold the
/// second back until motion decides (`pending_motion`).
unsafe fn pending_begin(
    p: *mut Pointer,
    first: *mut Point,
    e: &wlr::wlr_touch_down_event,
    at: (f64, f64),
) {
    let mut second = Point::new(e.touch_id, e.touch, Kind::PendingSecond, at);
    second.hold_time = e.time_msec;
    second.last_time = e.time_msec;
    let second = add(p, second);
    multi_reset(p);
    let touch = &mut (*p).touch;
    touch.pending = true;
    touch.pending_first = first;
    touch.pending_second = second;
    multi_add(p, (*first).touch_id, (*first).start);
    multi_add(p, e.touch_id, at);
}

/// The pending pair is the compositor's: cancel the first finger for its
/// client, drop the held second (never sent), track both as a gesture.
///
/// Either half may be gone already: when one finger of the pair lifts, its
/// point is dropped and nulled here, but the pair stays pending until both
/// are up, so a third finger can still arrive and promote it.
unsafe fn promote_to_active(p: *mut Pointer) {
    let first = (*p).touch.pending_first;
    let second = (*p).touch.pending_second;
    if !first.is_null() {
        if (*first).client.is_null() {
            drop_point(p, first);
        } else {
            cancel_client(p, (*first).client);
        }
    }
    if !second.is_null() {
        drop_point(p, second);
    }
    let touch = &mut (*p).touch;
    touch.pending_first = ptr::null_mut();
    touch.pending_second = ptr::null_mut();
    touch.pending = false;
    touch.multi.active = true;
}

/// Give up on the pending pair without deciding, leaving the first finger's
/// client touch as it is (its own up or cancel is the caller's).
unsafe fn pending_abandon(p: *mut Pointer) {
    let second = (*p).touch.pending_second;
    if !second.is_null() {
        drop_point(p, second);
    }
    let touch = &mut (*p).touch;
    touch.pending_first = ptr::null_mut();
    touch.pending_second = ptr::null_mut();
    touch.pending = false;
    multi_reset(p);
}

/// Look at the pending pair again after a finger moved: a pinch (their
/// separation changed by PINCH_PX) gives the held second finger to the
/// client, so the app's own pinch-to-zoom takes over; a swipe makes them the
/// compositor's; anything else keeps waiting.
unsafe fn pending_motion(p: *mut Pointer) {
    let m = &(*p).touch.multi;
    if m.down_count != m.count || m.count != 2 {
        return;
    }
    let (start, now) = (m.start, m.now);
    if (distance(now[0], now[1]) - distance(start[0], start[1])).abs() >= PINCH_PX {
        let second = (*p).touch.pending_second;
        let touch = &mut (*p).touch;
        touch.pending_first = ptr::null_mut();
        touch.pending_second = ptr::null_mut();
        touch.pending = false;
        multi_reset(p);
        release_hold(p, second);
        return;
    }
    let Some(direction) = swipe_direction(&start[..2], &now[..2]) else {
        return;
    };
    let trigger = TWO_UP + direction;
    if !bound(p, trigger) {
        return;
    }
    promote_to_active(p);
    (*p).touch.multi.fired = true;
    fire(p, trigger);
}

/// A finger of a compositor-owned two/three-finger touch moved: fire its
/// swipe, once.
unsafe fn multi_motion(p: *mut Pointer, touch_id: i32, at: (f64, f64)) {
    let Some(i) = multi_index(p, touch_id) else {
        return;
    };
    let m = &mut (*p).touch.multi;
    m.now[i] = at;
    if m.fired || m.down_count != m.count || !(m.count == 2 || m.count == 3) {
        return;
    }
    let n = m.count;
    let Some(direction) = swipe_direction(&m.start[..n], &m.now[..n]) else {
        return;
    };
    let trigger = if n == 2 { TWO_UP } else { THREE_UP } + direction;
    if !bound(p, trigger) {
        return;
    }
    (*p).touch.multi.fired = true;
    fire(p, trigger);
}

/// A two-finger touch fully lifted: if neither finger moved and no swipe
/// fired, it was a tap; a second one soon after in about the same place on
/// the same window is the double tap. Checked afterwards, since a tap gives
/// no signal while it happens. Neither tap reaches the client.
unsafe fn tap_check(p: *mut Pointer, time: u32) {
    let m = &(*p).touch.multi;
    if m.fired || m.count != 2 || !bound(p, DOUBLE_TAP) || (*p).server.is_null() {
        return;
    }
    if (0..2).any(|i| distance(m.start[i], m.now[i]) > TAP_DRAG_PX) {
        return;
    }
    let at = (
        (m.now[0].0 + m.now[1].0) / 2.0,
        (m.now[0].1 + m.now[1].1) / 2.0,
    );
    let Some((surface, ..)) = surface_at(p, at.0, at.1) else {
        return;
    };
    let root = wlr::wlr_surface_get_root_surface(surface);
    let touch = &mut (*p).touch;
    let matched = touch.last_tap_surface == root
        && time.wrapping_sub(touch.last_tap_time) <= DOUBLE_TAP_MS
        && distance(at, touch.last_tap) <= DOUBLE_TAP_PX;
    if matched {
        // Used up: a third tap starts a new pair.
        touch.last_tap_surface = ptr::null_mut();
        crate::state::Server::with((*p).server, |server| crate::input::double_tap(server, root));
    } else {
        touch.last_tap_surface = root;
        touch.last_tap = at;
        touch.last_tap_time = time;
    }
}

// --- events ----------------------------------------------------------------

unsafe fn layout_coords(p: *mut Pointer, touch: *mut wlr::wlr_touch, x: f64, y: f64) -> (f64, f64) {
    let (mut lx, mut ly) = (0.0, 0.0);
    wlr::wlr_cursor_absolute_to_layout_coords(
        (*p).cursor,
        &mut (*touch).base,
        x,
        y,
        &mut lx,
        &mut ly,
    );
    (lx, ly)
}

unsafe extern "C" fn handle_down(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_touch_down_event);
    if !find(p, e.touch_id).is_null() {
        eprintln!("0xin: duplicate touch ID {} ignored", e.touch_id);
        return;
    }
    let at = layout_coords(p, e.touch, e.x, e.y);
    let (lx, ly) = at;
    if (*p).touch.multi.active {
        multi_add(p, e.touch_id, at);
        return;
    }
    if (*p).touch.pending {
        // A third finger before the pair was decided: a three-finger
        // gesture, not a pinch.
        promote_to_active(p);
        multi_add(p, e.touch_id, at);
        return;
    }
    if multi_enabled(p) {
        let candidates: Vec<*mut Point> = (*p)
            .touch
            .points
            .iter()
            .copied()
            .filter(|&point| matches!((*point).kind, Kind::Client | Kind::Background))
            .collect();
        if let [first] = candidates[..] {
            pending_begin(p, first, e, at);
            return;
        }
    }
    let mask = (*p).gesture_mask;
    let output = output_box(p, lx, ly);
    // The bottom handle, while the keyboard is hidden.
    if !(*p).keyboard_visible
        && mask & (1 << BOTTOM_UP) != 0
        && output.is_some_and(|b| keyboard_handle_hit(&b, lx, ly))
    {
        add(p, Point::new(e.touch_id, e.touch, Kind::KeyboardHandle, at));
        return;
    }
    if mask & (1 << TOP_RIGHT | 1 << TOP_LEFT | 1 << TOP_DOWN) != 0
        && output.is_some_and(|b| ly <= b.y as f64 + EDGE_PX)
    {
        add(p, Point::new(e.touch_id, e.touch, Kind::Top, at));
        return;
    }
    let edge = output.map_or(0, |b| edge_strip_for(p, &b, lx, ly));
    if edge != 0 {
        let mut point = Point::new(e.touch_id, e.touch, Kind::Edge, at);
        point.edge = edge;
        add(p, point);
        return;
    }
    let Some((surface, sx, sy)) = surface_at(p, lx, ly) else {
        if multi_enabled(p) {
            add(p, Point::new(e.touch_id, e.touch, Kind::Background, at));
        }
        return;
    };
    // A touch on the visible keyboard is a keypress or the start of a swipe
    // down to hide it. Sent straight on, the keyboard would type before we
    // know which, and a later cancel can't take a typed character back: hold
    // it for a moment instead.
    if (*p).keyboard_visible
        && mask & (1 << BOTTOM_DOWN) != 0
        && output.is_some_and(|b| ly >= (b.y + b.height - (*p).keyboard_height) as f64)
    {
        let mut point = Point::new(e.touch_id, e.touch, Kind::KeyboardHold, at);
        point.owner = p;
        point.hold_time = e.time_msec;
        point.last_time = e.time_msec;
        let point = add(p, point);
        (*point).hold_timer = wl::add_timer(
            (*p).event_loop,
            KEYBOARD_HOLD_MS,
            handle_hold_timeout,
            point as *mut c_void,
        );
        return;
    }
    focus_surface(p, surface);
    let seat = (*p).seat;
    wlr::wlr_seat_touch_notify_down(seat, surface, e.time_msec, e.touch_id, sx, sy);
    let seat_point = wlr::wlr_seat_touch_get_point(seat, e.touch_id);
    if seat_point.is_null() {
        return;
    }
    let mut point = Point::new(e.touch_id, e.touch, Kind::Client, at);
    point.offset = (lx - sx, ly - sy);
    point.client = (*seat_point).client;
    if let Some(b) = output {
        // Far enough from the edges to travel to them.
        point.to_top_candidate = mask & (1 << TO_TOP) != 0 && ly >= b.y as f64 + SWIPE_PX;
        point.to_edge_candidate = mask & (1 << TO_LEFT | 1 << TO_RIGHT) != 0
            && lx >= b.x as f64 + SWIPE_PX
            && lx <= (b.x + b.width) as f64 - SWIPE_PX;
    }
    add(p, point);
}

/// The edge strip a touch at (lx, ly) starts in, when a gesture there is
/// bound: -1 left, 1 right, 0 none. A vertical pair (volume left, workspace
/// right) claims its strip even if that side's swipe-in isn't bound. Not
/// over the visible keyboard: its edge keys (Tab, Backspace, Return) are its.
unsafe fn edge_strip_for(p: *mut Pointer, b: &wlr::wlr_box, lx: f64, ly: f64) -> i32 {
    let mask = (*p).gesture_mask;
    let left = 1 << EDGE_LEFT_IN | 1 << EDGE_LEFT_UP | 1 << EDGE_LEFT_DOWN;
    let right = 1 << EDGE_RIGHT_IN | 1 << EDGE_RIGHT_UP | 1 << EDGE_RIGHT_DOWN;
    if mask & (left | right) == 0 {
        return 0;
    }
    if (*p).keyboard_visible && ly >= (b.y + b.height - (*p).keyboard_height) as f64 {
        return 0;
    }
    match edge_strip(b, lx) {
        -1 if mask & left != 0 => -1,
        1 if mask & right != 0 => 1,
        _ => 0,
    }
}

unsafe extern "C" fn handle_motion(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_touch_motion_event);
    if (*p).touch.multi.active && multi_index(p, e.touch_id).is_some() {
        let at = layout_coords(p, e.touch, e.x, e.y);
        multi_motion(p, e.touch_id, at);
        return;
    }
    let point = find(p, e.touch_id);
    if point.is_null() {
        return;
    }
    let at = layout_coords(p, e.touch, e.x, e.y);
    let (lx, ly) = at;
    // Carrying a drag (`dnd`), the finger is for nothing else.
    if crate::dnd::touch_moved(p, e.touch_id, e.time_msec, lx, ly) {
        (*point).last = at;
        return;
    }
    let mask = (*p).gesture_mask;
    match (*point).kind {
        Kind::KeyboardHold => {
            (*point).last = at;
            (*point).last_time = e.time_msec;
            // Travel down alone commits: the keyboard is only ~125px tall.
            // It was never sent to a client, so there is nothing to cancel.
            if output_box(p, lx, ly).is_some() && ly - (*point).start.1 >= 45.0 {
                cancel_hold_timer(point);
                fire(p, BOTTOM_DOWN);
                drop_point(p, point);
            }
            return;
        }
        Kind::PendingSecond => {
            // Never sent from here: a swipe frees it, a pinch sends it
            // (release_hold), and undecided it stays held.
            (*point).last = at;
            (*point).last_time = e.time_msec;
            if let Some(i) = multi_index(p, e.touch_id) {
                (*p).touch.multi.now[i] = at;
                pending_motion(p);
            }
            return;
        }
        _ => {}
    }
    let start = (*point).start;
    if (*point).to_top_candidate {
        if let Some(b) = output_box(p, lx, ly) {
            if start.1 - ly >= SWIPE_PX && ly <= b.y as f64 + EDGE_PX {
                edge_swipe(p, point, TO_TOP);
                return;
            }
        }
    }
    if (*point).to_edge_candidate {
        if let Some(b) = output_box(p, lx, ly) {
            let dx = lx - start.0;
            let left = dx <= -SWIPE_PX && lx <= b.x as f64 + EDGE_PX && mask & (1 << TO_LEFT) != 0;
            let right = dx >= SWIPE_PX
                && lx >= (b.x + b.width) as f64 - EDGE_PX
                && mask & (1 << TO_RIGHT) != 0;
            if left || right {
                edge_swipe(p, point, if left { TO_LEFT } else { TO_RIGHT });
                return;
            }
        }
    }
    let (dx, dy) = (lx - start.0, ly - start.1);
    match (*point).kind {
        Kind::KeyboardHandle => {
            if !(*point).fired && dy <= -60.0 {
                (*point).fired = true;
                fire(p, BOTTOM_UP);
            }
            return;
        }
        Kind::Edge => {
            // Along the edge (volume left, workspace steps right) once it has
            // moved deliberately that way; that axis is then kept, though
            // direction along it stays free (step_toward).
            let edge = (*point).edge;
            let vertical = if edge == -1 {
                1 << EDGE_LEFT_UP | 1 << EDGE_LEFT_DOWN
            } else {
                1 << EDGE_RIGHT_UP | 1 << EDGE_RIGHT_DOWN
            };
            if mask & vertical != 0 && !(*point).vlock && dy.abs() >= 30.0 && dy.abs() > dx.abs() {
                (*point).vlock = true;
            }
            if (*point).vlock {
                if let Some(b) = output_box(p, lx, ly) {
                    // Down is positive, matching the *-down triggers.
                    let (down, up) = if edge == -1 {
                        (EDGE_LEFT_DOWN, EDGE_LEFT_UP)
                    } else {
                        (EDGE_RIGHT_DOWN, EDGE_RIGHT_UP)
                    };
                    step_toward(p, point, steps(dy, b.height), down, up);
                }
                return;
            }
            // In from the edge: back (left) or forward (right). Inward is
            // positive, so moving back out, even past the start, fires the
            // other one: one touch can dial between the two.
            if let Some(b) = output_box(p, lx, ly) {
                let inward = if edge == -1 { dx } else { -dx };
                let (inwards, outwards) = if edge == -1 {
                    (EDGE_LEFT_IN, EDGE_RIGHT_IN)
                } else {
                    (EDGE_RIGHT_IN, EDGE_LEFT_IN)
                };
                step_toward(p, point, steps(inward, b.width), inwards, outwards);
            }
            return;
        }
        Kind::Top => {
            // Along the top (brightness) once it has moved that way; right is
            // up, and moving back steps back down.
            if (*point).edge == 0 && dx.abs() >= 30.0 && dx.abs() > dy.abs() {
                (*point).edge = 1;
            }
            if (*point).edge != 0 {
                if let Some(b) = output_box(p, lx, ly) {
                    step_toward(p, point, steps(dx, b.width), TOP_RIGHT, TOP_LEFT);
                }
                return;
            }
            if !(*point).fired && dy >= SWIPE_PX && mask & (1 << TOP_DOWN) != 0 {
                (*point).fired = true;
                fire(p, TOP_DOWN);
            }
            return;
        }
        _ => {}
    }
    // The first finger of an undecided pair is still an ordinary client
    // touch, but also feeds the pair's classification; a swipe makes it the
    // compositor's (and frees it).
    if (*p).touch.pending && (*p).touch.pending_first == point {
        if let Some(i) = multi_index(p, e.touch_id) {
            (*p).touch.multi.now[i] = at;
            pending_motion(p);
            if (*p).touch.multi.active {
                return;
            }
        }
    }
    (*point).last = at;
    let offset = (*point).offset;
    wlr::wlr_seat_touch_notify_motion(
        (*p).seat,
        e.time_msec,
        e.touch_id,
        lx - offset.0,
        ly - offset.1,
    );
}

/// A client touch became an edge swipe: the client's sequence is cancelled
/// and the trigger fires.
unsafe fn edge_swipe(p: *mut Pointer, point: *mut Point, trigger: u32) {
    let client = (*point).client;
    if (*p).touch.pending_first == point {
        pending_abandon(p);
    }
    cancel_client(p, client);
    fire(p, trigger);
}

unsafe extern "C" fn handle_up(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_touch_up_event);
    if (*p).touch.multi.active {
        if let Some(i) = multi_index(p, e.touch_id) {
            let m = &mut (*p).touch.multi;
            m.down[i] = false;
            m.down_count -= 1;
            if m.down_count == 0 {
                tap_check(p, e.time_msec);
                multi_reset(p);
            }
            return;
        }
    }
    if (*p).touch.pending {
        if let Some(i) = multi_index(p, e.touch_id) {
            let m = &mut (*p).touch.multi;
            m.down[i] = false;
            m.down_count -= 1;
            let (first, second) = ((*p).touch.pending_first, (*p).touch.pending_second);
            if !first.is_null() && (*first).touch_id == e.touch_id {
                // A live client touch all along: it gets its own up.
                wlr::wlr_seat_touch_notify_up((*p).seat, e.time_msec, e.touch_id);
                drop_point(p, first);
                (*p).touch.pending_first = ptr::null_mut();
            } else if !second.is_null() && (*second).touch_id == e.touch_id {
                // Never sent: nothing to tell anyone.
                drop_point(p, second);
                (*p).touch.pending_second = ptr::null_mut();
            }
            // Only once both are up (fingers never lift at quite the same
            // moment, and acting on the first would skip the tap check).
            // Both up without a swipe or a pinch: maybe a two-finger tap.
            if (*p).touch.multi.down_count == 0 {
                tap_check(p, e.time_msec);
                (*p).touch.pending = false;
                multi_reset(p);
            }
            return;
        }
    }
    let point = find(p, e.touch_id);
    if point.is_null() {
        return;
    }
    if (*point).kind == Kind::KeyboardHold {
        // Lifted before the hold ran out or a swipe: a quick tap. Send the
        // held-back down, and (if it found a surface) the up after it.
        cancel_hold_timer(point);
        release_hold(p, point);
    }
    if (*point).kind == Kind::Client {
        crate::dnd::touch_lifting(p, e.touch_id);
        wlr::wlr_seat_touch_notify_up((*p).seat, e.time_msec, e.touch_id);
    }
    drop_point(p, point);
}

unsafe extern "C" fn handle_cancel(userdata: *mut c_void, data: *mut c_void) {
    let p = userdata as *mut Pointer;
    let e = &*(data as *mut wlr::wlr_touch_cancel_event);
    if (*p).touch.multi.active && multi_index(p, e.touch_id).is_some() {
        multi_reset(p);
        return;
    }
    if (*p).touch.pending && multi_index(p, e.touch_id).is_some() {
        let first = (*p).touch.pending_first;
        if !first.is_null() && (*first).touch_id == e.touch_id {
            // The first finger has a real seat touch: stop tracking the
            // pair, then cancel it like any client touch.
            let client = (*first).client;
            pending_abandon(p);
            if !client.is_null() {
                cancel_client(p, client);
            }
        } else {
            // The second was never sent.
            pending_abandon(p);
        }
        return;
    }
    let seat_point = wlr::wlr_seat_touch_get_point((*p).seat, e.touch_id);
    if seat_point.is_null() {
        let point = find(p, e.touch_id);
        if !point.is_null() && (*point).kind != Kind::Client {
            cancel_hold_timer(point);
            drop_point(p, point);
        }
        return;
    }
    cancel_client(p, (*seat_point).client);
}

unsafe extern "C" fn handle_frame(userdata: *mut c_void, _data: *mut c_void) {
    wlr::wlr_seat_touch_notify_frame((*(userdata as *mut Pointer)).seat);
}

/// One touchscreen.
struct Device {
    pointer: *mut Pointer,
    device: *mut wlr::wlr_input_device,
    touch: *mut wlr::wlr_touch,
}

/// Start using a touchscreen.
pub(crate) unsafe fn add_device(cursor: *mut wlr::wlr_cursor, device: *mut wlr::wlr_input_device) {
    let p = crate::cursor::pointer(cursor);
    let td = Box::into_raw(Box::new(Device {
        pointer: p,
        device,
        touch: wlr::wlr_touch_from_input_device(device),
    }));
    wl::listen_once(
        &mut (*device).events.destroy,
        handle_device_destroy,
        td as *mut c_void,
    );
    wlr::wlr_cursor_attach_input_device(cursor, device);
    // With exactly one output (the phone), map the touchscreen to it: that
    // is what makes touch positions follow the output's rotation. Unmapped,
    // wlroots scales raw touch positions against the whole layout, which
    // ignores rotation. Desktops with several outputs stay unmapped.
    let layout = (*p).output_layout;
    if !layout.is_null() {
        let link = std::mem::offset_of!(wlr::wlr_output_layout_output, link);
        let outputs = wl::items::<wlr::wlr_output_layout_output>(&mut (*layout).outputs, link);
        if let [only] = outputs[..] {
            wlr::wlr_cursor_map_input_to_output(cursor, device, (*only).output);
        }
    }
    (*p).touch.devices += 1;
    let seat = (*p).seat;
    wlr::wlr_seat_set_capabilities(
        seat,
        (*seat).capabilities | wlr::wl_seat_capability_WL_SEAT_CAPABILITY_TOUCH,
    );
    eprintln!("0xin: touch attached");
}

/// A touchscreen went away, maybe mid-gesture and without a cancel first
/// (notably while the session is paused): end its touches.
unsafe extern "C" fn handle_device_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let td = Box::from_raw(userdata as *mut Device);
    let p = td.pointer;
    // The pair's points are freed below with the rest.
    multi_reset(p);
    let touch = &mut (*p).touch;
    touch.pending = false;
    touch.pending_first = ptr::null_mut();
    touch.pending_second = ptr::null_mut();
    // Cancel each client once; that drops all of its points, even another
    // device's.
    while let Some(client) = (*p)
        .touch
        .points
        .iter()
        .find(|&&point| (*point).touch == td.touch && (*point).kind == Kind::Client)
        .map(|&point| (*point).client)
    {
        cancel_client(p, client);
    }
    for point in (*p).touch.points.clone() {
        if (*point).touch == td.touch && (*point).kind != Kind::Client {
            cancel_hold_timer(point);
            drop_point(p, point);
        }
    }
    wlr::wlr_cursor_detach_input_device((*p).cursor, td.device);
    let touch = &mut (*p).touch;
    touch.devices = touch.devices.saturating_sub(1);
    if touch.devices == 0 {
        let seat = (*p).seat;
        wlr::wlr_seat_set_capabilities(
            seat,
            (*seat).capabilities & !wlr::wl_seat_capability_WL_SEAT_CAPABILITY_TOUCH,
        );
    }
    eprintln!("0xin: touch removed");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output() -> wlr::wlr_box {
        wlr::wlr_box {
            x: 0,
            y: 0,
            width: 1080,
            height: 2400,
        }
    }

    #[test]
    fn swipes_need_every_finger() {
        let start = [(100.0, 500.0), (300.0, 500.0)];
        assert_eq!(
            swipe_direction(&start, &[(100.0, 420.0), (300.0, 420.0)]),
            Some(0)
        );
        assert_eq!(
            swipe_direction(&start, &[(100.0, 580.0), (300.0, 580.0)]),
            Some(1)
        );
        assert_eq!(
            swipe_direction(&start, &[(20.0, 500.0), (220.0, 500.0)]),
            Some(2)
        );
        assert_eq!(
            swipe_direction(&start, &[(180.0, 510.0), (380.0, 490.0)]),
            Some(3)
        );
        // Not far enough on average.
        assert_eq!(
            swipe_direction(&start, &[(100.0, 440.0), (300.0, 440.0)]),
            None
        );
        // One finger did all the moving: 70 on average, but one moved 0.
        assert_eq!(
            swipe_direction(&start, &[(100.0, 360.0), (300.0, 500.0)]),
            None
        );
        // Three fingers, all up.
        let three = [(100.0, 500.0), (300.0, 500.0), (500.0, 500.0)];
        assert_eq!(
            swipe_direction(&three, &[(100.0, 400.0), (300.0, 410.0), (500.0, 420.0)]),
            Some(0)
        );
    }

    #[test]
    fn steps_are_five_percent_toward_zero() {
        assert_eq!(steps(0.0, 2400), 0);
        assert_eq!(steps(119.0, 2400), 0);
        assert_eq!(steps(120.0, 2400), 1);
        assert_eq!(steps(-121.0, 2400), -1);
        assert_eq!(steps(2400.0, 2400), 20);
        assert_eq!(steps(50.0, 0), 0);
    }

    #[test]
    fn handle_and_edge_zones() {
        let b = output();
        // The handle: 200px wide around the middle, 45px either side of
        // 10px above the bottom.
        assert!(keyboard_handle_hit(&b, 540.0, 2390.0));
        assert!(keyboard_handle_hit(&b, 440.0, 2345.0));
        assert!(!keyboard_handle_hit(&b, 439.0, 2390.0));
        assert!(!keyboard_handle_hit(&b, 540.0, 2344.0));
        assert_eq!(edge_strip(&b, 28.0), -1);
        assert_eq!(edge_strip(&b, 29.0), 0);
        assert_eq!(edge_strip(&b, 1052.0), 1);
        assert_eq!(edge_strip(&b, 1051.0), 0);
    }
}
