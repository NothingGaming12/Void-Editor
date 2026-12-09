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

/// The glyph size of `icon` in a bar button: play / pause are the large
/// size (the primary transport action), everything else the default.
pub fn bar_icon_size(icon: Icon) -> f32 {
    use crate::design::tokens::icon;
    if matches!(icon, Icon::Play | Icon::Pause) { icon::LG } else { icon::MD }
}

/// A frameless square icon button for bars and panel headers. The fill and
/// the ink fade in on hover (`design::motion`); pressed darkens the fill;
/// disabled dims the ink. The tooltip is built only when it is shown
/// (these sit in bars drawn every frame).
pub fn icon_button(ui: &mut Ui, theme: &Theme, icon: Icon, tooltip: impl Fn() -> String) -> Response {
    let r = &theme.roles;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(style::ICON_BUTTON), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), tooltip()));
    if ui.is_rect_visible(rect) {
        let i = crate::design::motion::interact(ui.ctx(), &resp);
        if i.hover > 0.0 {
            let fill = crate::theme::mix(r.widget_hover, r.widget_active, i.press);
            ui.painter().rect_filled(rect, style::RADIUS, fill.gamma_multiply(i.hover));
        }
        let ink = if ui.is_enabled() { crate::theme::mix(r.text_secondary, r.text, i.hover) } else { r.text_disabled };
        icons::paint_sized(ui.painter(), rect.center(), bar_icon_size(icon), icon, ink);
    }
    resp.on_hover_ui(|ui| {
        ui.label(tooltip());
    })
}

/// An icon button that stays lit while `on` (snap, proxies, scrub audio):
/// accent ink on the accent fill; hover fades the ink brighter.
pub fn icon_toggle(ui: &mut Ui, theme: &Theme, icon: Icon, on: bool, tooltip: impl Fn() -> String) -> Response {
    let r = &theme.roles;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(style::ICON_BUTTON), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), on, tooltip()));
    if ui.is_rect_visible(rect) {
        let i = crate::design::motion::interact(ui.ctx(), &resp);
        let fill = if on {
            Some(crate::theme::mix(theme.accent_fill(), theme.accent_pressed(), i.press * 0.5))
        } else if i.hover > 0.0 {
            Some(crate::theme::mix(r.widget_hover, r.widget_active, i.press).gamma_multiply(i.hover))
        } else {
            None
        };
        if let Some(fill) = fill {
            ui.painter().rect_filled(rect, style::RADIUS, fill);
        }
        let ink = match (ui.is_enabled(), on) {
            (false, _) => r.text_disabled,
            (true, true) => crate::theme::mix(r.accent, r.accent_hover, i.hover),
            (true, false) => crate::theme::mix(r.text_hint, r.text, i.hover),
        };
        icons::paint_sized(ui.painter(), rect.center(), bar_icon_size(icon), icon, ink);
    }
    resp.on_hover_ui(|ui| {
        ui.label(tooltip());
    })
}

/// A button with an icon before its label (panel headers: "Import").
pub fn icon_text_button(ui: &mut Ui, theme: &Theme, icon: Icon, text: &str, tooltip: impl Fn() -> String) -> Response {
    icon_text(ui, theme, icon, text, style::TEXT_BODY, [style::S6, style::S4, style::S8], tooltip)
}

/// A compact [`icon_text_button`] for tight headers (the timeline's add-track buttons).
pub fn icon_text_chip(ui: &mut Ui, theme: &Theme, icon: Icon, text: &str, tooltip: impl Fn() -> String) -> Response {
    icon_text(ui, theme, icon, text, style::TEXT_SMALL, [style::S4, style::S2, style::S6], tooltip)
}

/// An icon then a label on a widget fill; `pad` is [left, icon-to-text, right].
fn icon_text(
    ui: &mut Ui,
    theme: &Theme,
    icon: Icon,
    text: &str,
    font: f32,
    pad: [f32; 3],
    tooltip: impl Fn() -> String,
) -> Response {
    let r = &theme.roles;
    let galley = ui.painter().layout_no_wrap(text.to_owned(), egui::FontId::proportional(font), r.text);
    let w = pad[0] + style::ICON + pad[1] + galley.size().x + pad[2];
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, ui.spacing().interact_size.y), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
    if ui.is_rect_visible(rect) {
        let i = crate::design::motion::interact(ui.ctx(), &resp);
        let p = ui.painter();
        let fill = crate::theme::mix(crate::theme::mix(r.widget, r.widget_hover, i.hover), r.widget_active, i.press);
        p.rect_filled(rect, style::RADIUS, fill);
        let icon_at = egui::Rect::from_min_size(
            egui::pos2(rect.left() + pad[0], rect.center().y - style::ICON / 2.0),
            Vec2::splat(style::ICON),
        );
        icons::paint(p, icon_at, icon, crate::theme::mix(r.text_secondary, r.text, i.hover));
        p.galley(egui::pos2(icon_at.right() + pad[1], rect.center().y - galley.size().y / 2.0), galley, r.text);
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

// ---- egui's built-in icons, replaced with the icon set. egui paints its own
// combo carets, checkbox ticks, collapsing triangles, submenu arrows (a
// font glyph) and window close crosses as 1 px tessellated lines; these route
// them through `crate::icons` so every icon in the app is crisp and one style.

/// A combo box with the icon set's caret (use instead of `egui::ComboBox::from_id_salt`).
pub fn combo(id: impl std::hash::Hash + std::fmt::Debug) -> egui::ComboBox<'static> {
    egui::ComboBox::from_id_salt(id).icon(combo_icon)
}

