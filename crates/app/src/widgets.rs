//! Shared widgets: one look for buttons, toggles, property rows, sections and
//! dialog chrome, so panels and dialogs don't each invent their own.

use crate::icons::{self, Icon};
use crate::style;
use crate::theme::Theme;
use egui::{Align, Color32, Layout, Response, RichText, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo};

/// A text button painted with explicit colours (primary / danger buttons).
fn filled_button(ui: &mut Ui, text: &str, fill: Color32, hover: Color32, ink: Color32, focus: Color32) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), style::semibold(style::TEXT_BODY), ink);
    let size = Vec2::new(galley.size().x + 2.0 * style::S12, ui.spacing().interact_size.y);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let bg = if resp.is_pointer_button_down_on() || resp.hovered() { hover } else { fill };
        let bg = if ui.is_enabled() { bg } else { bg.gamma_multiply(ui.visuals().disabled_alpha) };
        p.rect_filled(rect, style::RADIUS, bg);
        if resp.has_focus() {
            p.rect_stroke(rect.expand(2.0), style::RADIUS + 2.0, Stroke::new(1.0, focus), StrokeKind::Inside);
        }
        p.galley(rect.center() - galley.size() / 2.0, galley, ink);
    }
    resp
}

/// The one accent-filled button of a dialog or bar (Export, Create, Add).
pub fn primary_button(ui: &mut Ui, theme: &Theme, text: &str) -> Response {
    let r = &theme.roles;
    filled_button(ui, text, r.accent, r.accent_hover, r.on_accent, r.accent_hover)
}

/// A destructive action: quiet until hovered, then filled in the danger colour.
pub fn danger_button(ui: &mut Ui, theme: &Theme, text: &str) -> Response {
    let r = &theme.roles;
    let galley = ui.painter().layout_no_wrap(text.to_owned(), egui::FontId::proportional(style::TEXT_BODY), r.danger);
    let size = Vec2::new(galley.size().x + 2.0 * style::S8, ui.spacing().interact_size.y);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
    if ui.is_rect_visible(rect) {
        let hot = resp.hovered() || resp.has_focus();
        let p = ui.painter();
        p.rect_filled(rect, style::RADIUS, if hot { r.danger } else { r.widget });
        p.galley_with_override_text_color(
            rect.center() - galley.size() / 2.0,
            galley,
            if hot { r.on_accent } else { r.danger },
        );
    }
    resp
}

/// A frameless square icon button for bars and panel headers. The tooltip is
/// built only when it is shown (these sit in bars drawn every frame).
pub fn icon_button(ui: &mut Ui, theme: &Theme, icon: Icon, tooltip: impl Fn() -> String) -> Response {
    let r = &theme.roles;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(style::ICON_BUTTON), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), tooltip()));
    if ui.is_rect_visible(rect) {
        let down = resp.is_pointer_button_down_on();
        if resp.hovered() || down {
            ui.painter().rect_filled(rect, style::RADIUS, if down { r.widget_active } else { r.widget_hover });
        }
        let ink = if !ui.is_enabled() {
            r.text_disabled
        } else if resp.hovered() {
            r.text
        } else {
            r.text_secondary
        };
        icons::paint(ui.painter(), icon_rect(rect), icon, ink);
    }
    resp.on_hover_ui(|ui| {
        ui.label(tooltip());
    })
}

/// An icon button that stays lit while `on` (snap, proxies, scrub audio).
pub fn icon_toggle(ui: &mut Ui, theme: &Theme, icon: Icon, on: bool, tooltip: impl Fn() -> String) -> Response {
    let r = &theme.roles;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(style::ICON_BUTTON), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), on, tooltip()));
    if ui.is_rect_visible(rect) {
        let fill = match (on, resp.hovered()) {
            (true, _) => Some(theme.accent_fill()),
            (false, true) => Some(r.widget_hover),
            (false, false) => None,
        };
        if let Some(fill) = fill {
            ui.painter().rect_filled(rect, style::RADIUS, fill);
        }
        let ink = match (on, resp.hovered()) {
            (true, true) => r.accent_hover,
            (true, false) => r.accent,
            (false, true) => r.text,
            (false, false) => r.text_hint,
        };
        icons::paint(ui.painter(), icon_rect(rect), icon, ink);
    }
    resp.on_hover_ui(|ui| {
        ui.label(tooltip());
    })
}

