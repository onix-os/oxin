//! Long-lived compositor state: the structs shared across every module.

use crate::config::Action;
use crate::config::Config;
use crate::layout::Node;
use crate::lua::link::LuaLink;
use crate::wlr;
use std::collections::{BTreeMap, HashMap};
use std::ops::{Index, IndexMut};
use std::os::fd::OwnedFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

/// Highest workspace number a config may name (1-based). Workspaces are made
/// on demand, so this is only a bound on the number, not on how many exist —
/// the same 32-bit limit Hyprland puts on workspace IDs.
pub(crate) const MAX_WORKSPACE: usize = i32::MAX as usize;
/// Special workspaces are numbered from here up, out of reach of any number
/// a user can type.
pub(crate) const SPECIAL_BASE: usize = MAX_WORKSPACE + 1;

/// What an active pointer grab is doing to the grabbed floating window
/// (Mod+left-drag moves, Mod+right-drag resizes).
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum GrabMode {
    None,
    /// Mod+left-drag of a floating window: it follows the cursor.
    Move,
    /// Mod+right-drag of a floating window: its size follows the cursor.
    Resize,
    /// Mod+left-drag of a tiled window: it stays put while a preview shows
    /// where it would be dropped (`crate::tile_drag`).
    TileMove,
    /// Mod+right-drag of a tiled window: its edges follow the mouse
    /// (`crate::tile_resize`).
    TileResize,
}

/// Which of a tiled window's edges a Mod+right-drag moves — at most one per
/// axis — and where each divider was when the drag began, so it can follow
/// the mouse from there.
#[derive(Clone, Copy, Default)]
pub(crate) struct TileResizeGrab {
    pub(crate) x: Option<(crate::config::Direction, i32)>,
    pub(crate) y: Option<(crate::config::Direction, i32)>,
}

/// How many frames to force-repaint after an output comes up or the VT resumes.
pub(crate) const REPAINT_FRAMES: u32 = 3;

