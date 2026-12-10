//! The undo history window: every edit of the session by name, the current
//! state marked, and a click on an entry jumps to the state after that edit.
//!
//! The data is [`crate::history::History`]; jumping undoes or redoes step by
//! step, so nothing is lost and the states ahead stay reachable until a new
//! edit is made.

use crate::app::EditorApp;
use egui::{Align2, RichText, Sense, Vec2};

/// Row height of the list.
const ROW_H: f32 = 22.0;

/// Show the window while `app.windows.show_history` is on.
pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.windows.show_history {
        return;
    }
    let theme = app.theme.clone();
    let r = &theme.roles;
    let steps: Vec<String> = app.history.steps().into_iter().map(str::to_string).collect();
    let current = app.history.position();
    let mut jump: Option<usize> = None;
    let mut open = true;
    egui::Window::new("Undo history")
        .title_bar(false)
        .default_size(Vec2::new(280.0, 360.0))
        .default_pos(egui::pos2(ctx.content_rect().right() - 320.0, 80.0))
        .resizable(true)
        .collapsible(false)
        .show(ctx, |ui| {
            crate::widgets::window_title(ui, "Undo history", &mut open);
            if steps.is_empty() {
                crate::widgets::hint(ui, &theme, "No edits yet.");
                return;
            }
            let scrolled_to = ui.make_persistent_id("history-scrolled-to");
            let last: Option<usize> = ui.data(|d| d.get_temp(scrolled_to));
            let room = (ui.available_height() - 22.0).max(60.0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(room).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                // State 0 is "before the first edit kept", then one row per edit.
                for state in 0..=steps.len() {
                    let (text, label) = if state == 0 {
                        ("Start".to_string(), "Before the first edit")
                    } else {
                        (steps[state - 1].clone(), "")
                    };
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
                    let is_current = state == current;
                    if is_current {
                        ui.painter().rect_filled(rect, crate::style::RADIUS_SMALL, theme.accent_fill());
                        let bar = egui::Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height()));
                        ui.painter().rect_filled(bar, 0.0, r.accent);
                        if last != Some(current) {
                            ui.scroll_to_rect(rect, None);
                        }
                    } else {
                        let hover = crate::widgets::row_hover(ui, &resp);
                        if hover > 0.0 {
                            let fill = r.widget_hover.gamma_multiply(hover);
                            ui.painter().rect_filled(rect, crate::style::RADIUS_SMALL, fill);
                        }
                    }
                    // Edits that were undone and could be redone are dimmed.
                    let color = if is_current {
                        r.text
                    } else if state > current {
                        r.text_disabled
                    } else {
                        r.text_hint
                    };
                    ui.painter().text(
                        rect.left_center() + Vec2::new(10.0, 0.0),
                        Align2::LEFT_CENTER,
                        text,
                        crate::style::mono(crate::style::TEXT_SMALL),
                        color,
                    );
                    if is_current {
                        ui.painter().text(
                            rect.right_center() - Vec2::new(8.0, 0.0),
                            Align2::RIGHT_CENTER,
                            "now",
                            crate::style::mono(crate::style::TEXT_MICRO),
                            r.accent,
                        );
                    }
                    let resp = if label.is_empty() { resp } else { resp.on_hover_text(label) };
                    if resp.clicked() && !is_current {
                        jump = Some(state);
                    }
                }
            });
            ui.data_mut(|d| d.insert_temp(scrolled_to, current));
            ui.label(
                RichText::new("Click a step to go back (or forward) to it.")
                    .size(crate::style::TEXT_MICRO)
                    .color(r.text_disabled),
            );
        });
    if let Some(state) = jump {
        app.jump_history(state);
    }
    app.windows.show_history = open;
}
