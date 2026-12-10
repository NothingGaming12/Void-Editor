//! The title bar's window logic: edge and corner hit-testing, the command
//! each operation sends in each window state, and the bar's widgets driven
//! by synthetic input through a real egui context (what the windowing
//! system receives: `StartDrag`, `BeginResize`, `Maximized`, ...).

use super::platform::{self, CORNER, EDGE, Mode, Op, WindowState};
use super::*;
use egui::viewport::ResizeDirection::*;
use egui::{Event, PointerButton, Pos2, RawInput, ViewportCommand, ViewportId, pos2, vec2};

const WINDOW: Rect = Rect { min: Pos2::ZERO, max: Pos2 { x: 1200.0, y: 800.0 } };

#[test]
fn edges_and_corners_resize_the_right_way() {
    let w = WINDOW;
    let cases = [
        (pos2(600.0, 1.0), Some(North)),
        (pos2(600.0, 798.0), Some(South)),
        (pos2(1.0, 400.0), Some(West)),
        (pos2(1199.0, 400.0), Some(East)),
        (pos2(1.0, 1.0), Some(NorthWest)),
        // A corner zone runs along both edges.
        (pos2(CORNER - 1.0, 1.0), Some(NorthWest)),
        (pos2(1.0, CORNER - 1.0), Some(NorthWest)),
        (pos2(1199.0, 2.0), Some(NorthEast)),
        (pos2(2.0, 799.0), Some(SouthWest)),
        (pos2(1199.0, 799.0), Some(SouthEast)),
        (pos2(1190.0, 799.0), Some(SouthEast)),
        // Just inside the band: the content.
        (pos2(600.0, EDGE + 0.1), None),
        (pos2(EDGE + 0.1, 400.0), None),
        (pos2(600.0, 400.0), None),
        // Outside the window.
        (pos2(-10.0, 400.0), None),
    ];
    for (p, want) in cases {
        assert_eq!(platform::resize_direction(w, p), want, "{p:?}");
    }
}

#[test]
fn each_operation_sends_the_matching_window_command() {
    let normal = WindowState::default();
    let maximized = WindowState { maximized: true, ..normal };
    let fullscreen = WindowState { fullscreen: true, ..normal };
    assert_eq!(platform::command(Op::ToggleMaximize, normal), ViewportCommand::Maximized(true));
    assert_eq!(platform::command(Op::ToggleMaximize, maximized), ViewportCommand::Maximized(false));
    assert_eq!(platform::command(Op::ToggleMaximize, fullscreen), ViewportCommand::Fullscreen(false));
    assert_eq!(platform::command(Op::Minimize, normal), ViewportCommand::Minimized(true));
    assert_eq!(platform::command(Op::Close, normal), ViewportCommand::Close);
    assert_eq!(platform::command(Op::Move, normal), ViewportCommand::StartDrag);
    assert_eq!(platform::command(Op::Resize(SouthEast), normal), ViewportCommand::BeginResize(SouthEast));
    assert!(maximized.fills_screen() && fullscreen.fills_screen() && !normal.fills_screen());
    assert_eq!(Mode::parse("system").map(Mode::decorations), Some(true));
    assert_eq!(Mode::parse("custom").map(Mode::decorations), Some(false));
}

/// A minimal app around the bar: the drag area and the window buttons in a
/// 32-point bar across the top of a 1200 × 800 window.
struct Harness {
    ctx: egui::Context,
    chrome: Chrome,
    theme: Theme,
    time: f64,
}

impl Harness {
    fn new(state: WindowState) -> Self {
        let ctx = egui::Context::default();
        crate::design::set_effects(&ctx, crate::design::Effects { reduce_motion: true, ..Default::default() });
        let mut chrome = Chrome::new(Mode::Custom, WindowMemory::default());
        chrome.state = state;
        Self { ctx, chrome, theme: Theme::load_default(), time: 0.0 }
    }