/// Long-lived compositor state. A pointer to it is the `userdata` of most
/// wlroots listeners (`wl::listen`), so each handler can reach it — through
/// `Server::enter`, never by dereferencing the pointer itself.
pub(crate) struct Server {
    pub(crate) display: *mut wlr::wl_display,
    /// The login session (DRM/libseat); NULL when running nested. Used for VT
    /// switching.
    pub(crate) session: *mut wlr::wlr_session,
    pub(crate) scene: *mut wlr::wlr_scene,
    pub(crate) output_layout: *mut wlr::wlr_output_layout,
    pub(crate) scene_layout: *mut wlr::wlr_scene_output_layout,
    pub(crate) seat: *mut wlr::wlr_seat,
    pub(crate) cursor: *mut wlr::wlr_cursor,
    pub(crate) renderer: *mut wlr::wlr_renderer,
    pub(crate) allocator: *mut wlr::wlr_allocator,
    /// 0xin's own renderer, which draws output frames (`crate::render`) —
    /// and rounds window corners as it does.
    pub(crate) own_render: crate::render::OwnRenderer,
    /// Ordered scene trees for z-layering. Creation order is paint order
    /// (later = on top): the config background, then layer-shell background,
    /// bottom, app windows (normal), layer-shell top, then overlay.
    pub(crate) tree_bg_fallback: *mut wlr::wlr_scene_tree,
    pub(crate) tree_layer_bg: *mut wlr::wlr_scene_tree,
    pub(crate) tree_layer_bottom: *mut wlr::wlr_scene_tree,
    pub(crate) tree_normal: *mut wlr::wlr_scene_tree,
    /// Floating windows: above tiled windows but below layer-shell top (bars
    /// stay visible over them). Windows are reparented in and out as they
    /// float/tile.
    pub(crate) tree_floating: *mut wlr::wlr_scene_tree,
    pub(crate) tree_layer_top: *mut wlr::wlr_scene_tree,
    /// Fullscreen windows: above layer-shell top (covers bars) but below
    /// overlay (lock screens stay on top). Windows are reparented in and
    /// out of here as they enter/leave fullscreen.
    pub(crate) tree_fullscreen: *mut wlr::wlr_scene_tree,
    /// Special workspaces (`crate::workspaces`), over everything their output
    /// shows, fullscreen windows included, but under overlay: first each
    /// output's dim rect, then their tiled and floating windows, then the
    /// bars (layer-shell top) of each output whose special workspace is open,
    /// so they can still be used there (`tree_special_top`), then their
    /// fullscreen windows, which cover those bars as any fullscreen window
    /// does.
    pub(crate) tree_special_dim: *mut wlr::wlr_scene_tree,
    pub(crate) tree_special_normal: *mut wlr::wlr_scene_tree,
    pub(crate) tree_special_floating: *mut wlr::wlr_scene_tree,
    pub(crate) tree_special_top: *mut wlr::wlr_scene_tree,
    pub(crate) tree_special_fullscreen: *mut wlr::wlr_scene_tree,
    /// X11 apps' menus, tooltips and dropdowns (override-redirect windows,
    /// `crate::xwayland`): over any window they open from, a fullscreen
    /// one's included, under overlay.
    pub(crate) tree_x11_popups: *mut wlr::wlr_scene_tree,
    pub(crate) tree_layer_overlay: *mut wlr::wlr_scene_tree,
    pub(crate) tree_session_lock: *mut wlr::wlr_scene_tree,
    /// Layer-shell surfaces (bars, panels, wallpaper) from any output.
    pub(crate) layers: Vec<*mut LayerSurface>,
    pub(crate) lock_surfaces: Vec<*mut LockSurface>,
    pub(crate) locked: bool,
    pub(crate) active_lock: *mut wlr::wlr_session_lock_v1,
    pub(crate) lock_new_surface_listener: *mut crate::wl::Listener,
    pub(crate) lock_unlock_listener: *mut crate::wl::Listener,
    pub(crate) lock_destroy_listener: *mut crate::wl::Listener,
    /// The workspaces that exist (see `Workspaces`); each belongs to one
    /// output and is shown on at most that one.
    pub(crate) workspaces: Workspaces,
    /// The workspace each disconnected output was showing, by connector name,
    /// so plugging the same monitor back in shows it again. An entry goes
    /// when its workspace stops existing (`workspaces::prune`).
    pub(crate) remembered_workspace: HashMap<String, usize>,
    /// Connected outputs (monitors), each displaying one workspace.
    pub(crate) outputs: Vec<Output>,
    /// User configuration: modifier, gap, background, keybindings.
    pub(crate) config: Config,
    /// Pointers to the Lua VM and its registry, both `main` locals. Null when
    /// no Lua config is in use; see `lua::link` for why they live outside
    /// `Server` rather than as fields.
    pub(crate) lua: LuaLink,
    pub(crate) event_loop: *mut wlr::wl_event_loop,
    /// The backend, for `0xinctl headless-output` (adding and removing
    /// outputs on the headless backend, to test monitor hotplug).
    pub(crate) backend: *mut wlr::wlr_backend,
    pub(crate) hold_source: *mut crate::wl::Source,
    pub(crate) held_keysym: u32,
    pub(crate) held_modifiers: u32,
    pub(crate) held_action: Option<Action>,
    /// Nonblocking local IPC endpoint used by 0xinctl.
    pub(crate) control_listener: Option<UnixListener>,
    pub(crate) control_path: Option<PathBuf>,
    /// Push-event endpoint (`0xinctl events`): one line per state change to
    /// every connected subscriber, as opposed to `control_listener`'s
    /// one-shot request/response.
    pub(crate) event_listener: Option<UnixListener>,
    pub(crate) event_path: Option<PathBuf>,
    pub(crate) event_subscribers: Vec<UnixStream>,
    /// inotify fd watching the config's directories for live reload (Stage
    /// 31); `None` if the watcher could not be set up.
    pub(crate) watch_fd: Option<OwnedFd>,
    /// Pending debounce timer for a reload the watcher saw coming, or null.
    pub(crate) watch_timer: *mut crate::wl::Source,
    /// The thread that decodes wallpapers, and which request is the newest.
    pub(crate) wallpaper: crate::wallpaper::Loader,
    /// How monitors sit now: the config's `monitor_layout` until switched
    /// (`monitors::switch`), and again when a reload changes the setting.
    pub(crate) monitor_layout: crate::config::MonitorLayout,
    pub(crate) keyboard_visible: bool,
    /// Active pointer grab (Mod+drag on a floating window): what it does,
    /// which window, and the cursor position + window rect when it started —
    /// motion applies deltas against these, not against the previous event.
    pub(crate) grab: GrabMode,
    pub(crate) grab_tl: *mut Toplevel,
    pub(crate) grab_cx: f64,
    pub(crate) grab_cy: f64,
    pub(crate) grab_x: i32,
    pub(crate) grab_y: i32,
    pub(crate) grab_w: i32,
    pub(crate) grab_h: i32,
    /// The translucent box showing where a tile drag would drop (opaque —
    /// a `wlr_scene_rect`); null when no tile drag is under way.
    pub(crate) drag_preview: *mut wlr::wlr_scene_rect,
    /// The edges a tile resize (`GrabMode::TileResize`) moves.
    pub(crate) tile_resize: TileResizeGrab,
    /// The window drawn with the focused border color: the one holding
    /// keyboard focus, tracked from the seat's own focus-change signal
    /// (`toplevel::handle_keyboard_focus_change`), so every route focus can
    /// take is covered. Null when focus is on no window (nothing, a layer
    /// surface, the lock screen). Cleared when that window is destroyed.
    pub(crate) focused_tl: *mut Toplevel,
    /// Scratchpad windows currently hidden (`crate::scratchpad`). A hidden
    /// scratchpad belongs to no workspace — so tiling, focus and workspace
    /// listings never see it — and its scene tree is disabled. Anything
    /// that has to reach *every* window (destroy, the VT-switch scene
    /// rebuild) looks here too.
    pub(crate) scratchpad_hidden: Vec<*mut Toplevel>,
    /// Scratchpads spawned whose window has not mapped yet, and when: a
    /// second toggle in that time would otherwise start a second copy.
    pub(crate) scratchpad_spawning: Vec<(String, std::time::Instant)>,
    /// Work for once the current event is done (`crate::later`).
    pub(crate) later: *mut crate::later::Later,
    /// X11 apps' way in, or null with `oxin.xwayland = false` or no
    /// Xwayland (`crate::xwayland`).
    pub(crate) xwayland: *mut crate::xwayland::Xwayland,
    /// ext-foreign-toplevel-list: the shown windows, for clients that pick
    /// one to share (`crate::window_capture`). Null if wlroots couldn't.
    pub(crate) window_list: *mut wlr::wlr_ext_foreign_toplevel_list_v1,
    /// keyboard-shortcuts-inhibit-v1's requests (src/shortcuts_inhibit.rs).
    pub(crate) shortcuts_inhibit: *mut wlr::wlr_keyboard_shortcuts_inhibit_manager_v1,
    /// Whether keys passing through to the focused window was last reported
    /// as on (`keybindings::report_pass_keys`), so only changes are.
    pub(crate) pass_keys_reported: bool,
    /// Windows that have closed, still fading out (`crate::anim`).
    pub(crate) closing: Vec<crate::anim::Closing>,
    /// Workspace switches still sliding, at most one per output
    /// (`crate::anim`).
    pub(crate) slides: Vec<crate::anim::Slide>,
}

