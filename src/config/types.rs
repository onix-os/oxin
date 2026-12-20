//! Config data types: the vocabulary `init.lua` settings and registrars resolve into.

/// Modifier bits (mirror the WLR_MODIFIER_* enum).
pub const MOD_SHIFT: u32 = 1 << 0; // Shift
pub const MOD_CTRL: u32 = 1 << 2; // Control
pub const MOD_ALT: u32 = 1 << 3; // Alt
pub const MOD_LOGO: u32 = 1 << 6; // Super / Logo

/// The modifier bits we consider when matching binds. Excludes Caps Lock (1<<1)
/// and Num Lock (Mod2, 1<<4) so they never break a binding.
pub const MOD_MASK: u32 = MOD_SHIFT | MOD_CTRL | MOD_ALT | MOD_LOGO;

/// A screen-relative direction, for directional focus/move (`Mod+hjkl`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// What a keybinding does when triggered.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Spawn(String),
    Close,
    Quit,
    FocusNext,
    FocusPrev,
    /// Focus whichever window is spatially adjacent in this direction.
    MoveFocus(Direction),
    /// Swap the focused window's tiling position with its spatial neighbor.
    MoveWindow(Direction),
    /// Resize the focused tiled window along its nearest matching-axis split
    /// (vertical for Left/Right, horizontal for Up/Down): Right/Down grow it
    /// or shrink it depending on which side of that split it's on — the
    /// opposite direction always undoes it. No-op if the focused window is
    /// floating/fullscreen (it isn't in the split tree at all).
    ResizeWindow(Direction),
    /// Toggle the focused window fullscreen (full output box, above bars).
    Fullscreen,
    /// Toggle the focused tiled window as the sole visible window on its
    /// workspace: others hide, it fills the usable area, and the split tree
    /// is untouched — toggling off restores the exact prior layout.
    ToggleSolo,
    /// Toggle the focused window between tiled and floating.
    ToggleFloating,
    /// Focus workspace (0-based number): shown on the output it belongs to,
    /// made on the focused one if it does not exist yet.
    Workspace(usize),
    /// Move the focused window to a workspace (0-based number). With
    /// `follow`, focus goes with it, as in Hyprland's `movetoworkspace`;
    /// without, as in its `movetoworkspacesilent`.
    MoveToWorkspace {
        workspace: usize,
        follow: bool,
    },
    /// Move the focused window to the next/previous workspace number on this
    /// output (Hyprland's `r+1` / `r-1`). With `follow`, focus goes with it,
    /// as for `MoveToWorkspace`.
    MoveToWorkspaceNext {
        follow: bool,
    },
    MoveToWorkspacePrevious {
        follow: bool,
    },
    /// Focus the next/previous workspace number on this output, new ones
    /// included, skipping those another output has (Hyprland's `r+1` /
    /// `r-1`).
    WorkspaceNext,
    WorkspacePrevious,
    /// Focus the next/previous monitor, in layout order (left to right, then
    /// top to bottom), wrapping round: its window that had focus, with the
    /// pointer going along (Hyprland's `focusmonitor +1` / `-1`).
    FocusMonitorNext,
    FocusMonitorPrevious,
    /// Put the monitors side by side or stacked (`oxin.monitor_layout`)
    /// until the next change; `None` switches to the other one.
    MonitorLayout(Option<MonitorLayout>),
    /// Show or hide the focused output's special workspace: its own windows
    /// over everything the output shows, which is dimmed behind them.
    ToggleSpecial,
    /// Move the focused window into the focused output's special workspace,
    /// or, from it, back to the workspace underneath. With `follow`, focus
    /// goes with it: the special opens or closes to show it.
    MoveToSpecial {
        follow: bool,
    },
    KeyboardShow,
    KeyboardHide,
    KeyboardToggle,
    /// Toggle the named scratchpad (`oxin.scratchpads[name]`): spawn it if
    /// it isn't running, show it if hidden, focus it if shown but unfocused
    /// (bringing it over from another workspace), hide it if focused.
    Scratchpad(String),
    /// Toggle whether every key goes to the focused window (a remote desktop,
    /// a VM): on for a window that asked for all keys
    /// (keyboard-shortcuts-inhibit), or for any window this is pressed in.
    /// While it is on, binds to this are the only ones that still work.
    PassKeys,
    /// Re-read `init.lua` and its plugins and apply them to the running
    /// session (Stage 31). A config that fails to load leaves the current one
    /// in place.
    Reload,
    /// Run a Lua function from the config. The payload indexes the function
    /// table on the Lua registry — `Action` stays free of interpreter types so
    /// that the rest of the compositor never sees one.
    Lua(u32),
}