    /// One frame with `events`; returns the window commands it sent.
    fn frame(&mut self, events: Vec<Event>) -> Vec<ViewportCommand> {
        self.time += 1.0 / 60.0;
        let mut raw =
            RawInput { screen_rect: Some(WINDOW), time: Some(self.time), focused: true, events, ..Default::default() };
        // As in `raw_input_hook`, before egui sees the input.
        self.chrome.raw_input(&self.ctx, &mut raw);
        let state = self.chrome.state;
        let (chrome, theme) = (&mut self.chrome, &self.theme);
        let mut out = self.ctx.run_ui(raw, |ui| {
            let ctx = ui.ctx().clone();
            crate::design::set_effects(&ctx, crate::design::Effects { reduce_motion: true, ..Default::default() });
            chrome.begin_frame(&ctx, Mode::Custom, false);
            chrome.state = state;
            egui::Panel::top("bar").exact_size(HEIGHT).frame(egui::Frame::NONE).show(ui, |ui| {
                let bar = ui.max_rect();
                drag_area(chrome, ui, bar);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    window_buttons(chrome, ui, theme, 1.0);
                });
            });
            egui::CentralPanel::default().show(ui, |ui| {
                // Content that would react to a press near the edge.
                let _ = ui.interact(ui.max_rect(), egui::Id::unique("content"), egui::Sense::click_and_drag());
            });
            chrome.end_frame(&ctx, theme);
        });
        out.textures_delta.clear();
        out.viewport_output.remove(&ViewportId::ROOT).map(|v| v.commands).unwrap_or_default()
    }

    fn press(&mut self, at: Pos2) -> Vec<ViewportCommand> {
        self.frame(vec![
            Event::PointerMoved(at),
            Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            },
        ])
    }

    fn release(&mut self, at: Pos2) -> Vec<ViewportCommand> {
        self.frame(vec![Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }])
    }

    fn pointer_down(&self) -> bool {
        self.ctx.input(|i| i.pointer.primary_down())
    }
}

#[test]
fn dragging_the_empty_bar_moves_the_window_and_releases_after() {
    let mut h = Harness::new(WindowState::default());
    h.frame(vec![]);
    let at = pos2(500.0, 16.0);
    assert!(h.press(at).is_empty(), "a press alone does nothing");
    // The move starts once the pointer has moved like a drag.
    let mut sent = vec![];
    for dx in [2.0, 6.0, 12.0] {
        sent.extend(h.frame(vec![Event::PointerMoved(at + vec2(dx, 0.0))]));
    }
    assert_eq!(sent, vec![ViewportCommand::StartDrag]);
    // The windowing system keeps the real release: the next frame releases
    // the button for egui, so nothing stays pressed.
    assert!(h.pointer_down());
    h.frame(vec![]);
    assert!(!h.pointer_down(), "the button is released after the move");
}

#[test]
fn double_clicking_the_bar_toggles_maximise() {
    for (state, want) in [
        (WindowState::default(), ViewportCommand::Maximized(true)),
        (WindowState { maximized: true, ..Default::default() }, ViewportCommand::Maximized(false)),
        (WindowState { fullscreen: true, ..Default::default() }, ViewportCommand::Fullscreen(false)),
    ] {
        let mut h = Harness::new(state);
        h.frame(vec![]);
        let at = pos2(400.0, 16.0);
        let mut sent = vec![];
        for _ in 0..2 {
            sent.extend(h.press(at));
            sent.extend(h.release(at));
        }
        assert_eq!(sent, vec![want], "{state:?}");
    }
}

#[test]
fn window_buttons_minimise_maximise_and_close() {
    // Right to left from the window's right edge: close, maximise, minimise.
    for (n, want) in [
        (0.5, ViewportCommand::Close),
        (1.5, ViewportCommand::Maximized(true)),
        (2.5, ViewportCommand::Minimized(true)),
    ] {
        let mut h = Harness::new(WindowState::default());
        h.frame(vec![]);
        // Below the top resize band, so this is a click on the button.
        let at = pos2(WINDOW.right() - n * BUTTON_W, 20.0);
        let mut sent = h.press(at);
        sent.extend(h.release(at));
        assert_eq!(sent, vec![want], "button {n}");
    }
}