/// One workspace: an independent list of windows, its focused index, and the
/// split tree its tiled (non-floating, non-fullscreen) windows are arranged
/// into. `tree`'s leaves correspond, in order, to `tiling::tiled_windows(self)`
/// — kept in sync by `tiling::tree_track`/`tree_untrack` every time a window
/// starts or stops tiling. `None` iff no window is currently tiled.
pub(crate) struct Workspace {
    /// Connector name of the output this workspace belongs to (Hyprland's
    /// model: a workspace lives on one monitor, shown or not). Names, not
    /// output indices, because an output can go away and come back.
    pub(crate) monitor: String,
    /// The output this workspace was on when that output was unplugged; it
    /// moves back there when the same connector reappears.
    pub(crate) return_to: Option<String>,
    pub(crate) windows: Vec<*mut Toplevel>,
    pub(crate) focused: usize,
    pub(crate) tree: Option<Node>,
    pub(crate) first_split_vertical: bool,
    /// The one window temporarily shown alone on this workspace (others
    /// hidden, not repositioned); `None` for normal tiled display. Never
    /// mutates `tree` — entering/exiting solo is purely a visibility and
    /// placement decision, so exiting restores the exact prior layout with
    /// no explicit restore step.
    pub(crate) solo: Option<*mut Toplevel>,
    /// Its output's special workspace (`workspaces::special_of`), shown
    /// over the rest when opened, rather than an ordinary numbered one.
    pub(crate) special: bool,
    /// The window (root surface) the pointer was over when this workspace
    /// last gave its place to another (`workspaces::leave`), null over none;
    /// None until it first has. Only ever compared, never followed: the
    /// window may be gone since.
    pub(crate) hovered: Option<*mut crate::wlr::wlr_surface>,
}