fn icon_rect(button: egui::Rect) -> egui::Rect {
    egui::Rect::from_center_size(button.center(), Vec2::splat(style::ICON))
}

/// A button with an icon before its label (panel headers: "Import").
pub fn icon_text_button(ui: &mut Ui, theme: &Theme, icon: Icon, text: &str, tooltip: impl Fn() -> String) -> Response {
    let r = &theme.roles;
    let galley = ui.painter().layout_no_wrap(text.to_owned(), egui::FontId::proportional(style::TEXT_BODY), r.text);
    let w = style::S6 + style::ICON + style::S4 + galley.size().x + style::S8;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, ui.spacing().interact_size.y), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, style::RADIUS, if resp.hovered() { r.widget_hover } else { r.widget });
        let icon_at = egui::Rect::from_min_size(
            egui::pos2(rect.left() + style::S6, rect.center().y - style::ICON / 2.0),
            Vec2::splat(style::ICON),
        );
        icons::paint(p, icon_at, icon, r.text_secondary);
        p.galley(egui::pos2(icon_at.right() + style::S4, rect.center().y - galley.size().y / 2.0), galley, r.text);
    }
    resp.on_hover_ui(|ui| {
        ui.label(tooltip());
    })
}

/// Panel title: the semibold line at the top of a panel.
pub fn panel_title(ui: &mut Ui, theme: &Theme, text: &str) -> Response {
    ui.label(RichText::new(text).font(style::semibold(style::TEXT_BODY)).color(theme.roles.text_secondary))
}

/// Section header inside a panel: a hairline, then a semibold caption.
pub fn section(ui: &mut Ui, theme: &Theme, title: &str) -> Response {
    ui.add_space(style::S6);
    let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, theme.roles.border_subtle));
    ui.add_space(style::S2);
    ui.label(RichText::new(title).font(style::semibold(style::TEXT_SMALL)).color(theme.roles.text_secondary))
}

/// Section header with a control at the right (a Reset button); `tip` shows
/// when hovering the title.
pub fn section_with<R>(ui: &mut Ui, theme: &Theme, title: &str, tip: &str, right: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(style::S6);
    let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, theme.roles.border_subtle));
    ui.add_space(style::S2);
    ui.horizontal(|ui| {
        let title =
            ui.label(RichText::new(title).font(style::semibold(style::TEXT_SMALL)).color(theme.roles.text_secondary));
        if !tip.is_empty() {
            title.on_hover_text(tip);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), right).inner
    })
    .inner
}

/// A number field (or any widget drawn with button visuals) as a sunken well
/// with a hairline border, so values read as fields and not as buttons.
pub fn field(ui: &mut Ui, widget: impl egui::Widget) -> Response {
    let saved = (ui.visuals().widgets.inactive, ui.spacing().interact_size.x);
    let (well, edge) = (ui.visuals().extreme_bg_color, ui.visuals().widgets.noninteractive.bg_stroke);
    let inactive = &mut ui.visuals_mut().widgets.inactive;
    inactive.weak_bg_fill = well;
    inactive.bg_fill = well;
    inactive.bg_stroke = edge;
    ui.spacing_mut().interact_size.x = 60.0;
    let resp = ui.add(widget);
    ui.visuals_mut().widgets.inactive = saved.0;
    ui.spacing_mut().interact_size.x = saved.1;
    resp
}

/// The label of a property row, in a fixed column (clipped if it is too long).
pub fn row_label(ui: &mut Ui, label: &str, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(style::LABEL_W.min(ui.available_width() * 0.5), ui.spacing().interact_size.y),
        Sense::hover(),
    );
    ui.painter().with_clip_rect(rect).text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(style::TEXT_BODY),
        color,
    );
}

/// A property row: the label in a fixed column, the control right-aligned.
pub fn prop_row<R>(ui: &mut Ui, theme: &Theme, label: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        row_label(ui, label, theme.roles.text_hint);
        ui.with_layout(Layout::right_to_left(Align::Center), control).inner
    })
    .inner
}

