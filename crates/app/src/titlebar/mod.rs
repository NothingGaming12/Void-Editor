//! The custom title bar (docs/design-system.md, section 16): one slim bar
//! drawn by the app with the app's mark, the menus, the project name and an
//! unsaved-changes dot, Export, and minimise / maximise / close. The empty
//! bar moves the window, a double-click maximises or restores it, and the
//! window resizes from every edge and corner. Preferences > Appearance >
//! Title bar switches to the system's decorations (for tiling window
//! managers), live.
//!
//! The widgets here only ask for window operations; [`platform`] turns them
//! into what the windowing system needs.

pub mod platform;
#[cfg(test)]
mod tests;

use crate::design::motion;
use crate::design::tokens::Spring;
use crate::icons::{self, Icon};
use crate::theme::Theme;
use egui::viewport::ResizeDirection;
use egui::{Rect, Response, Sense, Ui, Vec2};
pub use platform::{Mode, Op, WindowState};

/// Height of the custom title bar at 100 %, points (the system mode's menu
/// bar keeps `tokens::height::TITLE_BAR`).
pub const HEIGHT: f32 = crate::design::tokens::height::WINDOW_BAR;
/// Width of a window button (minimise, maximise, close): the full bar high.
pub const BUTTON_W: f32 = 40.0;

/// The window's last normal (not maximised, not fullscreen) size and
/// position, and whether it was maximised: restored at the next start.
/// Sizes and positions are logical points of the desktop (the interface
/// scale is taken out); positions are unknown on Wayland, which keeps them.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(default)]
pub struct WindowMemory {
    pub width: f32,
    pub height: f32,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub maximized: bool,
}

/// Size of a window opened for the first time.
pub const DEFAULT_SIZE: [f32; 2] = [1600.0, 950.0];
/// The smallest window the layout is made for.
pub const MIN_SIZE: [f32; 2] = [720.0, 420.0];

impl Default for WindowMemory {
    fn default() -> Self {
        Self { width: DEFAULT_SIZE[0], height: DEFAULT_SIZE[1], x: None, y: None, maximized: false }
    }
}

impl WindowMemory {
    /// Every number usable: a hand-edited or stale file can hold anything.
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let size = |v: f32, min: f32, def: f32| if v.is_finite() { v.clamp(min, 16384.0) } else { def };
        let pos = |v: Option<f32>| v.filter(|v| v.is_finite() && (-16384.0..=16384.0).contains(v));
        Self {
            width: size(self.width, MIN_SIZE[0], d.width),
            height: size(self.height, MIN_SIZE[1], d.height),
            x: pos(self.x),
            y: pos(self.y),
            maximized: self.maximized,
        }
    }

    /// The window as remembered: size, position where the platform allows
    /// one, maximised.
    pub fn apply(self, builder: egui::ViewportBuilder) -> egui::ViewportBuilder {
        let m = self.sanitized();
        let mut b = builder.with_inner_size([m.width, m.height]).with_maximized(m.maximized);
        if let (Some(x), Some(y)) = (m.x, m.y) {
            b = b.with_position([x, y]);
        }
        b
    }
}

/// The title bar's state for this run (`EditorApp::view.chrome`).
#[derive(Debug, Default)]
pub struct Chrome {
    /// The mode the window was last set to (the decorations it has).
    pub mode: Mode,
    /// The window's state, read at the start of each frame.
    pub state: WindowState,
    /// Screenshots only: draw the bar as if the window were in this state.
    pub shot_state: Option<WindowState>,
    /// Screenshots only: this mode instead of the setting.
    pub shot_mode: Option<Mode>,
    /// A press on an edge, taken out of the input before egui saw it: the
    /// resize starts this frame.
    pending_resize: Option<ResizeDirection>,
    /// A move or resize was handed to the windowing system, which keeps the
    /// button's release: release it for egui on the next frame.
    release_pending: bool,
    /// Where the window is, for remembering it at exit.
    pub memory: WindowMemory,
}

impl Chrome {
    pub fn new(mode: Mode, memory: WindowMemory) -> Self {
        Self { mode, memory, ..Default::default() }
    }

    /// Whether the app draws the title bar (and the window's edges resize).
    pub fn custom(&self) -> bool {
        self.mode == Mode::Custom
    }

    /// The state the bar is drawn for.
    pub fn shown_state(&self) -> WindowState {
        self.shot_state.unwrap_or(self.state)
    }

    /// The edges resize the window: custom bar, not maximised or fullscreen.
    fn edges_resize(&self) -> bool {
        self.custom() && !self.state.fills_screen()
    }