impl Workspace {
    pub(crate) fn new(monitor: &str, first_split_vertical: bool) -> Self {
        Workspace {
            monitor: monitor.to_owned(),
            return_to: None,
            windows: Vec::new(),
            focused: 0,
            tree: None,
            first_split_vertical,
            solo: None,
            special: false,
            hovered: None,
        }
    }
}

/// Every workspace that exists, keyed by number: 0-based here, 1-based
/// wherever a user sees it. As in Hyprland, a workspace is made the first
/// time something asks for it and dropped once it is empty and off screen
/// (`workspaces::prune`), so the numbers in use can have gaps. Indexing by a
/// number that does not exist is a bug and panics.
#[derive(Default)]
pub(crate) struct Workspaces(BTreeMap<usize, Workspace>);

impl Workspaces {
    pub(crate) fn remove(&mut self, id: usize) {
        self.0.remove(&id);
    }

    pub(crate) fn contains(&self, id: usize) -> bool {
        self.0.contains_key(&id)
    }

    pub(crate) fn get(&self, id: usize) -> Option<&Workspace> {
        self.0.get(&id)
    }

    pub(crate) fn insert(&mut self, id: usize, workspace: Workspace) {
        self.0.insert(id, workspace);
    }

    /// Keep only the workspaces `keep` says yes to, by number.
    pub(crate) fn retain(&mut self, mut keep: impl FnMut(usize, &Workspace) -> bool) {
        self.0.retain(|&id, ws| keep(id, ws));
    }

    /// Numbers in ascending order.
    pub(crate) fn ids(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.keys().copied()
    }

    /// `(number, workspace)` in ascending order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (usize, &Workspace)> {
        self.0.iter().map(|(&id, ws)| (id, ws))
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &Workspace> {
        self.0.values()
    }

    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut Workspace> {
        self.0.values_mut()
    }
}

impl Index<usize> for Workspaces {
    type Output = Workspace;

    fn index(&self, id: usize) -> &Workspace {
        self.0
            .get(&id)
            .unwrap_or_else(|| panic!("workspace {} does not exist", id + 1))
    }
}

impl IndexMut<usize> for Workspaces {
    fn index_mut(&mut self, id: usize) -> &mut Workspace {
        self.0
            .get_mut(&id)
            .unwrap_or_else(|| panic!("workspace {} does not exist", id + 1))
    }
}

/// One connected output (monitor): its box in layout coordinates, the workspace
/// it currently displays, and the resources to release when it's destroyed.
pub(crate) struct Output {
    pub(crate) wlr_output: *mut wlr::wlr_output,
    /// Connector name ("eDP-1", "HDMI-A-1"): what a workspace records as its
    /// output, and how the same monitor is recognised when it comes back.
    pub(crate) name: String,
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) w: i32,
    pub(crate) h: i32,
    /// Current WL_OUTPUT_TRANSFORM_* value (0 = normal). Set at creation and
    /// by `output::rotate`.
    pub(crate) transform: u32,
    /// Usable area left after layer-shell surfaces reserve their exclusive
    /// zones (e.g. a bar strip). Starts equal to the full box; recomputed by
    /// `arrange_layers`. App windows tile within this, not the full box.
    pub(crate) ux: i32,
    pub(crate) uy: i32,
    pub(crate) uw: i32,
    pub(crate) uh: i32,
    /// The workspace on screen here; it always belongs to this output.
    pub(crate) workspace: usize,
    /// Whether its special workspace is open over it (`workspaces`).
    pub(crate) special_shown: bool,
    /// Darkens what the output shows while its special workspace is open.
    pub(crate) dim: *mut wlr::wlr_scene_rect,
    /// Listeners + background node + frame context to tear down on destroy.
    pub(crate) frame_listener: *mut crate::wl::Listener,
    pub(crate) present_listener: *mut crate::wl::Listener,
    pub(crate) destroy_listener: *mut crate::wl::Listener,
    pub(crate) background: *mut wlr::wlr_scene_rect,
    /// Image scene-buffer above the solid fallback, or NULL.
    pub(crate) wallpaper: *mut wlr::wlr_scene_buffer,
    /// Bottom gesture-handle rectangle, or NULL when the profile disables it.
    pub(crate) gesture_handle: *mut wlr::wlr_scene_rect,
    /// Opaque compositor-owned cover shown immediately while locked, including
    /// when the lock client has not mapped yet or has crashed.
    pub(crate) lock_fallback: *mut wlr::wlr_scene_rect,
    pub(crate) frame_ctx: *mut FrameCtx,
    /// Frames remaining to force a full repaint (after creation/VT resume). A
    /// `frame` event only fires once the output is actually presenting, so doing
    /// the full-output damage here lands *after* the async resume modeset.
    pub(crate) repaint_frames: u32,
}