/// A read-only property row.
pub fn value_row(ui: &mut Ui, theme: &Theme, label: &str, value: impl Into<String>) {
    let value = value.into();
    prop_row(ui, theme, label, |ui| {
        ui.add(
            egui::Label::new(RichText::new(value).font(style::mono(style::TEXT_SMALL)).color(theme.roles.text))
                .truncate(),
        );
    });
}

/// Small hint text under a control.
pub fn hint(ui: &mut Ui, theme: &Theme, text: impl Into<String>) -> Response {
    ui.label(RichText::new(text).size(style::TEXT_MICRO).color(theme.roles.text_disabled))
}

/// A status line: a coloured dot, then small text in the same colour.
pub fn status_dot(ui: &mut Ui, color: Color32, text: impl Into<String>) -> Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = style::S4;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(6.0, 12.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 2.5, color);
        ui.add(egui::Label::new(RichText::new(text).size(style::TEXT_MICRO).color(color)).truncate())
    })
    .inner
}

/// One choice out of a few, as joined segments. Returns true when it changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, theme: &Theme, value: &mut T, options: &[(T, &str)]) -> bool {
    let r = &theme.roles;
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        let n = options.len();
        for (i, &(option, text)) in options.iter().enumerate() {
            let on = *value == option;
            let ink = if on { r.accent } else { r.text_secondary };
            let galley =
                ui.painter().layout_no_wrap(text.to_owned(), egui::FontId::proportional(style::TEXT_BODY), ink);
            let size = Vec2::new(galley.size().x + 2.0 * style::S8, ui.spacing().interact_size.y);
            let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
            resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, ui.is_enabled(), on, text));
            if ui.is_rect_visible(rect) {
                let rad = style::RADIUS as u8;
                let radius = egui::CornerRadius {
                    nw: if i == 0 { rad } else { 0 },
                    sw: if i == 0 { rad } else { 0 },
                    ne: if i + 1 == n { rad } else { 0 },
                    se: if i + 1 == n { rad } else { 0 },
                };
                let fill = if on {
                    theme.accent_fill()
                } else if resp.hovered() {
                    r.widget_hover
                } else {
                    r.widget
                };
                let p = ui.painter();
                p.rect_filled(rect, radius, fill);
                if resp.has_focus() {
                    p.rect_stroke(rect, radius, Stroke::new(1.0, r.accent), StrokeKind::Inside);
                }
                p.galley(rect.center() - galley.size() / 2.0, galley, ink);
            }
            if resp.clicked() && !on {
                *value = option;
                changed = true;
            }
        }
    });
    changed
}

/// A keyboard shortcut drawn as a key cap ("Ctrl+K").
pub fn key_cap(ui: &mut Ui, theme: &Theme, text: &str) {
    let r = &theme.roles;
    let galley = ui.painter().layout_no_wrap(text.to_owned(), style::mono(style::TEXT_MICRO), r.text_secondary);
    let (rect, _) = ui.allocate_exact_size(galley.size() + Vec2::new(2.0 * style::S4, style::S4), Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, style::RADIUS_SMALL, r.widget);
        p.rect_stroke(rect, style::RADIUS_SMALL, Stroke::new(1.0, r.border), StrokeKind::Inside);
        p.galley(rect.center() - galley.size() / 2.0, galley, r.text_secondary);
    }
}

/// A non-modal dialog window that always fits its content: it shrinks again
/// when the content gets smaller (the Export dialog's Advanced -> Simple),
/// instead of keeping the largest size it ever had.
pub fn dialog_window(title: &str, width: f32) -> egui::Window<'_> {
    egui::Window::new(title).collapsible(false).resizable(false).auto_sized().min_width(width).max_width(width)
}

/// A modal dialog with the window frame (raised fill, outline, shadow, 12 px padding).
pub fn modal(ctx: &egui::Context, id: egui::Id) -> egui::Modal {
    egui::Modal::new(id).frame(egui::Frame::window(&ctx.global_style()))
}

/// Title line of a modal dialog (windows have their own title bar).
pub fn dialog_title(ui: &mut Ui, theme: &Theme, title: &str) {
    ui.label(RichText::new(title).font(style::semibold(style::TEXT_TITLE)).color(theme.roles.text));
    ui.add_space(style::S6);
}