/// One key combination mapped to an action.
#[derive(Clone, Debug, PartialEq)]
pub struct Bind {
    pub mods: u32,
    pub keysym: u32,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HoldBind {
    pub mods: u32,
    pub keysym: u32,
    pub duration_ms: i32,
    pub action: Action,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum GestureTrigger {
    BottomUp = 0,
    BottomDown = 1,
    EdgeLeftIn = 2,
    EdgeRightIn = 3,
    TopRight = 4,
    TopLeft = 5,
    TopDown = 6,
    ToTop = 7,
    TwoUp = 8,
    TwoDown = 9,
    TwoLeft = 10,
    TwoRight = 11,
    ThreeUp = 12,
    ThreeDown = 13,
    ThreeLeft = 14,
    ThreeRight = 15,
    DoubleTap = 16,
    EdgeLeftUp = 17,
    EdgeLeftDown = 18,
    /// A single finger starting anywhere ordinary (not already claimed by
    /// another edge zone) that travels far enough sideways to reach close to
    /// a physical edge — browser-style back/forward, distinct from
    /// EdgeLeftIn/EdgeRightIn which only fire for touches starting at the
    /// edge. See `to_edge_candidate` in src/touch.rs.
    ToLeft = 19,
    ToRight = 20,
    /// Right-edge counterpart to EdgeLeftUp/EdgeLeftDown — same 28px-strip,
    /// stepped vertical swipe, just on the other side and for a different
    /// purpose (workspace switching rather than volume).
    EdgeRightUp = 21,
    EdgeRightDown = 22,
    /// Touchpad gestures, kept in their own `pad-` namespace rather than
    /// reusing the touchscreen triggers above. The two devices do not offer
    /// the same gestures: on a touchpad two fingers is *scrolling*, delivered
    /// as axis events, so libinput only reports swipes from three fingers up,
    /// and pinch is a separate event type rather than a swipe. The edge
    /// triggers have no meaning at all on a device that is not the screen.
    ///
    /// libinput has already done the recognition by the time these arrive —
    /// see src/touchpad.rs.
    PadThreeLeft = 23,
    PadThreeRight = 24,
    PadThreeUp = 25,
    PadThreeDown = 26,
    PadPinchIn = 27,
    PadPinchOut = 28,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GestureBind {
    pub trigger: GestureTrigger,
    pub action: Action,
}

/// A position and scale for one named output (connector name, e.g.
/// `HDMI-A-1`). One with no position, or no entry at all, is placed by
/// `oxin.monitor_layout`.
#[derive(Clone, Debug, PartialEq)]
pub struct MonitorConfig {
    pub name: String,
    /// Where it sits in the layout, when the entry says (`x`, `y`; either
    /// one left out is 0).
    pub position: Option<(i32, i32)>,
    pub scale: f32,
}

/// How monitors without a position of their own sit next to each other
/// (`oxin.monitor_layout`): in a chain from the main one, the built-in
/// panel if there is one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MonitorLayout {
    /// Each to the right of the one before, tops in line.
    #[default]
    Right,
    /// Each above the one before, its bottom-left corner on that one's
    /// top-left: a screen on a stand behind a laptop.
    Above,
}

impl MonitorLayout {
    pub fn name(self) -> &'static str {
        match self {
            MonitorLayout::Right => "right",
            MonitorLayout::Above => "above",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "right" => Some(MonitorLayout::Right),
            "above" => Some(MonitorLayout::Above),
            _ => None,
        }
    }

    /// The other one.
    pub fn toggled(self) -> Self {
        match self {
            MonitorLayout::Right => MonitorLayout::Above,
            MonitorLayout::Above => MonitorLayout::Right,
        }
    }
}

/// Where a scratchpad appears when shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScratchpadPosition {
    /// Centered on the focused output's usable area.
    Center,
    /// Attached to the top of the usable area, centered horizontally: a
    /// drop-down.
    Top,
}