#[test]
fn edges_resize_and_nothing_under_them_sees_the_press() {
    let mut h = Harness::new(WindowState::default());
    h.frame(vec![]);
    for (at, dir) in [
        (pos2(2.0, 400.0), West),
        (pos2(1198.0, 798.0), SouthEast),
        (pos2(600.0, 1.0), North),
        (pos2(1199.0, 1.0), NorthEast),
    ] {
        let sent = h.press(at);
        assert_eq!(sent, vec![ViewportCommand::BeginResize(dir)], "{at:?}");
        assert!(!h.pointer_down(), "egui never saw the press");
        h.release(at);
    }
    // The top band wins over the close button under it; a press just below it clicks.
    let sent = h.press(pos2(1190.0, 2.0));
    assert_eq!(sent, vec![ViewportCommand::BeginResize(NorthEast)]);
    h.release(pos2(1190.0, 2.0));
}

#[test]
fn a_maximised_or_fullscreen_window_has_no_resize_edges() {
    for state in
        [WindowState { maximized: true, ..Default::default() }, WindowState { fullscreen: true, ..Default::default() }]
    {
        let mut h = Harness::new(state);
        h.frame(vec![]);
        let at = pos2(2.0, 400.0);
        assert!(h.press(at).is_empty(), "{state:?}");
        assert!(h.pointer_down(), "the content gets the press");
        h.release(at);
        // The close button sits in the very corner (Fitts): it closes.
        let corner = pos2(1199.0, 0.5);
        let mut sent = h.press(corner);
        sent.extend(h.release(corner));
        assert_eq!(sent, vec![ViewportCommand::Close], "{state:?}");
    }
}

#[test]
fn system_mode_leaves_the_edges_and_input_alone() {
    let mut h = Harness::new(WindowState::default());
    h.chrome.mode = Mode::System;
    let mut raw = RawInput {
        events: vec![Event::PointerButton {
            pos: pos2(1.0, 400.0),
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        }],
        ..Default::default()
    };
    h.chrome.raw_input(&h.ctx, &mut raw);
    assert_eq!(raw.events.len(), 1, "the press goes to egui");
}

#[test]
fn switching_the_mode_switches_the_decorations_live() {
    let ctx = egui::Context::default();
    let mut chrome = Chrome::new(Mode::Custom, WindowMemory::default());
    let mut sent = vec![];
    for wanted in [Mode::Custom, Mode::System, Mode::System, Mode::Custom] {
        let mut out = ctx.run_ui(RawInput::default(), |ui| chrome.begin_frame(ui.ctx(), wanted, false));
        out.textures_delta.clear();
        let commands = out.viewport_output.remove(&ViewportId::ROOT).map(|v| v.commands).unwrap_or_default();
        sent.extend(commands.into_iter().filter(|c| matches!(c, ViewportCommand::Decorations(_))));
    }
    assert_eq!(sent, vec![ViewportCommand::Decorations(true), ViewportCommand::Decorations(false)]);
}

#[test]
fn the_window_size_is_remembered_unless_maximised() {
    let ctx = egui::Context::default();
    let mut chrome = Chrome::new(Mode::Custom, WindowMemory::default());
    let raw = |rect: Rect, maximized: bool| {
        let mut raw = RawInput { screen_rect: Some(rect), ..Default::default() };
        raw.viewports.entry(ViewportId::ROOT).or_default().maximized = Some(maximized);
        raw
    };
    let run = |raw: RawInput, chrome: &mut Chrome| {
        let mut out = ctx.run_ui(raw, |ui| chrome.begin_frame(ui.ctx(), Mode::Custom, true));
        out.textures_delta.clear();
    };
    run(raw(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0)), false), &mut chrome);
    assert_eq!((chrome.memory.width, chrome.memory.height, chrome.memory.maximized), (1280.0, 720.0, false));
    // Maximised: the normal size is kept for restoring, the flag is set.
    run(raw(Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0)), true), &mut chrome);
    assert_eq!((chrome.memory.width, chrome.memory.height, chrome.memory.maximized), (1280.0, 720.0, true));
}