/// Dialog body sizing: taller controls and roomier rows than panels.
pub fn dialog_spacing(ui: &mut Ui) {
    ui.spacing_mut().interact_size.y = style::DIALOG_CONTROL_H;
    ui.spacing_mut().item_spacing = Vec2::new(style::S8, style::S6);
    ui.spacing_mut().button_padding = Vec2::new(style::S12, style::S4);
}

/// Dialog footer: a rule, then the buttons right-aligned. `buttons` adds them
/// right to left, so add the primary button first and Cancel after it.
pub fn dialog_footer<R>(ui: &mut Ui, theme: &Theme, buttons: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(style::S8);
    let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, theme.roles.border_subtle));
    ui.add_space(style::S6);
    // One row tall: a right-to-left layout straight in the dialog would centre
    // the buttons in all the height left over, so a window that had been taller
    // (Export: Advanced -> Simple) kept its size with the buttons in mid-air.
    let row = Vec2::new(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), buttons).inner
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run one frame with a click at `at` (press on the first pass, release on the second).
    fn click(ctx: &egui::Context, at: egui::Pos2, mut ui_fn: impl FnMut(&mut Ui)) {
        for pressed in [true, false] {
            let mut input = egui::RawInput::default();
            input.events.push(egui::Event::PointerMoved(at));
            input.events.push(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
            let mut out = ctx.run_ui(input, |ui| ui_fn(ui));
            out.textures_delta.clear(); // no renderer in tests
        }
    }

    fn context() -> (egui::Context, Theme) {
        let ctx = egui::Context::default();
        let theme = Theme::load_default();
        style::install_fonts(&ctx);
        style::apply(&ctx, &theme);
        (ctx, theme)
    }

    #[test]
    fn segmented_control_switches_on_click() {
        let (ctx, theme) = context();
        let mut value = 0;
        let mut rects = vec![];
        // Lay out once to learn where the segments are.
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let before = ui.cursor().min;
            segmented(ui, &theme, &mut value, &[(0, "Simple"), (1, "Advanced")]);
            rects.push(before);
        });
        out.textures_delta.clear();
        let second = rects[0] + Vec2::new(90.0, 10.0);
        let mut changed = false;
        click(&ctx, second, |ui| {
            changed |= segmented(ui, &theme, &mut value, &[(0, "Simple"), (1, "Advanced")]);
        });
        assert!(changed);
        assert_eq!(value, 1);
    }

    #[test]
    fn buttons_click_and_toggles_report() {
        let (ctx, theme) = context();
        let origin = std::cell::Cell::new(egui::Pos2::ZERO);
        let (mut primary, mut toggle) = (false, false);
        let mut show = |ui: &mut Ui| {
            origin.set(ui.cursor().min);
            ui.horizontal(|ui| {
                primary |= primary_button(ui, &theme, "Export").clicked();
                toggle |= icon_toggle(ui, &theme, Icon::Snap, true, || "Snap".into()).clicked();
            });
        };
        // egui hit-tests against the previous frame's widgets: lay out once first.
        let mut out = ctx.run_ui(Default::default(), &mut show);
        out.textures_delta.clear();
        let at = origin.get() + Vec2::new(10.0, 10.0);
        click(&ctx, at, &mut show);
        assert!(primary && !toggle);
    }

    /// A dialog window shrinks back when its content does (Advanced -> Simple).
    #[test]
    fn dialog_windows_fit_their_content() {
        let (ctx, theme) = context();
        let height = |rows: usize| {
            let mut rect = None;
            for _ in 0..3 {
                let mut out = ctx.run_ui(Default::default(), |ui| {
                    rect = dialog_window("Export", 300.0)
                        .show(ui.ctx(), |ui| {
                            for i in 0..rows {
                                ui.label(format!("row {i}"));
                            }
                            dialog_footer(ui, &theme, |ui| primary_button(ui, &theme, "Export"));
                        })
                        .map(|r| r.response.rect);
                });
                out.textures_delta.clear();
            }
            rect.expect("window shown").height()
        };
        let simple = height(5);
        let advanced = height(20);
        let simple_again = height(5);
        assert!(advanced > simple + 100.0, "{simple} {advanced}");
        assert!((simple_again - simple).abs() < 1.0, "kept the advanced size: {simple} -> {simple_again}");
    }
}
