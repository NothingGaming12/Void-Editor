//! Shared widgets: one look for buttons, toggles, property rows, sections and
//! dialog chrome, so panels and dialogs don't each invent their own.

use crate::icons::{self, Icon};
use crate::style;
use crate::theme::Theme;
use egui::{Align, Color32, Layout, Response, RichText, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo};

/// A text button painted with explicit colours (primary / danger buttons):
/// `rest` fades to `hover` under the pointer and shows `pressed` while held.
/// Keyboard focus is drawn by [`focus_ring`], like every other control.
fn filled_button(ui: &mut Ui, text: &str, colors: [Color32; 4], ink_hover: Color32, bold: bool) -> Response {
    let [rest, hover, pressed, ink] = colors;
    let font = if bold { style::semibold(style::TEXT_BODY) } else { egui::FontId::proportional(style::TEXT_BODY) };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, ink);
    let pad = if ui.spacing().interact_size.y > style::CONTROL_H { style::S12 } else { style::S8 + style::S2 };
    let size = Vec2::new(galley.size().x + 2.0 * pad, ui.spacing().interact_size.y);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
    if ui.is_rect_visible(rect) {
        let i = crate::design::motion::interact(ui.ctx(), &resp);
        let mut bg = crate::theme::mix(crate::theme::mix(rest, hover, i.hover), pressed, i.press);
        let mut ink = crate::theme::mix(ink, ink_hover, i.hover);
        if !ui.is_enabled() {
            let a = ui.visuals().disabled_alpha;
            (bg, ink) = (bg.gamma_multiply(a), ink.gamma_multiply(a));
        }
        let p = ui.painter();
        p.rect_filled(rect, style::RADIUS, bg);
        p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, ink);
    }
    resp
}

/// The one accent-filled button of a dialog or bar (Export, Create, Add).
pub fn primary_button(ui: &mut Ui, theme: &Theme, text: &str) -> Response {
    let r = &theme.roles;
    filled_button(ui, text, [r.accent, r.accent_hover, theme.accent_pressed(), r.on_accent], r.on_accent, true)
}

/// A destructive action: quiet until hovered, then filled in the danger colour.
pub fn danger_button(ui: &mut Ui, theme: &Theme, text: &str) -> Response {
    let r = &theme.roles;
    let pressed = crate::theme::mix(r.danger, r.letterbox, 0.18);
    filled_button(ui, text, [r.widget, r.danger, pressed, r.danger], r.on_accent, false)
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
            (true, false) => crate::theme::mix(r.text_secondary, r.text, i.hover),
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

/// The header row of a side panel: one control-high row (a title, tabs, a
/// button at the right), then a rule. Every panel's first row has the same
/// height and the same rule under it, so the panels line up across the window.
pub fn panel_header<R>(ui: &mut Ui, theme: &Theme, add: impl FnOnce(&mut Ui) -> R) -> R {
    let row = Vec2::new(ui.available_width(), style::CONTROL_H);
    let inner = ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), add).inner;
    ui.add_space(style::S6 - ui.spacing().item_spacing.y);
    rule(ui, theme);
    ui.add_space(style::S6 - ui.spacing().item_spacing.y);
    inner
}

/// Panel title: the semibold name of a panel in its header row, in the
/// secondary ink (the content's own heading below it is the strong line).
pub fn panel_title(ui: &mut Ui, theme: &Theme, text: &str) -> Response {
    ui.label(RichText::new(text).font(style::semibold(style::TEXT_BODY)).color(theme.roles.text_secondary))
}

/// A 1 px rule across the available width (`border_subtle`).
pub fn rule(ui: &mut Ui, theme: &Theme) {
    let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    let y = ui.painter().round_to_pixel_center(line.center().y);
    ui.painter().hline(line.x_range(), y, Stroke::new(1.0, theme.roles.border_subtle));
}

/// The space and rule that open a section: 12 px between sections, 8 px
/// from the rule to the title (`item_spacing` included).
fn section_rule(ui: &mut Ui, theme: &Theme) {
    let gap = ui.spacing().item_spacing.y;
    ui.add_space((style::S12 - gap).max(0.0));
    rule(ui, theme);
    ui.add_space((style::S8 - gap).max(0.0));
}