/// The caret of a combo box (`egui::ComboBox::icon`).
pub fn combo_icon(ui: &Ui, rect: egui::Rect, visuals: &egui::style::WidgetVisuals, _open: bool) {
    let size = crate::design::tokens::icon::SM;
    icons::paint_sized(ui.painter(), rect.center(), size, Icon::ChevronDown, visuals.fg_stroke.color);
}

/// The open / closed caret of a collapsing header (`egui::CollapsingHeader::icon`).
pub fn collapsing_icon(ui: &mut Ui, openness: f32, response: &Response) {
    let icon = if openness > 0.5 { Icon::ChevronDown } else { Icon::ChevronRight };
    let color = ui.style().interact(response).fg_stroke.color;
    icons::paint_sized(ui.painter(), response.rect.center(), crate::design::tokens::icon::SM, icon, color);
}

/// A submenu entry with the icon set's caret at the right (use instead of a nested `ui.menu_button`).
pub fn submenu<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) {
    use egui::containers::menu::SubMenuButton;
    let caret = egui::AtomKind::closure(|_ui, _args| {
        let size = Vec2::splat(crate::design::tokens::icon::SM);
        egui::IntoSizedResult {
            intrinsic_size: size,
            sized: egui::SizedAtomKind::Paint {
                paint: std::sync::Arc::new(|ui: &Ui, args: egui::AtomPaintArgs| {
                    let size = crate::design::tokens::icon::SM;
                    icons::paint_sized(
                        ui.painter(),
                        args.rect.center(),
                        size,
                        Icon::ChevronRight,
                        args.fallback_text_color,
                    );
                }),
                size,
            },
        }
    });
    SubMenuButton::from_button(egui::Button::new(label).right_text(caret)).ui(ui, add);
}

/// A checkbox with the icon set's tick (use instead of `ui.checkbox`):
/// egui's box and label layout, the tick drawn from `crate::icons`.
pub fn checkbox(ui: &mut Ui, checked: &mut bool, text: impl Into<egui::WidgetText>) -> Response {
    let text: egui::WidgetText = text.into();
    let spacing = ui.spacing();
    let (icon_w, gap, interact_h) = (spacing.icon_width, spacing.icon_spacing, spacing.interact_size.y);
    let has_text = !text.is_empty();
    let wrap_w = ui.available_width() - icon_w - gap;
    let galley = has_text.then(|| text.into_galley(ui, None, wrap_w, egui::TextStyle::Button));
    let text_size = galley.as_ref().map_or(Vec2::ZERO, |g| g.size());
    let w = icon_w + if has_text { gap + text_size.x } else { 0.0 };
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(w, text_size.y.max(interact_h)), Sense::click());
    if resp.clicked() {
        *checked = !*checked;
        resp.mark_changed();
    }
    let label = galley.as_ref().map_or(String::new(), |g| g.text().to_owned());
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), *checked, &label));
    if ui.is_rect_visible(rect) {
        let visuals = *ui.style().interact(&resp);
        // egui's own checkbox frame (fill, stroke, radius per state), so only the tick changes.
        let cs: egui::widget_style::CheckboxStyle = ui.widget_style(resp.id, &egui::class::Classes::default());
        let size = cs.checkbox_size;
        let center = egui::pos2(rect.left() + size / 2.0, rect.center().y);
        let frame = egui::Rect::from_center_size(center, Vec2::splat(size));
        let f = &cs.checkbox_frame;
        let p = ui.painter();
        p.rect(frame.expand(f.inner_margin.left.into()), f.corner_radius, f.fill, f.stroke, StrokeKind::Inside);
        if *checked {
            // The tick's drawing spans about 70 % of its square, which leaves a margin inside the frame.
            icons::paint_sized(p, center, size.round(), Icon::Check, cs.check_stroke.color);
        }
        if let Some(g) = galley {
            let pos = egui::pos2(rect.min.x + icon_w + gap, rect.center().y - g.size().y / 2.0);
            p.galley(pos, g, visuals.text_color());
        }
    }
    resp
}

/// Height of [`window_title`] (title text, padding, rule), for windows with a fixed size.
pub const WINDOW_TITLE_H: f32 = 30.0;

/// A window's title row: the title and a close button from the icon set,
/// then a rule. Windows use `.title_bar(false)` and call this first, instead
/// of egui's title bar (whose close cross is a 1 px painted line).
pub fn window_title(ui: &mut Ui, title: &str, open: &mut bool) {
    let (text, weak) = (ui.visuals().strong_text_color(), ui.visuals().weak_text_color());
    let top = ui.cursor().top();
    ui.horizontal(|ui| {
        ui.set_height(22.0);
        ui.label(RichText::new(title).font(style::semibold(style::TEXT_TITLE)).color(text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icons::button(ui, Icon::Close, 22.0, weak, text, &format!("Close {title}")).clicked() {
                *open = false;
            }
        });
    });
    let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(line.x_range(), line.center().y, ui.visuals().widgets.noninteractive.bg_stroke);
    let used = ui.cursor().top() - top;
    ui.add_space((WINDOW_TITLE_H - used).max(0.0));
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