/// One `oxin.scratchpads[name]` entry: a floating window a key hides and
/// shows, its program running throughout.
#[derive(Clone, Debug, PartialEq)]
pub struct ScratchpadConfig {
    pub name: String,
    /// Started when the toggle finds no window for this scratchpad.
    pub cmd: String,
    /// How its window is recognised; `cmd` has to give it this app_id
    /// (`kitty --class`, `foot --app-id`). Defaults to `name`.
    pub app_id: String,
    pub position: ScratchpadPosition,
    /// Percentages of the usable area, or as a drop-down of the tiles' area
    /// (the usable one less the outer gap). `None`: `float_size` when
    /// centered, full width × 40% as a drop-down.
    pub size: Option<(i32, i32)>,
}

impl ScratchpadConfig {
    /// The size it is shown at, in percentages of the usable area.
    pub fn size_percent(&self, float_size: (i32, i32)) -> (i32, i32) {
        self.size.unwrap_or(match self.position {
            ScratchpadPosition::Center => float_size,
            ScratchpadPosition::Top => (100, 40),
        })
    }
}

/// Mod+drag of a tiled window (`oxin.tile_drag`). Dropped near one of another
/// window's `sides` (top = `Up`, bottom = `Down`), it splits that window and
/// takes that side; dropped in its middle with `replace`, the two trade
/// places. With no sides and no replace, dragging tiled windows is off and
/// Mod+click reaches the app instead.
#[derive(Clone, Debug, PartialEq)]
pub struct TileDrag {
    pub sides: Vec<Direction>,
    pub replace: bool,
}

impl TileDrag {
    pub const ALL_SIDES: [Direction; 4] = [
        Direction::Left,
        Direction::Right,
        Direction::Up,
        Direction::Down,
    ];

    pub fn enabled(&self) -> bool {
        self.replace || !self.sides.is_empty()
    }

    /// `oxin.tile_drag = true / false`: everything, or nothing.
    pub fn all(on: bool) -> Self {
        TileDrag {
            sides: if on {
                Self::ALL_SIDES.to_vec()
            } else {
                Vec::new()
            },
            replace: on,
        }
    }
}

impl Default for TileDrag {
    fn default() -> Self {
        Self::all(true)
    }
}

/// How a window opens and closes (`oxin.animations.style`): one of the
/// styles of kine, the animation crate 0xin shares with the user's other
/// tools, as far as 0xin draws them (`DRAWN_STYLES`).
pub use kine::config::AnimStyle;

/// The styles 0xin draws so far: glyphs raining down a window (`rain`), a
/// fade and grow (`fade`), a tube switching off and on (`crt`), burning
/// away like paper (`ember`), and coming apart in rising cells
/// (`dissolve`).
pub const DRAWN_STYLES: [AnimStyle; 5] = [
    AnimStyle::Rain,
    AnimStyle::Fade,
    AnimStyle::Crt,
    AnimStyle::Ember,
    AnimStyle::Dissolve,
];

/// How long each kind of animation takes, in milliseconds; 0 turns that
/// kind off (`oxin.animations`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Animations {
    /// A window moving or resizing to its new place in the layout.
    pub layout: u32,
    /// A window appearing.
    pub open: u32,
    /// A window disappearing.
    pub close: u32,
    /// One workspace sliding out as another slides in.
    pub workspace: u32,
    /// How opening and closing look.
    pub style: AnimStyle,
}

impl Animations {
    /// The longest any one may take, so a typo can't freeze the screen.
    pub const MAX_MS: u32 = 5000;

    /// `oxin.animations = true / false`: the defaults, or none at all.
    pub fn all(on: bool) -> Self {
        if on {
            Self::default()
        } else {
            Animations {
                layout: 0,
                open: 0,
                close: 0,
                workspace: 0,
                style: AnimStyle::Rain,
            }
        }
    }
}

impl Default for Animations {
    fn default() -> Self {
        Animations {
            layout: 200,
            // Long enough to see the rain fall; a fade looks right at 150.
            open: 360,
            close: 380,
            workspace: 250,
            style: AnimStyle::Rain,
        }
    }
}