fn section_text(title: &str, theme: &Theme) -> RichText {
    RichText::new(title).font(style::semibold(style::TEXT_BODY)).color(theme.roles.text)
}

/// Section header inside a panel: a hairline, then a semibold title.
pub fn section(ui: &mut Ui, theme: &Theme, title: &str) -> Response {
    section_rule(ui, theme);
    ui.label(section_text(title, theme))
}

/// Section header with a control at the right (a Reset button); `tip` shows
/// when hovering the title.
pub fn section_with<R>(ui: &mut Ui, theme: &Theme, title: &str, tip: &str, right: impl FnOnce(&mut Ui) -> R) -> R {
    section_rule(ui, theme);
    // The title row is as high as the text, so the section reads the same with or without a control.
    let h = ui.text_style_height(&egui::TextStyle::Body);
    let row = Vec2::new(ui.available_width(), h);
    ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
        let title = ui.label(section_text(title, theme));
        if !tip.is_empty() {
            title.on_hover_text(tip);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().interact_size.y = h;
            ui.spacing_mut().button_padding.y = 0.0;
            right(ui)
        })
        .inner
    })
    .inner
}

/// A number field (or any widget drawn with button visuals) as a sunken well
/// with a hairline border, so values read as fields and not as buttons: the
/// border brightens on hover and turns accent while dragged.
pub fn field(ui: &mut Ui, widget: impl egui::Widget) -> Response {
    field_min(ui, widget, 60.0)
}

/// [`field`] at least `min_width` wide (a column of fields with one edge).
pub fn field_min(ui: &mut Ui, widget: impl egui::Widget, min_width: f32) -> Response {
    let w = &ui.visuals().widgets;
    let saved = ([w.inactive, w.hovered, w.active], ui.spacing().interact_size.x);
    let (subtle, edge) = (w.noninteractive.bg_stroke.color, w.hovered.bg_stroke.color);
    let v = ui.visuals_mut();
    let (well, accent) = (v.extreme_bg_color, v.selection.stroke.color);
    for (w, edge) in
        [(&mut v.widgets.inactive, subtle), (&mut v.widgets.hovered, edge), (&mut v.widgets.active, accent)]
    {
        w.weak_bg_fill = well;
        w.bg_fill = well;
        w.bg_stroke = Stroke::new(1.0, edge);
    }
    ui.spacing_mut().interact_size.x = min_width;
    let resp = ui.add(widget);
    let w = &mut ui.visuals_mut().widgets;
    [w.inactive, w.hovered, w.active] = saved.0;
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

/// A slider: a slim rail with a small knob, then the value in a number
/// field like every other field. egui sizes a slider's knob from the row
/// height (a 21 px ring in a dialog row) and draws its value box as a
/// button; this keeps the rail 14 px high and the value a real field.
pub fn slider<N: egui::emath::Numeric>(
    ui: &mut Ui,
    r: &crate::theme::Roles,
    value: &mut N,
    range: std::ops::RangeInclusive<N>,
    suffix: &str,
    logarithmic: bool,
) -> Response {
    // The value field sits at the outer edge: after the rail in a left-to-right
    // row, first (rightmost) in a right-aligned property row, so fields line up.
    let rtl = ui.layout().prefer_right_to_left();
    let (lo, hi) = (range.start().to_f64(), range.end().to_f64());
    let number = |ui: &mut Ui, value: &mut N| {
        let mut drag = egui::DragValue::new(value).range(range.clone()).suffix(suffix);
        if !N::INTEGRAL {
            drag = drag.speed((hi - lo) / 300.0).max_decimals(2);
        }
        field_min(ui, drag, 80.0)
    };
    let rail = |ui: &mut Ui, value: &mut N| {
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 14.0;
            let v = ui.visuals_mut();
            // The rail and the resting knob share `inactive.bg_fill` in egui.
            v.widgets.inactive.bg_fill = r.border;
            v.widgets.inactive.fg_stroke = Stroke::new(1.0, r.text_secondary);
            v.widgets.hovered.bg_fill = r.widget_active;
            v.widgets.active.bg_fill = r.widget_active;
            v.widgets.active.fg_stroke = Stroke::new(1.0, r.accent);
            v.selection.bg_fill = crate::theme::mix(r.panel, r.accent, 0.55);
            ui.add(egui::Slider::new(value, range.clone()).show_value(false).logarithmic(logarithmic))
        })
        .inner
    };
    ui.horizontal(|ui| {
        if rtl {
            let f = number(ui, value);
            f | rail(ui, value)
        } else {
            let s = rail(ui, value);
            s | number(ui, value)
        }
    })
    .inner
}

