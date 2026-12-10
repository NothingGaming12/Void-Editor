//! The window operations behind the custom title bar, kept in one place so
//! the title bar's widget code has no platform assumptions.
//!
//! Everything goes through egui's viewport commands, which egui-winit maps
//! to each platform: [`Op::Move`] is `StartDrag` (xdg_toplevel.move on
//! Wayland, `_NET_WM_MOVERESIZE` on X11, the caption drag on Windows),
//! [`Op::Resize`] is `BeginResize` (the compositor or window manager
//! resizes, so the window follows the pointer exactly), and maximise,
//! minimise, fullscreen and close are the window's own states. A later
//! Windows port reuses this module unchanged; anything a platform needs
//! beyond these commands belongs here, not in the widgets.

use egui::viewport::ResizeDirection;
use egui::{CursorIcon, Pos2, Rect, ViewportCommand};

/// Who draws the window's title bar (Preferences > Appearance > Title bar).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Void Editor's own slim bar with the menus and window buttons; the
    /// system decorations are off.
    #[default]
    Custom,
    /// The window manager's decorations (or none, on tiling compositors
    /// such as Hyprland or Sway), with the menu bar under them.
    System,
}

impl Mode {
    pub const ALL: [Mode; 2] = [Mode::Custom, Mode::System];

    /// From a `settings.toml` value (`custom` / `system`).
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "custom" => Some(Mode::Custom),
            "system" => Some(Mode::System),
            _ => None,
        }
    }

    /// The `settings.toml` value.
    pub fn key(self) -> &'static str {
        match self {
            Mode::Custom => "custom",
            Mode::System => "system",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::Custom => "Custom",
            Mode::System => "System",
        }
    }

    /// Whether the window asks for the system's decorations.
    pub fn decorations(self) -> bool {
        self == Mode::System
    }
}

/// What the window is doing, as egui last heard from the platform.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct WindowState {
    pub maximized: bool,
    pub fullscreen: bool,
    pub focused: bool,
    pub minimized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self { maximized: false, fullscreen: false, focused: true, minimized: false }
    }
}

impl WindowState {
    /// The root viewport's state (unknown values: a normal, focused window).
    pub fn read(ctx: &egui::Context) -> Self {
        ctx.input(|i| {
            let v = i.viewport();
            Self {
                maximized: v.maximized.unwrap_or(false),
                fullscreen: v.fullscreen.unwrap_or(false),
                focused: v.focused.unwrap_or(true),
                minimized: v.minimized.unwrap_or(false),
            }
        })
    }

    /// Maximised or fullscreen: the window fills its area, so it has no
    /// edges to resize and no outline of its own.
    pub fn fills_screen(&self) -> bool {
        self.maximized || self.fullscreen
    }
}

/// A window operation asked for by the title bar.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Minimize,
    /// Maximise, or restore a maximised window (fullscreen: leave fullscreen).
    ToggleMaximize,
    Close,
    /// Move the window with the pointer until the button is released.
    Move,
    /// Resize from an edge or corner until the button is released.
    Resize(ResizeDirection),
}

/// The viewport command that performs `op` on a window in `state`.
pub fn command(op: Op, state: WindowState) -> ViewportCommand {
    match op {
        Op::Minimize => ViewportCommand::Minimized(true),
        Op::ToggleMaximize if state.fullscreen => ViewportCommand::Fullscreen(false),
        Op::ToggleMaximize => ViewportCommand::Maximized(!state.maximized),
        Op::Close => ViewportCommand::Close,
        Op::Move => ViewportCommand::StartDrag,
        Op::Resize(d) => ViewportCommand::BeginResize(d),
    }
}

/// Send `op` to the root window.
pub fn send(ctx: &egui::Context, op: Op, state: WindowState) {
    ctx.send_viewport_cmd(command(op, state));
}

/// Width of the band along each window edge that resizes the window, points
/// (it scales with the interface scale, like everything else).
pub const EDGE: f32 = 5.0;
/// Length of the corner zones along each edge, points: a press this close to
/// a corner resizes both ways.
pub const CORNER: f32 = 14.0;

/// Which edge or corner of `window` a press at `p` resizes from, if any.
pub fn resize_direction(window: Rect, p: Pos2) -> Option<ResizeDirection> {
    use ResizeDirection::*;
    if !window.expand(0.5).contains(p) {
        return None;
    }
    let (dl, dr, dt, db) = (p.x - window.left(), window.right() - p.x, p.y - window.top(), window.bottom() - p.y);
    let (l, r, t, b) = (dl < EDGE, dr < EDGE, dt < EDGE, db < EDGE);
    if !(l || r || t || b) {
        return None;
    }
    let (near_l, near_r, near_t, near_b) = (dl < CORNER, dr < CORNER, dt < CORNER, db < CORNER);
    Some(match () {
        _ if (t && near_l) || (l && near_t) => NorthWest,
        _ if (t && near_r) || (r && near_t) => NorthEast,
        _ if (b && near_l) || (l && near_b) => SouthWest,
        _ if (b && near_r) || (r && near_b) => SouthEast,
        _ if t => North,
        _ if b => South,
        _ if l => West,
        _ => East,
    })
}

/// The pointer shown over an edge or corner.
pub fn cursor(d: ResizeDirection) -> CursorIcon {
    match d {
        ResizeDirection::North => CursorIcon::ResizeNorth,
        ResizeDirection::South => CursorIcon::ResizeSouth,
        ResizeDirection::East => CursorIcon::ResizeEast,
        ResizeDirection::West => CursorIcon::ResizeWest,
        ResizeDirection::NorthEast => CursorIcon::ResizeNorthEast,
        ResizeDirection::SouthEast => CursorIcon::ResizeSouthEast,
        ResizeDirection::NorthWest => CursorIcon::ResizeNorthWest,
        ResizeDirection::SouthWest => CursorIcon::ResizeSouthWest,
    }
}