/// Parsed compositor configuration.
/// `oxin.touchpad`: how touchpads behave, as libinput offers it
/// (`crate::libinput`). Each setting left unset (None) is the touchpad's own
/// default, which libinput picks per device: tapping is off on most, and
/// disable-while-typing on for a laptop's own touchpad.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Touchpad {
    /// Tap to click: one finger left, two right, three middle.
    pub tap: Option<bool>,
    /// What two and three fingers tap: "lrm" (right, middle) or "lmr".
    pub tap_button_map: Option<&'static str>,
    /// Tap, then touch again and move: a drag.
    pub drag: Option<bool>,
    /// A tap-drag carries on a moment after the finger lifts, to go on with
    /// it.
    pub drag_lock: Option<bool>,
    /// The touchpad stops while keys are typed (or held).
    pub disable_while_typing: Option<bool>,
    /// The touchpad stops while a trackpoint is used.
    pub disable_while_trackpointing: Option<bool>,
    /// Content follows the fingers, as on a phone.
    pub natural_scroll: Option<bool>,
    /// How it scrolls (`SCROLL_METHODS`).
    pub scroll_method: Option<&'static str>,
    /// Scrolling distance times this; 1 as it comes.
    pub scroll_factor: Option<f64>,
    /// How a physical click picks its button (`CLICK_METHODS`): by where on
    /// the pad it is, or by how many fingers are down.
    pub click_method: Option<&'static str>,
    /// Left and right clicked together are a middle click.
    pub middle_emulation: Option<bool>,
    /// Pointer speed, -1 slowest to 1 fastest.
    pub speed: Option<f64>,
    /// Pointer acceleration (`ACCEL_PROFILES`).
    pub accel_profile: Option<&'static str>,
    /// Buttons swapped, for the left hand.
    pub left_handed: Option<bool>,
}

impl Touchpad {
    pub const TAP_BUTTON_MAPS: &'static [&'static str] = &["lrm", "lmr"];
    pub const SCROLL_METHODS: &'static [&'static str] = &["two_finger", "edge", "none"];
    pub const CLICK_METHODS: &'static [&'static str] = &["button_areas", "clickfinger", "none"];
    pub const ACCEL_PROFILES: &'static [&'static str] = &["adaptive", "flat"];
}