/// One choice out of a few, as segments in a sunken track (tabs, Simple /
/// Advanced, proxy quality). The chosen segment is a raised neutral chip that
/// slides to the new choice; the accent stays for states that need it.
/// Returns true when it changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, theme: &Theme, value: &mut T, options: &[(T, &str)]) -> bool {
    segmented_impl(ui, theme, value, options, |_| None)
}

/// [`segmented`] with a tooltip per option (`tips[i]` for `options[i]`; empty = none).
pub fn segmented_tips<T: PartialEq + Copy>(
    ui: &mut Ui,
    theme: &Theme,
    value: &mut T,
    options: &[(T, &str)],
    tips: &[&str],
) -> bool {
    segmented_impl(ui, theme, value, options, |i| tips.get(i).copied().filter(|t| !t.is_empty()))
}

fn segmented_impl<'t, T: PartialEq + Copy>(
    ui: &mut Ui,
    theme: &Theme,
    value: &mut T,
    options: &[(T, &str)],
    tip: impl Fn(usize) -> Option<&'t str>,
) -> bool {
    let r = &theme.roles;
    let font = egui::FontId::proportional(style::TEXT_BODY);
    let inset = style::S2;
    let h = ui.spacing().interact_size.y;
    let galleys: Vec<_> =
        options.iter().map(|(_, text)| ui.painter().layout_no_wrap((*text).to_owned(), font.clone(), r.text)).collect();
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + 2.0 * style::S8).collect();
    // Stable from frame to frame (the place in the layout), not from the position on screen.
    let id = ui.next_auto_id().with("segmented");
    let (track, _) = ui.allocate_exact_size(Vec2::new(widths.iter().sum::<f32>() + 2.0 * inset, h), Sense::hover());
    let mut changed = false;
    let mut x = track.left() + inset;
    let mut chosen = None;
    let mut segments = Vec::with_capacity(options.len());
    for (i, &(option, text)) in options.iter().enumerate() {
        let rect = egui::Rect::from_min_size(egui::pos2(x, track.top() + inset), Vec2::new(widths[i], h - 2.0 * inset));
        x += widths[i];
        let mut resp = ui.interact(rect, id.with(i), Sense::click());
        if let Some(t) = tip(i) {
            resp = resp.on_hover_text(t);
        }
        let on = *value == option;
        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, ui.is_enabled(), on, text));
        if resp.clicked() && !on {
            *value = option;
            changed = true;
        }
        if *value == option {
            chosen = Some(rect.left());
        }
        segments.push((rect, resp));
    }
    if ui.is_rect_visible(track) {
        let p = ui.painter();
        let outer = style::RADIUS;
        p.rect(track, outer, r.field, Stroke::new(1.0, r.border_subtle), StrokeKind::Inside);
        // The chip slides between segments (no animation the first time it is drawn).
        let inner = crate::design::tokens::radius::nested(outer, inset - 1.0);
        if let Some(target) = chosen {
            use crate::design::{motion::spring, tokens::Spring};
            // Relative to the track, so scrolling the panel never makes the chip lag behind.
            let w = segments.iter().find(|(rect, _)| rect.left() == target).map_or(0.0, |(rect, _)| rect.width());
            let left = track.left() + spring(ui.ctx(), id, target - track.left(), Spring::SNAPPY);
            let w = spring(ui.ctx(), id.with("w"), w, Spring::SNAPPY);
            let chip = egui::Rect::from_min_size(egui::pos2(left, track.top() + inset), Vec2::new(w, h - 2.0 * inset));
            p.rect_filled(chip, inner, r.widget_hover);
        }
        let enabled = ui.is_enabled();
        for (((rect, resp), galley), &(option, _)) in segments.iter().zip(galleys).zip(options) {
            let on = *value == option;
            let i = crate::design::motion::interact(ui.ctx(), resp);
            if !on && i.hover > 0.0 {
                p.rect_filled(*rect, inner, r.widget.gamma_multiply(i.hover));
            }
            let ink = match (enabled, on) {
                (false, _) => r.text_disabled,
                (true, true) => r.text,
                (true, false) => crate::theme::mix(r.text_secondary, r.text, i.hover),
            };
            p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, ink);
        }
    }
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