/// Userdata for an output's `frame` callback: enough to render this output and
/// find its `Output` entry (so handle_frame can honor `repaint_frames`).
pub(crate) struct FrameCtx {
    pub(crate) server: *mut Server,
    pub(crate) scene_output: *mut wlr::wlr_scene_output,
    pub(crate) wlr_output: *mut wlr::wlr_output,
    /// When the output last showed a frame, and how long until each refresh
    /// after that: when the next frame will be seen (`output::frame_time`).
    pub(crate) presented: std::cell::Cell<Option<(std::time::Instant, std::time::Duration)>>,
}

/// Which protocol a window speaks. Code outside `crate::window` and the
/// shell's own module never looks inside: it asks `crate::window`.
#[derive(Clone, Copy)]
pub(crate) enum Shell {
    Xdg(*mut wlr::wlr_xdg_toplevel),
    /// A managed X11 window (`crate::xwayland`); its menus and tooltips
    /// aren't windows of ours.
    X11(*mut wlr::wlr_xwayland_surface),
}

/// One application window we track. Heap-allocated; a raw pointer to it is the
/// `userdata` for that window's map/unmap/destroy listeners.
pub(crate) struct Toplevel {
    pub(crate) server: *mut Server,
    pub(crate) shell: Shell,
    pub(crate) scene_tree: *mut wlr::wlr_scene_tree,
    /// This window's rect as of the last `tiling::refresh()` pass. Not
    /// authoritative (the scene node and the client's own size are) — just a cache
    /// for directional focus/move to compare windows against each other.
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) w: i32,
    pub(crate) h: i32,
    /// Whether this window is fullscreen (covers its output's full box,
    /// scene tree parented under `Server.tree_fullscreen`).
    pub(crate) fullscreen: bool,
    /// Whether this window floats (keeps its own size, centered on map,
    /// scene tree parented under `Server.tree_floating`, skipped by the
    /// spiral). Fullscreen wins while both are set.
    pub(crate) floating: bool,
    /// The `oxin.scratchpads` entry this window is, matched by app_id when
    /// it first commits (or maps). `None` for ordinary windows, which is what
    /// tiling a scratchpad makes it (`set_floating`).
    pub(crate) scratchpad: Option<String>,
    /// Set by `oxin.action.pass_keys` for a window that never asked for all
    /// keys itself (no keyboard-shortcuts-inhibit request): while it has
    /// focus, every key goes to it except the `pass_keys` toggle.
    pub(crate) pass_keys: bool,
    /// The window box size it last committed (`xdg_shell::window_box`).
    /// A change means the window has actually redrawn at a new size, so what
    /// is under a resting cursor may have changed since the layout pass.
    pub(crate) committed_size: (i32, i32),
    // Listeners we registered; removed+freed on destroy so wlroots doesn't
    // assert on a non-empty destroy list.
    pub(crate) commit_listener: *mut crate::wl::Listener,
    pub(crate) map_listener: *mut crate::wl::Listener,
    pub(crate) unmap_listener: *mut crate::wl::Listener,
    pub(crate) destroy_listener: *mut crate::wl::Listener,
    pub(crate) fullscreen_listener: *mut crate::wl::Listener,
    /// Listens for new wl_subsurfaces on this window's own root surface —
    /// each one gets its own commit/destroy listeners (`SubsurfaceWatch`):
    /// wlroots resets a surface's scene opacity on every commit, and a
    /// subsurface commits independently of the root when desynchronized, so
    /// `window_opacity` is reapplied on each of their commits too.
    pub(crate) subsurface_listener: *mut crate::wl::Listener,
    pub(crate) subsurface_watches: Vec<*mut SubsurfaceWatch>,
    /// Listeners only its kind of shell has, for as long as the window
    /// exists (an X11 window's: `crate::xwayland`).
    pub(crate) shell_listeners: Vec<*mut crate::wl::Listener>,
    /// The window border (src/border.rs). Null until a border is first shown.
    pub(crate) border: *mut crate::border::Border,
    /// Its glide to a new place, if it is on one (`crate::anim`).
    pub(crate) anim: crate::anim::WindowAnim,
    /// Its listing and capture, for sharing it (`crate::window_capture`).
    pub(crate) capture: crate::window_capture::Capture,
}

