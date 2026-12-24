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
        .constrain_to(crate::widgets::dialog_area(ctx))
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
            // The hint under the list takes two lines in the pixel look.
            let foot = if crate::looks::is_pixel() { 46.0 } else { 22.0 };
            let room = (ui.available_height() - foot).max(60.0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(room).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                // New edits fade in at the end; the current state's highlight
                // slides to the step jumped to (painted behind the rows).
                let list = egui::Id::unique("history-list");
                let continuing = crate::design::motion::list_begin(ui.ctx(), list);
                let origin = ui.cursor().top();
                let highlight = [ui.painter().add(egui::Shape::Noop), ui.painter().add(egui::Shape::Noop)];
                let mut current_rect = None;
                // State 0 is "before the first edit kept", then one row per edit.
                for state in 0..=steps.len() {
                    crate::design::motion::list_item(ui, list.with(state), origin, continuing, |ui| {
                        let (text, label) = if state == 0 {
                            ("Start".to_string(), "Before the first edit")
                        } else {
                            (steps[state - 1].clone(), "")
                        };
                        let (rect, resp) =
                            ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
                        let is_current = state == current;
                        if is_current {
                            current_rect = Some(rect);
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
                    });
                }
                if let Some(rect) = current_rect {
                    let id = egui::Id::unique("history-highlight");
                    if !continuing {
                        // A window that just opened shows it in place.
                        crate::design::motion::reset(ui.ctx(), id);
                    }
                    let snappy = crate::design::tokens::Spring::SNAPPY;
                    let y = crate::design::motion::spring(ui.ctx(), id, rect.top() - origin, snappy);
                    let rect = rect.translate(Vec2::new(0.0, origin + y - rect.top()));
                    let bar = egui::Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height()));
                    let p = ui.painter();
                    p.set(
                        highlight[0],
                        egui::Shape::rect_filled(rect, crate::style::RADIUS_SMALL, theme.accent_fill()),
                    );
                    p.set(highlight[1], egui::Shape::rect_filled(bar, 0.0, r.accent));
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