/// Whether the keyboard is driving focus: set by Tab and the arrow keys,
/// cleared by any pointer press (pointer clicks never show a focus ring).
/// Writes only when it changes (no per-frame allocation).
fn keyboard_navigation(ctx: &egui::Context) -> bool {
    use egui::{Event, Key};
    let id = egui::Id::unique("void-keyboard-navigation");
    let (keys, pointer) = ctx.input(|i| {
        let keys = i.events.iter().any(|e| {
            matches!(
                e,
                Event::Key {
                    key: Key::Tab | Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight,
                    pressed: true,
                    ..
                }
            )
        });
        (keys, i.pointer.any_pressed())
    });
    let was = ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let now = !pointer && (keys || was);
    if now != was {
        ctx.data_mut(|d| d.insert_temp(id, now));
    }
    now
}

/// The keyboard focus ring (docs/design-system.md, sections 2.2 and 11): a
/// 1.5 px accent ring 1 px outside whichever control has keyboard focus,
/// standard egui widgets and our own alike. Drawn once at the end of the
/// frame, on the focused control's layer, only while the keyboard drives
/// focus.
pub fn focus_ring(ctx: &egui::Context, theme: &Theme) {
    if !keyboard_navigation(ctx) {
        return;
    }
    let Some(resp) = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)) else { return };
    let rect = resp.interact_rect;
    if !rect.is_positive() {
        return;
    }
    let ring = Stroke::new(1.5, theme.roles.accent);
    let radius = style::RADIUS + 1.0;
    ctx.layer_painter(resp.layer_id).rect_stroke(rect.expand(1.0), radius, ring, StrokeKind::Outside);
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

    fn key(ctx: &egui::Context, key: egui::Key) {
        for pressed in [true, false] {
            let mut input = egui::RawInput::default();
            input.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Default::default(),
            });
            let mut out = ctx.run_ui(input, |ui| {
                keyboard_navigation(ui.ctx());
            });
            out.textures_delta.clear();
        }
    }

    /// The focus ring follows the keyboard: Tab turns it on, a pointer press turns it off.
    #[test]
    fn keyboard_navigation_is_on_after_tab_and_off_after_a_click() {
        let (ctx, _) = context();
        assert!(!keyboard_navigation(&ctx));
        key(&ctx, egui::Key::Tab);
        assert!(ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("void-keyboard-navigation"))).unwrap_or(false));
        click(&ctx, egui::pos2(5.0, 5.0), |ui| {
            keyboard_navigation(ui.ctx());
        });
        assert!(!ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("void-keyboard-navigation"))).unwrap_or(true));
    }

    /// A slider is a slim rail plus a real number field; dragging the rail changes the value.
    #[test]
    fn sliders_are_slim_and_keep_a_value_field() {
        let (ctx, theme) = context();
        let mut v = 0.0f32;
        let origin = std::cell::Cell::new(egui::Pos2::ZERO);
        let height = std::cell::Cell::new(0.0);
        let mut show = |ui: &mut Ui| {
            crate::widgets::dialog_spacing(ui);
            origin.set(ui.cursor().min);
            let r = slider(ui, &theme.roles, &mut v, 0.0..=1.0, " s", false);
            height.set(r.rect.height());
        };
        let mut out = ctx.run_ui(Default::default(), &mut show);
        out.textures_delta.clear();
        // The row is as high as the field (a dialog control), the rail inside it.
        assert!((height.get() - style::DIALOG_CONTROL_H).abs() < 0.5, "{}", height.get());
        click(&ctx, origin.get() + Vec2::new(90.0, height.get() / 2.0), &mut show);
        assert!(v > 0.5, "clicking right of centre on the rail moves the value: {v}");
    }
}