/// One subsurface of a window, watched so its own commits reapply the
/// window's opacity (wlroots resets a surface's on every commit, and a
/// desynchronized subsurface commits on its own). `new_subsurface_listener`
/// is on `surface` itself, not the window's root: a subsurface can have
/// subsurfaces of its own.
pub(crate) struct SubsurfaceWatch {
    pub(crate) tl: *mut Toplevel,
    pub(crate) surface: *mut wlr::wlr_surface,
    pub(crate) commit_listener: *mut crate::wl::Listener,
    pub(crate) destroy_listener: *mut crate::wl::Listener,
    pub(crate) new_subsurface_listener: *mut crate::wl::Listener,
}

/// One layer-shell surface (bar, panel, wallpaper — e.g. quickshell). Heap-
/// allocated; a raw pointer to it is the `userdata` for its commit/map/unmap/
/// destroy listeners. Modeled on `Toplevel`.
pub(crate) struct LayerSurface {
    pub(crate) server: *mut Server,
    pub(crate) wlr_layer_surface: *mut wlr::wlr_layer_surface_v1,
    /// wlroots' scene helper for it.
    pub(crate) scene_ls: *mut wlr::wlr_scene_layer_surface_v1,
    pub(crate) wlr_output: *mut wlr::wlr_output,
    pub(crate) commit_listener: *mut crate::wl::Listener,
    pub(crate) map_listener: *mut crate::wl::Listener,
    pub(crate) unmap_listener: *mut crate::wl::Listener,
    pub(crate) destroy_listener: *mut crate::wl::Listener,
}

pub(crate) struct LockSurface {
    pub(crate) server: *mut Server,
    pub(crate) lock_surface: *mut wlr::wlr_session_lock_surface_v1,
    /// Its scene tree, placed at its output's position (and moved with it).
    pub(crate) scene_tree: *mut wlr::wlr_scene_tree,
    pub(crate) map_listener: *mut crate::wl::Listener,
    pub(crate) destroy_listener: *mut crate::wl::Listener,
}

/// Proof that this handler holds the one borrow of the `Server` there may be
/// at a time; the borrow ends when it is dropped.
///
/// Handlers reach the `Server` through a raw pointer (a listener's
/// `userdata`, `Toplevel::server`, ...). Some wlroots calls emit a signal
/// straight back into another handler; if that one borrowed the `Server`
/// while the caller still held its `&mut Server`, the two would alias, which
/// is undefined behaviour: the compiler may keep a field in a register
/// across the call and never see the change. So code holding the `Server`
/// must not make such a call, and a handler wlroots can reach that way must
/// leave the `Server` alone (see docs/architecture.md). Debug builds check it
/// here, aborting with both places; release builds check nothing.
pub(crate) struct ServerBorrow(());

#[cfg(debug_assertions)]
thread_local! {
    static HELD_AT: std::cell::Cell<Option<&'static std::panic::Location<'static>>> =
        const { std::cell::Cell::new(None) };
}

impl Server {
    /// Borrow the `Server` behind `ptr` for as long as the returned
    /// `ServerBorrow` lives: `let (_held, server) = Server::enter(ptr);`.
    #[track_caller]
    pub(crate) unsafe fn enter<'a>(ptr: *mut Server) -> (ServerBorrow, &'a mut Server) {
        #[cfg(debug_assertions)]
        {
            let here = std::panic::Location::caller();
            HELD_AT.with(|held| {
                if let Some(first) = held.get() {
                    eprintln!(
                        "0xin: BUG: the compositor state borrowed at {here} while {first} \
                         still holds it; a wlroots call made with it held came back here"
                    );
                    std::process::abort();
                }
                held.set(Some(here));
            });
        }
        (ServerBorrow(()), &mut *ptr)
    }

    /// `f` with the `Server` behind `ptr` borrowed (see `enter`), for a
    /// borrow that should end as soon as the call does.
    #[track_caller]
    pub(crate) unsafe fn with<R>(ptr: *mut Server, f: impl FnOnce(&mut Server) -> R) -> R {
        let (_held, server) = Server::enter(ptr);
        f(server)
    }
}

impl Drop for ServerBorrow {
    fn drop(&mut self) {
        #[cfg(debug_assertions)]
        HELD_AT.with(|held| held.set(None));
    }
}