    /// Before egui sees the frame's input (`raw_input_hook`): a press on a
    /// window edge becomes a resize (egui never sees it, so nothing under
    /// the edge reacts), and after a move or resize the pointer button is
    /// released for egui (the windowing system kept the real release).
    pub fn raw_input(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        use egui::{Event, PointerButton};
        if std::mem::take(&mut self.release_pending) {
            let released = raw
                .events
                .iter()
                .any(|e| matches!(e, Event::PointerButton { button: PointerButton::Primary, pressed: false, .. }));
            let at = ctx.input(|i| i.pointer.latest_pos().or(i.pointer.interact_pos()));
            if let (false, Some(pos)) = (released, at) {
                raw.events.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                });
            }
        }
        if !self.edges_resize() {
            return;
        }
        let window = ctx.content_rect();
        let mut resize = None;
        raw.events.retain(|e| match e {
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } => {
                match platform::resize_direction(window, *pos) {
                    Some(d) => {
                        resize = Some(d);
                        false
                    }
                    None => true,
                }
            }
            _ => true,
        });
        if resize.is_some() {
            self.pending_resize = resize;
        }
    }

    /// Start of each frame: read the window's state, follow the Title bar
    /// setting (live: the decorations switch at once), start a resize asked
    /// for by an edge press, and remember the window's size and position.
    pub fn begin_frame(&mut self, ctx: &egui::Context, wanted: Mode, remember: bool) {
        let was = self.state;
        self.state = WindowState::read(ctx);
        if was != self.state {
            log::debug!("window state: {:?}", self.state);
        }
        let wanted = self.shot_mode.unwrap_or(wanted);
        if wanted != self.mode {
            self.mode = wanted;
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(wanted.decorations()));
        }
        if let Some(d) = self.pending_resize.take()
            && self.edges_resize()
        {
            platform::send(ctx, Op::Resize(d), self.state);
            self.release_pending = true;
        }
        if remember && !self.state.minimized {
            let zoom = ctx.zoom_factor();
            self.memory.maximized = self.state.maximized;
            if !self.state.fills_screen() {
                // The inner size from the content area (Wayland reports no
                // window rectangles), the position where the platform has one.
                let size = ctx.content_rect().size() * zoom;
                self.memory.width = size.x.round();
                self.memory.height = size.y.round();
                if let Some(r) = ctx.input(|i| i.viewport().outer_rect) {
                    self.memory.x = Some((r.left() * zoom).round());
                    self.memory.y = Some((r.top() * zoom).round());
                }
            }
        }
    }

    /// End of each frame: the resize pointer over the window's edges, and a
    /// hairline round a normal window so it has an edge on any desktop
    /// (maximised or fullscreen: none). Square corners always: rounded ones
    /// would need a transparent window.
    ///
    /// In a look with floating panels the hairline is the window's only edge.
    pub fn end_frame(&self, ctx: &egui::Context, theme: &Theme) {
        if !self.custom() || self.shown_state().fills_screen() {
            return;
        }
        let window = ctx.content_rect();
        if self.edges_resize()
            && !ctx.input(|i| i.pointer.any_down())
            && let Some(d) = ctx.input(|i| i.pointer.hover_pos()).and_then(|p| platform::resize_direction(window, p))
        {
            ctx.set_cursor_icon(platform::cursor(d));
        }
        // Over the panels, under menus, popups and dialogs.
        let painter = ctx.layer_painter(egui::LayerId::background());
        let px = 1.0 / ctx.pixels_per_point();
        let edge = Rect::from_min_max(window.min, window.max);
        painter.rect_stroke(edge, 0.0, egui::Stroke::new(px, theme.roles.border_subtle), egui::StrokeKind::Inside);
    }
}

/// The surface under the whole bar: a drag moves the window, a double-click
/// maximises or restores it. Add it before the bar's controls, so they sit
/// on top of it and take their own clicks.
pub fn drag_area(chrome: &mut Chrome, ui: &mut Ui, bar: Rect) -> Response {
    let resp = ui.interact(bar, ui.scope_id().with("void-title-bar"), Sense::click_and_drag());
    let state = chrome.state;
    if resp.double_clicked() {
        platform::send(ui.ctx(), Op::ToggleMaximize, state);
    } else if resp.drag_started_by(egui::PointerButton::Primary) {
        platform::send(ui.ctx(), Op::Move, state);
        chrome.release_pending = true;
    }
    resp
}

/// How focused the window looks (0 = unfocused, 1 = focused), faded.
pub fn focus(ui: &Ui, chrome: &Chrome) -> f32 {
    let id = egui::Id::unique("void-title-focus");
    motion::spring(ui.ctx(), id, chrome.shown_state().focused as u8 as f32, Spring::SNAPPY).clamp(0.0, 1.0)
}

/// The app's pixel-art logo at the start of the bar (`crate::logo`: whole
/// scales, whole pixels). An unfocused window's logo steps back with its
/// name by fading as a whole; its colours are never tinted.
pub fn mark(ui: &mut Ui, focus: f32) {
    let resp = crate::logo::show(ui, crate::logo::TITLE_BAR_SLOT, 0.55 + 0.45 * focus);
    ui.add_space(crate::style::S2);
    resp.on_hover_text("Void Editor");
}