#[derive(Debug, PartialEq)]
pub struct Config {
    /// The primary modifier (`$mod` / `MOD` in binds); Super by default.
    pub modifier: u32,
    /// Gap between/around tiled windows, in pixels.
    pub gap: i32,
    /// Axis of the first dwindle split. Desktop defaults to vertical
    /// (left/right); portrait profiles can choose horizontal (top/bottom).
    pub first_split_vertical: bool,
    /// Background color of empty workspace area (r, g, b in 0..1).
    pub background: (f32, f32, f32),
    /// Optional PNG/JPEG wallpaper path. The solid color remains the fallback.
    pub wallpaper: Option<String>,
    /// Opacity applied to application toplevel buffers (1.0 = fully opaque).
    pub window_opacity: f32,
    /// Corner radius applied to tiled/floating application windows, in
    /// logical pixels (0 = disabled, the default — no masking cost).
    pub corner_radius: i32,
    /// Width of the frame drawn around tiled/floating windows, in logical
    /// pixels (0 = none, the default). A tiled window gives up that much of
    /// its tile on each side, so `gap` stays the space between borders.
    pub border_width: i32,
    /// Border color of the window holding keyboard focus, and of every other
    /// window (r, g, b in 0..1).
    pub border_color_focused: (f32, f32, f32),
    pub border_color_unfocused: (f32, f32, f32),
    pub binds: Vec<Bind>,
    pub hold_binds: Vec<HoldBind>,
    /// Per-output position and scale (`oxin.monitors`); an output without a
    /// position is placed by `monitor_layout`.
    pub monitors: Vec<MonitorConfig>,
    /// How outputs without a position sit next to each other.
    pub monitor_layout: MonitorLayout,
    /// Default floating window size (`float_size = W x H`), as percentages
    /// of the output's usable area. Applies to the manual float toggle and
    /// to `float =` rule windows; dialogs and fixed-size windows keep their
    /// natural size instead.
    pub float_size: (i32, i32),
    /// `oxin.scratchpads`, keyed (and kept unique) by name.
    pub scratchpads: Vec<ScratchpadConfig>,
    pub gestures: Vec<GestureBind>,
    /// Commands implementing the optional virtual-keyboard controller.
    pub virtual_keyboard_show: Option<String>,
    pub virtual_keyboard_hide: Option<String>,
    /// Logical height used to place the visible keyboard's close handle.
    pub virtual_keyboard_height: i32,
    /// Whether bottom keyboard gestures get a visible compositor-owned pill.
    /// The touch target remains active when this visual hint is disabled.
    pub gesture_handle_visible: bool,
    /// Whether a window that asks for every key (keyboard-shortcuts-inhibit,
    /// e.g. a remote-desktop viewer grabbing the keyboard) gets it straight
    /// away. Off, it only does once `Action::PassKeys` is pressed in it.
    pub shortcuts_inhibit: bool,
    /// Whether keys from a client's virtual keyboard may trigger bindings —
    /// wanted for a remote-desktop server, so the remote user can drive the
    /// tiling; off by default so an on-screen keyboard only types.
    pub virtual_keyboard_binds: bool,
    /// Whether the window the pointer enters gets keyboard focus, as if
    /// clicked (sloppy focus). Only entering another window counts, so
    /// keyboard navigation is not undone by the mouse moving. Off by default:
    /// click to focus.
    pub focus_follows_mouse: bool,
    /// Whether a focus key (`move_focus`, `focus_next`/`focus_prev`) takes
    /// the pointer to the middle of the window it focuses, so pointer and
    /// keyboard focus agree. On by default, as Hyprland warps unless
    /// `cursor:no_warps`.
    pub cursor_follows_focus: bool,
    /// Whether X11 apps can run, through Xwayland (`crate::xwayland`),
    /// started the first time one connects. On by default; read once at
    /// startup, so a change takes a restart.
    pub xwayland: bool,
    /// `oxin.cursor`: the cursor theme and size, for the cursors 0xin draws
    /// and, through `XCURSOR_THEME`/`XCURSOR_SIZE`, the apps it starts.
    /// Unset, what the session asked for, else Adwaita at 24
    /// (`cursor::set_theme`).
    pub cursor_theme: Option<String>,
    pub cursor_size: Option<u32>,
    /// `oxin.cursor.hide_after`: hide the cursor once the pointer has gone
    /// unused this many milliseconds; using it shows it again. 0: never.
    pub cursor_hide_after: u32,
    /// `oxin.touchpad`: how touchpads tap, scroll, click and move
    /// (`crate::libinput`).
    pub touchpad: Touchpad,
    pub tile_drag: TileDrag,
    /// Whether Mod+right-drag on a tiled window moves its edges with the
    /// mouse (`oxin.tile_resize`). Off, the click reaches the app.
    pub tile_resize: bool,
    pub animations: Animations,
    /// `oxin.rain_colors`: the colours the rain falls in, one per column.
    /// Empty: the focused border's colour.
    pub rain_colors: Vec<(f32, f32, f32)>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            modifier: MOD_LOGO,
            gap: 2,
            first_split_vertical: true,
            background: (0.0, 0.6, 0.6),
            wallpaper: None,
            window_opacity: 1.0,
            corner_radius: 0,
            border_width: 0,
            border_color_focused: (0.35, 0.65, 1.0),
            border_color_unfocused: (0.25, 0.25, 0.25),
            binds: Vec::new(),
            hold_binds: Vec::new(),
            monitors: Vec::new(),
            monitor_layout: MonitorLayout::Right,
            float_size: (60, 60),
            scratchpads: Vec::new(),
            gestures: Vec::new(),
            virtual_keyboard_show: None,
            virtual_keyboard_hide: None,
            virtual_keyboard_height: 300,
            gesture_handle_visible: true,
            shortcuts_inhibit: true,
            virtual_keyboard_binds: false,
            focus_follows_mouse: false,
            cursor_follows_focus: true,
            xwayland: true,
            cursor_theme: None,
            cursor_size: None,
            cursor_hide_after: 0,
            touchpad: Touchpad::default(),
            tile_drag: TileDrag::default(),
            tile_resize: true,
            animations: Animations::default(),
            rain_colors: Vec::new(),
        }
    }
}

impl Config {
    /// The scratchpad a window with this app_id belongs to, if any.
    pub fn scratchpad_for_app_id(&self, app_id: &str) -> Option<&ScratchpadConfig> {
        self.scratchpads.iter().find(|s| s.app_id == app_id)
    }

    pub fn scratchpad(&self, name: &str) -> Option<&ScratchpadConfig> {
        self.scratchpads.iter().find(|s| s.name == name)
    }

    /// Bitmask of the gesture triggers the config actually binds, handed to
    /// the C touch recognizer so it only reports the ones we care about.
    pub fn gesture_mask(&self) -> u32 {
        self.gestures
            .iter()
            .fold(0, |mask, binding| mask | 1 << binding.trigger as u32)
    }

    /// Whether the bottom edge gets a visible compositor-drawn handle: only
    /// when something is actually bound there and the hint is not turned off.
    pub fn has_keyboard_handle(&self) -> bool {
        self.gesture_handle_visible
            && self.gestures.iter().any(|binding| {
                matches!(
                    binding.trigger,
                    GestureTrigger::BottomUp | GestureTrigger::BottomDown
                )
            })
    }
}