/// Minimise, maximise / restore and close, right to left (call in a
/// right-to-left layout, at the bar's right edge so close is in the corner).
pub fn window_buttons(chrome: &Chrome, ui: &mut Ui, theme: &Theme, focus: f32) {
    let state = chrome.shown_state();
    // A normal window has a hairline round it (`Chrome::end_frame`).
    let outlined = chrome.custom() && !state.fills_screen();
    let ctx = ui.ctx().clone();
    ui.spacing_mut().item_spacing.x = 0.0;
    if window_button(ui, theme, Icon::Close, "Close", true, focus, outlined).clicked() {
        platform::send(&ctx, Op::Close, state);
    }
    let (icon, tip) = if state.fullscreen {
        (Icon::WindowRestore, "Leave full screen")
    } else if state.maximized {
        (Icon::WindowRestore, "Restore")
    } else {
        (Icon::WindowMaximize, "Maximise")
    };
    if window_button(ui, theme, icon, tip, false, focus, outlined).clicked() {
        platform::send(&ctx, Op::ToggleMaximize, state);
    }
    if window_button(ui, theme, Icon::WindowMinimize, "Minimise", false, focus, outlined).clicked() {
        platform::send(&ctx, Op::Minimize, state);
    }
}

/// The box a window button's glyph is centred in: what shows of the button.
/// The bar's 1 pt separator lies under the button (which stops there), and
/// a normal window's 1 px hairline ([`Chrome::end_frame`]) is painted over
/// its top row and, for the close button in the corner, its last column;
/// `window` is the window's rect, `None` when no hairline is drawn
/// (maximised, full screen).
pub(crate) fn glyph_box(button: Rect, window: Option<Rect>, ppp: f32) -> Rect {
    let px = 1.0 / ppp;
    let mut b = button;
    if let Some(w) = window {
        if b.min.y <= w.min.y + px / 2.0 {
            b.min.y += px;
        }
        if b.max.x >= w.max.x - px / 2.0 {
            b.max.x -= px;
        }
    }
    b
}

/// `rect` with its edges moved to the nearest physical pixel edges.
pub(crate) fn snap_to_pixels(rect: Rect, ppp: f32) -> Rect {
    let snap = |v: f32| (v * ppp).round() / ppp;
    Rect::from_min_max(egui::pos2(snap(rect.min.x), snap(rect.min.y)), egui::pos2(snap(rect.max.x), snap(rect.max.y)))
}

/// One window button: the bar's full height, square edges; the fill fades
/// in on hover (close: a deep red with light ink), darkens while pressed.
fn window_button(
    ui: &mut Ui,
    theme: &Theme,
    icon: Icon,
    tip: &str,
    close: bool,
    focus: f32,
    outlined: bool,
) -> Response {
    let r = &theme.roles;
    let size = Vec2::new(BUTTON_W, ui.max_rect().height());
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    // The fill on whole physical pixels (31 pt at 125 % is 38.75 px): no
    // blurred edge. The glyph is centred in what shows of the button (the
    // unsnapped rect: its bottom is where the separator starts).
    let button = rect;
    let rect = snap_to_pixels(rect, ui.ctx().pixels_per_point());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tip));
    if ui.is_rect_visible(rect) {
        let i = motion::interact(ui.ctx(), &resp);
        let (hover, pressed) =
            if close { (theme.danger_fill(), theme.danger_pressed()) } else { (r.widget_hover, r.widget_active) };
        if i.hover > 0.0 {
            let fill = crate::theme::mix(hover, pressed, i.press);
            if crate::looks::is_glass() {
                // A capsule inside the floating bar.
                ui.painter().rect_filled(rect.shrink2(Vec2::new(3.0, 6.0)), 3.0, fill.gamma_multiply(i.hover));
            } else {
                ui.painter().rect_filled(rect, 0.0, fill.gamma_multiply(i.hover));
            }
        }
        let rest = crate::theme::mix(r.text_hint, r.text_secondary, focus);
        let ink = crate::theme::mix(rest, if close { r.on_fill } else { r.text }, i.hover);
        // The close cross is drawn a size smaller so its arms span what the
        // square and the bar span (Phosphor's X fills more of its cell).
        let glyph = if close { crate::design::tokens::icon::SM } else { crate::design::tokens::icon::MD };
        // Ink centred to the pixel in what shows of the button, at every scale
        // (docs/design/titlebar-close).
        let ppp = ui.ctx().pixels_per_point();
        icons::paint_centred(
            ui.painter(),
            glyph_box(button, outlined.then(|| ui.ctx().content_rect()), ppp),
            glyph,
            icon,
            ink,
        );
    }
    resp.on_hover_text(tip)
}
