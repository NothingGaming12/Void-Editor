//! Shared widgets: one look for buttons, toggles, property rows, sections and
//! dialog chrome, so panels and dialogs don't each invent their own.

use crate::icons::{self, Icon};
use crate::style;
use crate::theme::Theme;
use egui::{Align, Color32, Layout, Response, RichText, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo};

/// A text button painted with explicit colours (primary / danger buttons):
/// `rest` fades to `hover` under the pointer and shows `pressed` while held.
/// Keyboard focus is drawn by [`focus_ring`], like every other control.
/// Side padding of a filled button: roomier in dialog rows.
fn button_pad(ui: &Ui) -> f32 {
    if ui.spacing().interact_size.y > style::control_h() { style::S12 } else { style::S8 + style::S2 }
}

/// The width that fits every label in `labels` as a button in this row
/// (semibold, the widest case), for a row of equal buttons.
pub fn button_width(ui: &Ui, labels: &[&str]) -> f32 {
    let font = style::semibold(style::TEXT_BODY);
    let widest = labels
        .iter()
        .map(|t| ui.painter().layout_no_wrap((*t).to_owned(), font.clone(), Color32::PLACEHOLDER).size().x)
        .fold(0.0, f32::max);
    widest + 2.0 * button_pad(ui)
}

fn filled_button(
    ui: &mut Ui,
    text: &str,
    colors: [Color32; 4],
    ink_hover: Color32,
    bold: bool,
    min_width: f32,
) -> Response {
    let [rest, hover, pressed, ink] = colors;
    let font = if bold { style::semibold(style::TEXT_BODY) } else { egui::FontId::proportional(style::TEXT_BODY) };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, ink);
    let size = Vec2::new((galley.size().x + 2.0 * button_pad(ui)).max(min_width), ui.spacing().interact_size.y);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
    if ui.is_rect_visible(rect) {
        let i = crate::design::motion::interact(ui.ctx(), &resp);
        let mut bg = crate::theme::mix(crate::theme::mix(rest, hover, i.hover), pressed, i.press);
        let mut ink = crate::theme::mix(ink, ink_hover, i.hover);
        if !ui.is_enabled() {
            let a = ui.visuals().disabled_alpha;
            (bg, ink) = (bg.gamma_multiply(a), ink.gamma_multiply(a));
            if crate::looks::is_light() {
                // Light ink on a faded fill over a light panel can't be read.
                ink = ui.visuals().weak_text_color();
            }
        }
        let p = ui.painter();
        p.rect_filled(rect, style::RADIUS, bg);
        p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, ink);
    }
    resp
}

/// A standard button (egui's, same size and layout) whose fill fades
/// between idle, hover and pressed through [`crate::design::motion`]
/// instead of switching. Use it in place of `ui.button`.
pub fn button(ui: &mut Ui, text: impl Into<egui::WidgetText>) -> Response {
    add_button(ui, egui::Button::new(text))
}

/// egui's small button (as high as a line of text); in a look with chunkier
/// buttons an ordinary one, whose label doesn't touch its edges.
pub fn small_button(ui: &mut Ui, text: impl Into<egui::WidgetText>) -> Response {
    if crate::looks::is_own() { button(ui, text) } else { ui.small_button(text.into()) }
}

/// Add `button` with its fill and edge faded like [`button`] (for buttons
/// built with `egui::Button::new`: sizes, shortcuts, small). Not for buttons
/// that set their own fill or frame, or selected buttons.
pub fn add_button(ui: &mut Ui, button: egui::Button<'_>) -> Response {
    let id = ui.next_auto_id();
    let ctx = ui.ctx().clone();
    let w = &ui.visuals().widgets;
    // The state egui styles this frame by (the response of the last one),
    // and its edge width, so the frame keeps its layout.
    let (hovered, pressed, width) = match ctx.read_response(id) {
        Some(r) => (
            r.enabled() && (r.hovered() || r.is_pointer_button_down_on()),
            r.enabled() && r.is_pointer_button_down_on(),
            ui.style().interact(&r).bg_stroke.width,
        ),
        None => (false, false, w.inactive.bg_stroke.width),
    };
    let snappy = crate::design::tokens::Spring::SNAPPY;
    let hover = crate::design::motion::spring(&ctx, id.with("motion-hover"), hovered as u8 as f32, snappy);
    let press = crate::design::motion::spring(&ctx, id.with("motion-press"), pressed as u8 as f32, snappy);
    let blend = |a: Color32, b: Color32, c: Color32| a.lerp_to_gamma(b, hover).lerp_to_gamma(c, press);
    let fill = blend(w.inactive.weak_bg_fill, w.hovered.weak_bg_fill, w.active.weak_bg_fill);
    let edge = blend(w.inactive.bg_stroke.color, w.hovered.bg_stroke.color, w.active.bg_stroke.color);
    ui.add(button.fill(fill).stroke(Stroke::new(width, edge)))
}

/// [`add_button`], enabled only when `enabled` (`ui.add_enabled` for a button).
pub fn add_button_enabled(ui: &mut Ui, enabled: bool, button: egui::Button<'_>) -> Response {
    ui.add_enabled_ui(enabled, |ui| add_button(ui, button)).inner
}

/// Eased hover (0 to 1) of a list row's `response`, for fading its hover
/// fill in and out (media, history and recent-project rows).
pub fn row_hover(ui: &Ui, response: &Response) -> f32 {
    crate::design::motion::interact(ui.ctx(), response).hover
}

/// The one accent-filled button of a dialog or bar (Export, Create, Add):
/// light text on the accent's deep fill ([`Theme::primary`]).
pub fn primary_button(ui: &mut Ui, theme: &Theme, text: &str) -> Response {
    primary_button_sized(ui, theme, text, 0.0)
}

/// [`primary_button`] at least `min_width` wide (a row of equal buttons).
pub fn primary_button_sized(ui: &mut Ui, theme: &Theme, text: &str, min_width: f32) -> Response {
    let r = &theme.roles;
    let fills = [theme.primary(), theme.primary_hover(), theme.primary_pressed(), r.on_fill];
    filled_button(ui, text, fills, r.on_fill, true, min_width)
}

/// A destructive action: quiet until hovered, then filled in the danger colour.
pub fn danger_button(ui: &mut Ui, theme: &Theme, text: &str) -> Response {
    let r = &theme.roles;
    let pressed = crate::theme::mix(r.destructive, r.scrim, 0.18);
    filled_button(ui, text, [r.widget, r.destructive, pressed, r.destructive], r.on_accent, false, 0.0)
}

/// A progress bar on the accent's deep fill (light text on it reads at
/// 5:1, [`Theme::primary`]). Visible jumps glide over
/// [`crate::design::tokens::dur::MOVE`] instead of snapping; steps under two
/// pixels (a long export's steady creep) and restarts land at once, so a
/// running job does not keep the UI repainting. Add text or a percentage to
/// the returned bar as usual.
pub fn progress_bar(ui: &Ui, theme: &Theme, fraction: f32) -> egui::ProgressBar {
    use crate::design::{motion, tokens};
    let ctx = ui.ctx();
    let id = ui.next_auto_id().with("void-progress");
    let f = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { 0.0 };
    let width = ui.available_width().max(1.0);
    let target_id = id.with("target");
    let last: Option<f32> = ctx.data(|d| d.get_temp(target_id));
    if last != Some(f) {
        if last.is_none_or(|l| f < l || (f - l) * width < 2.0) {
            motion::reset(ctx, id);
        }
        ctx.data_mut(|d| d.insert_temp(target_id, f));
    }
    let shown = motion::ease(ctx, id, f, tokens::dur::MOVE, tokens::Easing::STANDARD);
    let bar = egui::ProgressBar::new(shown).fill(theme.progress_fill());
    // Round ends are no shape for the pixel grid.
    if crate::looks::is_pixel() { bar.corner_radius(0) } else { bar }
}

/// A small busy indicator (14 px): an arc turning once a second on a faint
/// ring. It appears only after 150 ms of waiting (quick work never flashes
/// one) and fades in; with Reduce animations it stands still (and asks for
/// no repaints). Drawn as line segments: no allocation per frame.
pub fn spinner(ui: &mut Ui, theme: &Theme) -> Response {
    use crate::design::{motion, tokens};
    const DELAY: f64 = 0.15;
    let size = tokens::icon::SM;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let ctx = ui.ctx().clone();
    let shown = motion::shown_for(&ctx, resp.id);
    if shown < DELAY {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(DELAY - shown));
        return resp;
    }
    let reduce = crate::design::effects(&ctx).reduce_motion;
    let fade = if reduce { 1.0 } else { ((shown - DELAY) as f32 / tokens::dur::MOVE).min(1.0) };
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let r = &theme.roles;
    let p = ui.painter();
    let center = rect.center();
    let radius = size / 2.0 - 1.5;
    let stroke = |c: Color32| Stroke::new(1.5, c.gamma_multiply(fade));
    p.circle_stroke(center, radius, stroke(r.border));
    let start = if reduce { 0.0 } else { (ctx.input(|i| i.time) * std::f64::consts::TAU) as f32 };
    const SEGMENTS: usize = 12;
    let sweep = std::f32::consts::TAU * 0.3;
    let at = |k: usize| {
        let a = start + sweep * k as f32 / SEGMENTS as f32;
        center + radius * Vec2::angled(a)
    };
    for k in 0..SEGMENTS {
        p.line_segment([at(k), at(k + 1)], stroke(r.text_secondary));
    }
    if !reduce {
        ctx.request_repaint();
    }
    resp
}

/// Files dragged from the desktop over the window: a 2 px accent edge
/// inside the window and a label saying what a drop does, faded in and out
/// ([`crate::design::tokens::dur::HOVER`]). Painting only, above everything
/// but takes no input; nothing is drawn (or repainted) while no files hover.
pub fn file_drop_highlight(ctx: &egui::Context, theme: &Theme) {
    use crate::design::{motion, tokens};
    let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
    let duration = if motion::decorative(ctx) { tokens::dur::HOVER } else { 0.0 };
    let id = egui::Id::unique("void-file-drop");
    let shown = motion::ease(ctx, id, hovering as u8 as f32, duration, tokens::Easing::STANDARD);
    if shown <= 0.0 {
        return;
    }
    let r = &theme.roles;
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, id));
    let window = ctx.content_rect();
    p.rect_filled(window, 0.0, theme.selection_fill().gamma_multiply(0.35 * shown));
    let edge = window.shrink(style::S4);
    p.rect_stroke(edge, tokens::radius::LG, Stroke::new(2.0, r.accent.gamma_multiply(shown)), StrokeKind::Inside);
    let text = "Drop to import media, or to open a project";
    let galley = p.layout_no_wrap(text.to_owned(), style::semibold(style::TEXT_BODY), r.on_fill);
    let chip =
        egui::Rect::from_center_size(window.center(), galley.size() + Vec2::new(2.0 * style::S16, 2.0 * style::S8));
    let chip = crate::pixels::snap_rect(chip, ctx.pixels_per_point());
    p.rect_filled(chip, tokens::radius::MD, theme.primary().gamma_multiply(shown));
    p.galley_with_override_text_color(chip.center() - galley.size() / 2.0, galley, r.on_fill.gamma_multiply(shown));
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
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(style::icon_button()), Sense::click());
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
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(style::icon_button()), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), on, tooltip()));
    if ui.is_rect_visible(rect) {
        let i = crate::design::motion::interact(ui.ctx(), &resp);
        // Switching on or off cross-fades the fill and the ink.
        let lit = crate::design::motion::spring(
            ui.ctx(),
            resp.id.with("motion-on"),
            on as u8 as f32,
            crate::design::tokens::Spring::SNAPPY,
        )
        .clamp(0.0, 1.0);
        let off_fill = crate::theme::mix(r.widget_hover, r.widget_active, i.press).gamma_multiply(i.hover);
        let on_fill = crate::theme::mix(theme.accent_fill(), theme.accent_pressed(), i.press * 0.5);
        let fill = off_fill.lerp_to_gamma(on_fill, lit);
        if fill.a() > 0 {
            ui.painter().rect_filled(rect, style::RADIUS, fill);
        }
        let ink = if ui.is_enabled() {
            let off = crate::theme::mix(r.text_secondary, r.text, i.hover);
            let on = crate::theme::mix(r.accent, r.accent_hover, i.hover);
            crate::theme::mix(off, on, lit)
        } else {
            r.text_disabled
        };
        icons::paint_sized(ui.painter(), rect.center(), bar_icon_size(icon), icon, ink);
    }
    resp.on_hover_ui(|ui| {
        ui.label(tooltip());
    })
}

/// A button with an icon before its label (panel headers: "Import").
pub fn icon_text_button(ui: &mut Ui, theme: &Theme, icon: Icon, text: &str, tooltip: impl Fn() -> String) -> Response {
    icon_text(ui, theme, icon, text, style::TEXT_BODY, [style::S6, icon_gap(style::S4), style::S8], tooltip)
}

/// A compact [`icon_text_button`] for tight headers (the timeline's add-track buttons).
pub fn icon_text_chip(ui: &mut Ui, theme: &Theme, icon: Icon, text: &str, tooltip: impl Fn() -> String) -> Response {
    icon_text(ui, theme, icon, text, style::TEXT_SMALL, [style::S4, icon_gap(style::S2), style::S6], tooltip)
}

/// Between an icon and its label: at least two art pixels in the pixel look, whose icons fill their box.
fn icon_gap(plain: f32) -> f32 {
    if crate::looks::is_pixel() { 3.0 * crate::looks::pixel::CELL } else { plain }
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
    // The pixel look's icons are a whole number of cells wide.
    let side = if crate::looks::is_pixel() { 9.0 * crate::looks::pixel::CELL } else { style::ICON };
    let w = pad[0] + side + pad[1] + galley.size().x + pad[2];
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, ui.spacing().interact_size.y), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
    if ui.is_rect_visible(rect) {
        let i = crate::design::motion::interact(ui.ctx(), &resp);
        let p = ui.painter();
        let fill = crate::theme::mix(crate::theme::mix(r.widget, r.widget_hover, i.hover), r.widget_active, i.press);
        p.rect_filled(rect, style::RADIUS, fill);
        let icon_at = egui::Rect::from_min_size(
            egui::pos2(rect.left() + pad[0], rect.center().y - side / 2.0),
            Vec2::splat(side),
        );
        icons::paint_sized(
            p,
            icon_at.center(),
            style::ICON,
            icon,
            crate::theme::mix(r.text_secondary, r.text, i.hover),
        );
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
    let row = Vec2::new(ui.available_width(), style::control_h());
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
    // The pixel look has one weight: its headings stand out by colour.
    let ink = if crate::looks::is_pixel() { theme.roles.accent } else { theme.roles.text };
    RichText::new(title).font(style::semibold(style::TEXT_BODY)).color(ink)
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
    // A look's chunkier buttons need more room than that.
    let own = crate::looks::is_own();
    let h = if own { style::control_h() - 3.0 } else { ui.text_style_height(&egui::TextStyle::Body) };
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

/// A one-line text field (use instead of `egui::TextEdit::singleline`): its
/// text sits in the middle of the field, on the line of the labels and
/// buttons beside it, where egui puts it at the top.
pub fn text_edit(text: &mut dyn egui::TextBuffer) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).align(egui::Align2::LEFT_CENTER)
}

/// The label of a property row, in a fixed column (clipped if it is too long).
pub fn row_label(ui: &mut Ui, label: &str, color: Color32) {
    // The pixel look's letters are wider.
    let column = if crate::looks::is_pixel() { style::LABEL_W * 1.25 } else { style::LABEL_W };
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(column.min(ui.available_width() * 0.5), ui.spacing().interact_size.y),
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
    let faint = if crate::looks::is_own() { theme.roles.text_hint } else { theme.roles.text_disabled };
    ui.label(RichText::new(text).size(style::TEXT_MICRO).color(faint))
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

/// The rail and knob of [`slider`] alone, `spacing.slider_width` wide.
pub fn slider_rail<N: egui::emath::Numeric>(
    ui: &mut Ui,
    r: &crate::theme::Roles,
    value: &mut N,
    range: std::ops::RangeInclusive<N>,
    logarithmic: bool,
) -> Response {
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = if crate::looks::is_own() { 18.0 } else { 14.0 };
        let v = ui.visuals_mut();
        // The rail and the resting knob share `inactive.bg_fill` in egui.
        v.widgets.inactive.bg_fill = r.border;
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, r.text_secondary);
        v.widgets.hovered.bg_fill = r.widget_active;
        v.widgets.active.bg_fill = r.widget_active;
        v.widgets.active.fg_stroke = Stroke::new(1.0, r.accent);
        v.selection.bg_fill = crate::theme::mix(r.panel, r.accent, 0.55);
        ui.add(egui::Slider::new(value, range).show_value(false).logarithmic(logarithmic))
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
    let rail = |ui: &mut Ui, value: &mut N| slider_rail(ui, r, value, range.clone(), logarithmic);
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
            // Chosen things are all alike in the pixel look.
            let on = if crate::looks::is_pixel() { theme.accent_fill() } else { r.widget_hover };
            p.rect_filled(chip, inner, on);
        }
        let enabled = ui.is_enabled();
        for (((rect, resp), galley), &(option, _)) in segments.iter().zip(galleys).zip(options) {
            let on = *value == option;
            let i = crate::design::motion::interact(ui.ctx(), resp);
            if !on && i.hover > 0.0 {
                // Quieter than the chosen chip, which in the glass look is a lens.
                let share = if crate::looks::is_own() { 0.35 } else { 1.0 };
                p.rect_filled(*rect, inner, r.widget.gamma_multiply(i.hover * share));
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
///
/// Like every floating window it is kept inside [`dialog_area`], so it never
/// opens over the title bar and its menus.
pub fn dialog_window<'a>(ctx: &egui::Context, title: &'a str, width: f32) -> egui::Window<'a> {
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .auto_sized()
        .min_width(width)
        .max_width(width)
        .constrain_to(dialog_area(ctx))
}

/// Where the top bar (the title bar with the menus, or the menu bar under
/// the system's title bar) ended last frame; see [`dialog_area`].
fn top_bar_key() -> egui::Id {
    egui::Id::unique("void-top-bar-bottom")
}

/// Record the bottom of the top bar (called by the frame loop right after
/// the bar is laid out) for [`dialog_area`].
pub fn set_top_bar_bottom(ctx: &egui::Context, bottom: f32) {
    ctx.data_mut(|d| d.insert_temp(top_bar_key(), bottom));
}

/// The part of the window floating windows (dialogs, Preferences, the
/// render queue, ...) may use: everything below the top bar. egui keeps a
/// window inside the whole window by default (`Context::content_rect`), so
/// a window placed automatically opened at the very top, over the menus,
/// and a tall one was pushed up over them (#95). Pass it to
/// `Window::constrain_to` and size tall windows with it.
pub fn dialog_area(ctx: &egui::Context) -> egui::Rect {
    let bottom = ctx.data(|d| d.get_temp::<f32>(top_bar_key())).unwrap_or(crate::titlebar::HEIGHT);
    // Clear of the window's edges, where a look's frames have a shadow.
    let mut area = below_top_bar(ctx.content_rect(), bottom);
    let gap = crate::looks::metrics().gap.min(area.height() / 4.0);
    area.min.x += gap;
    area.max -= Vec2::splat(gap);
    area
}

/// `screen` below a top bar that ends at `bar_bottom` (clamped to the
/// screen, so a bogus value never yields an empty or inverted rectangle).
pub fn below_top_bar(screen: egui::Rect, bar_bottom: f32) -> egui::Rect {
    let top = bar_bottom.clamp(screen.top(), (screen.bottom() - 1.0).max(screen.top()));
    egui::Rect::from_min_max(egui::pos2(screen.left(), top), screen.max)
}

/// `want` (a window's outer size) made to fit inside `area`, for windows
/// with a fixed size (Preferences, Keyboard shortcuts) whose contents
/// scroll: a fixed size taller than the area would otherwise be pushed up
/// over the title bar.
pub fn fit_window_size(want: egui::Vec2, area: egui::Rect) -> egui::Vec2 {
    want.min(area.size()).max(egui::Vec2::ZERO)
}

/// A modal dialog with the window frame (raised fill, outline, shadow, 12 px padding).
///
/// The dim behind it is painted here, on its own layer under the dialog,
/// instead of by egui inside the dialog's layer, so the dialog can pop in
/// (fade and a slight scale, [`pop_in_layers`]) while the dim only fades.
pub fn modal(ctx: &egui::Context, id: egui::Id) -> Dialog {
    use crate::design::motion;
    let layer = egui::LayerId::new(egui::Order::Foreground, id);
    if !ctx.memory(|m| m.areas().visible_last_frame(&layer)) {
        motion::start_pop(ctx, id);
    }
    let (_, opacity) = motion::pop_in(ctx, id);
    let dim = crate::themes::scrim(ctx, opacity);
    ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, id.with("modal-dim"))).rect_filled(
        ctx.content_rect(),
        0.0,
        dim,
    );
    Dialog(egui::Modal::new(id).frame(egui::Frame::window(&ctx.global_style())).backdrop_color(Color32::TRANSPARENT))
}

/// A [`modal`] dialog, never taller than the window.
pub struct Dialog(egui::Modal);

impl Dialog {
    pub fn show<T>(self, ctx: &egui::Context, add: impl FnOnce(&mut Ui) -> T) -> egui::ModalResponse<T> {
        let around =
            ctx.global_style().spacing.window_margin.sum().y + 2.0 * crate::looks::metrics().gap.max(style::S8);
        let room = ctx.content_rect().height() - around;
        self.0.show(ctx, |ui| fitted(ui, room, add))
    }
}

/// What is dragged out of a list (`Ui::dnd_drag_source`) on a sheet of its
/// own, so that it reads over whatever it is dragged across: `begin` before
/// the contents, `end` after them. Paints nothing while the item is at rest.
pub struct DragGhost(Option<egui::layers::ShapeIdx>);

impl DragGhost {
    pub fn begin(ui: &Ui, id: egui::Id) -> Self {
        Self(ui.ctx().is_being_dragged(id).then(|| ui.painter().add(egui::Shape::Noop)))
    }

    pub fn end(self, ui: &Ui) {
        let Some(at) = self.0 else { return };
        let f = egui::Frame::popup(ui.style());
        let rect = ui.min_rect().expand2(Vec2::new(style::S8, style::S6));
        ui.painter().set(at, egui::epaint::RectShape::new(rect, f.corner_radius, f.fill, f.stroke, StrokeKind::Inside));
    }
}

/// The contents of a dialog, at most `room` tall: what fits is laid out as it
/// is, what does not (a small window, a large interface scale) scrolls.
pub fn fitted<R>(ui: &mut Ui, room: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let id = ui.scope_id().with("void-fitted");
    let last: Option<Vec2> = ui.data(|d| d.get_temp(id));
    let room = room.max(4.0 * style::DIALOG_CONTROL_H);
    let Some(size) = last.filter(|s| s.y > room) else {
        let top = ui.cursor().top();
        let r = add(ui);
        let size = Vec2::new(ui.min_rect().width(), ui.min_rect().bottom() - top);
        ui.data_mut(|d| d.insert_temp(id, size));
        if size.y > room {
            // Laid out in full once, to measure it.
            ui.ctx().request_repaint();
        }
        return r;
    };
    let bar = ui.spacing().scroll.bar_width + ui.spacing().scroll.bar_inner_margin;
    ui.set_width(size.x + bar);
    let out = egui::ScrollArea::vertical()
        .id_salt("void-fitted-scroll")
        .max_height(room)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
        .show(ui, |ui| {
            ui.set_width(size.x);
            add(ui)
        });
    ui.data_mut(|d| d.insert_temp(id, Vec2::new(size.x, out.content_size.y)));
    out.inner
}

/// Pop-in for everything that floats (call once per frame, after the UI):
/// a window, dialog, menu, popup or tooltip that appeared this frame scales
/// from [`crate::design::tokens::OPEN_FROM_SCALE`] to 1 over
/// [`crate::design::tokens::dur::OPEN`] while egui fades it in over the same
/// time (`Style::animation_time`). Windows and dialogs grow from their
/// centre, menus and popups from their top edge. Closing is instant. With
/// Reduce animations nothing scales. No allocation once the layer list has
/// grown to its size; nothing is requested once every pop has settled.
pub fn pop_in_layers(ctx: &egui::Context) {
    use crate::design::motion;
    use egui::Order;
    #[derive(Clone, Default)]
    struct Pops {
        /// Layers that are scaled right now (their transform must be cleared when done).
        scaled: Vec<egui::LayerId>,
        /// This frame's floating layers: id, new this frame, rect.
        seen: Vec<(egui::LayerId, bool, egui::Rect)>,
    }
    let key = egui::Id::unique("void-pop-in-layers");
    let mut pops = ctx.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<Pops>(key)));
    pops.seen.clear();
    let screen = ctx.content_rect();
    ctx.memory(|m| {
        for layer in m.layer_ids() {
            if matches!(layer.order, Order::Middle | Order::Foreground | Order::Tooltip) && m.areas().is_visible(&layer)
            {
                let new = !m.areas().visible_last_frame(&layer);
                pops.seen.push((layer, new, m.area_rect(layer.id).unwrap_or(screen)));
            }
        }
    });
    for i in 0..pops.seen.len() {
        let (layer, new, rect) = pops.seen[i];
        if new {
            motion::start_pop(ctx, layer.id);
        }
        // Scaling would leave the pixel look's grid.
        let scale = if crate::looks::is_pixel() { 1.0 } else { motion::pop_in(ctx, layer.id).0 };
        let was_scaled = pops.scaled.contains(&layer);
        if scale < 1.0 {
            let whole_screen = rect.width() >= screen.width() * 0.9 && rect.height() >= screen.height() * 0.9;
            let origin = if layer.order == Order::Middle || whole_screen { rect.center() } else { rect.center_top() };
            ctx.set_transform_layer(layer, motion::scale_about(origin, scale));
            if !was_scaled {
                pops.scaled.push(layer);
            }
        } else if was_scaled {
            ctx.set_transform_layer(layer, egui::emath::TSTransform::IDENTITY);
            pops.scaled.retain(|l| *l != layer);
        }
    }
    // A layer that closed while still scaling keeps no transform.
    let seen = &pops.seen;
    pops.scaled.retain(|l| {
        let open = seen.iter().any(|(s, _, _)| s == l);
        if !open {
            ctx.set_transform_layer(*l, egui::emath::TSTransform::IDENTITY);
        }
        open
    });
    ctx.data_mut(|d| *d.get_temp_mut_or_default::<Pops>(key) = pops);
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
    // The pixel look's buttons stay as high as its controls.
    let y = if crate::looks::is_pixel() { crate::looks::pixel::CELL } else { style::S4 };
    ui.spacing_mut().button_padding = Vec2::new(style::S12, y);
}

/// A disclosure row that opens and closes a section below it: a caret from
/// the icon set, a semibold title and, while closed, `summary` (what the
/// hidden rows are set to) in hint text at the right. Click or Space /
/// Enter toggles `open`; the response reports `changed()` then.
pub fn disclosure(ui: &mut Ui, theme: &Theme, title: &str, summary: &str, open: &mut bool) -> Response {
    let r = &theme.roles;
    let h = ui.spacing().interact_size.y;
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    if resp.clicked() {
        *open = !*open;
        resp.mark_changed();
    }
    let was_open = *open;
    resp.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), was_open, title));
    let i = crate::design::motion::interact(ui.ctx(), &resp);
    if i.hover > 0.0 {
        let radius = crate::design::tokens::radius::corners(crate::design::tokens::radius::SM);
        ui.painter().rect_filled(rect, radius, r.widget.gamma_multiply(i.hover));
    }
    let p = ui.painter();
    let icon = if *open { Icon::ChevronDown } else { Icon::ChevronRight };
    let size = crate::design::tokens::icon::SM;
    let ink = crate::theme::mix(r.text_secondary, r.text, i.hover);
    let icon_at = egui::pos2(rect.left() + style::S4 + size / 2.0, rect.center().y);
    icons::paint_sized(p, icon_at, size, icon, ink);
    let text_x = icon_at.x + size / 2.0 + style::S6;
    let galley = p.layout_no_wrap(title.to_owned(), style::semibold(style::TEXT_BODY), r.text);
    let title_right = text_x + galley.size().x;
    p.galley(egui::pos2(text_x, rect.center().y - galley.size().y / 2.0), galley, r.text);
    if !*open && !summary.is_empty() {
        let room = rect.right() - style::S4 - (title_right + style::S16);
        let job = egui::text::LayoutJob {
            wrap: egui::text::TextWrapping::truncate_at_width(room.max(0.0)),
            ..egui::text::LayoutJob::simple_singleline(
                summary.to_owned(),
                egui::FontId::proportional(style::TEXT_SMALL),
                r.text_hint,
            )
        };
        let galley = p.layout_job(job);
        let at = egui::pos2(rect.right() - style::S4 - galley.size().x, rect.center().y - galley.size().y / 2.0);
        p.galley(at, galley, r.text_hint);
    }
    resp
}

/// The soft accent glow under a window ([`crate::design::tokens::glow`]).
///
/// Its shapes go into the window's own layer, under the window's frame:
/// [`Glow::reserve`] adds placeholders to the layer before the window is
/// shown, and [`Glow::paint`] fills them with this frame's rectangle after,
/// so the glow never covers another window, follows a moving or resizing
/// window without lag, takes no input, and allocates nothing per frame.
pub struct Glow {
    layer: egui::LayerId,
    slots: [Option<egui::layers::ShapeIdx>; crate::design::tokens::GLOW_LAYERS],
}

impl Glow {
    /// Reserve the glow's place in `layer` (the window's: `Order::Middle`
    /// and the window's id). Call before showing the window.
    pub fn reserve(ctx: &egui::Context, layer: egui::LayerId) -> Self {
        let layers = crate::design::tokens::glow(crate::design::effects(ctx).quality);
        let painter = ctx.layer_painter(layer);
        let mut slots = [None; crate::design::tokens::GLOW_LAYERS];
        for (slot, _) in slots.iter_mut().zip(layers) {
            *slot = Some(painter.add(egui::Shape::Noop));
        }
        Self { layer, slots }
    }

    /// Fill the glow around `rect` (the window's outer rectangle) with
    /// corner radius `corner`, in `accent` at `opacity` (the window's
    /// fade-in, so the glow appears with it).
    pub fn paint(
        self,
        ctx: &egui::Context,
        rect: egui::Rect,
        corner: egui::CornerRadius,
        accent: Color32,
        opacity: f32,
    ) {
        let layers = crate::design::tokens::glow(crate::design::effects(ctx).quality);
        let painter = ctx.layer_painter(self.layer);
        for (slot, l) in self.slots.iter().zip(layers) {
            let Some(idx) = slot else { continue };
            let shadow = egui::epaint::Shadow {
                offset: [0, 0],
                blur: l.blur.round().clamp(0.0, 255.0) as u8,
                spread: l.spread.round().clamp(0.0, 255.0) as u8,
                color: crate::theme::with_alpha(accent, l.alpha * opacity.clamp(0.0, 1.0)),
            };
            painter.set(*idx, shadow.as_shape(rect, corner));
        }
    }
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

/// The entries of a menu, never taller than the window: a menu that fits is
/// left exactly as it is, a longer one scrolls. `room` is the height there is
/// for it, its frame included.
fn menu_items<R>(ui: &mut Ui, room: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    if crate::looks::is_pixel() {
        // Its rows are tall as they are; the key under the pointer needs clear sides.
        let cell = crate::looks::pixel::CELL;
        ui.spacing_mut().item_spacing.y = cell;
        ui.spacing_mut().button_padding.x = 4.0 * cell;
    }
    let limit = room - ui.spacing().menu_margin.sum().y;
    // Clear of the window's edge, but a few entries even in the smallest window.
    let limit = (limit - style::S8).max(4.0 * ui.spacing().interact_size.y);
    let id = ui.scope_id().with("void-menu-items");
    let last: Option<Vec2> = ui.data(|d| d.get_temp(id));
    let Some(size) = last.filter(|s| s.y > limit) else {
        let r = add(ui);
        let size = ui.min_rect().size();
        ui.data_mut(|d| d.insert_temp(id, size));
        if size.y > limit {
            // Laid out in full once, to measure it.
            ui.ctx().request_repaint();
        }
        return r;
    };
    let bar = ui.spacing().scroll.bar_width + ui.spacing().scroll.bar_inner_margin;
    ui.set_width(size.x + bar);
    let out = egui::ScrollArea::vertical()
        .id_salt("void-menu-scroll")
        .max_height(limit)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
        .show(ui, |ui| {
            ui.set_width(size.x);
            add(ui)
        });
    ui.data_mut(|d| d.insert_temp(id, Vec2::new(size.x, out.content_size.y)));
    out.inner
}

/// A menu of the menu bar (use instead of `ui.menu_button`).
pub fn menu_button<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) {
    // Under its title: with less room egui would open it beside, over the bar.
    let bottom = ui.max_rect().center().y + ui.spacing().interact_size.y / 2.0;
    let room = ui.ctx().content_rect().bottom() - bottom.max(ui.max_rect().bottom());
    ui.menu_button(title, |ui| menu_items(ui, room, add));
}

/// The context menu of `resp` (use instead of `Response::context_menu`).
pub fn context_menu(resp: &Response, add: impl FnOnce(&mut Ui)) {
    let room = resp.ctx.content_rect().height();
    resp.context_menu(|ui| menu_items(ui, room, add));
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
    let room = ui.ctx().content_rect().height();
    SubMenuButton::from_button(egui::Button::new(label).right_text(caret)).ui(ui, |ui| menu_items(ui, room, add));
}

/// A checkbox with the icon set's tick (use instead of `ui.checkbox`):
/// egui's box and label layout, the tick drawn from `crate::icons`.
pub fn checkbox(ui: &mut Ui, checked: &mut bool, text: impl Into<egui::WidgetText>) -> Response {
    let text: egui::WidgetText = text.into();
    let spacing = ui.spacing();
    let (mut icon_w, gap, interact_h) = (spacing.icon_width, spacing.icon_spacing, spacing.interact_size.y);
    // In the glass look a checkbox is a switch.
    let switch = crate::looks::is_glass();
    if switch {
        icon_w = SWITCH.x;
    }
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
        if switch {
            paint_switch(ui, &resp, egui::pos2(rect.left(), rect.center().y), *checked);
            if let Some(g) = galley {
                let pos = egui::pos2(rect.min.x + icon_w + gap, rect.center().y - g.size().y / 2.0);
                ui.painter().galley(pos, g, visuals.text_color());
            }
            return resp;
        }
        // egui's own checkbox frame (radius, margin, tick colour); the fill and
        // edge fade between idle and hover, and the tick fades in and out.
        let cs: egui::widget_style::CheckboxStyle = ui.widget_style(resp.id, &egui::class::Classes::default());
        let size = cs.checkbox_size;
        let center = egui::pos2(rect.left() + size / 2.0, rect.center().y);
        let frame = egui::Rect::from_center_size(center, Vec2::splat(size));
        let f = &cs.checkbox_frame;
        let i = crate::design::motion::interact(ui.ctx(), &resp);
        let w = &ui.visuals().widgets;
        let (fill, edge) = if ui.is_enabled() {
            let fill =
                w.inactive.bg_fill.lerp_to_gamma(w.hovered.bg_fill, i.hover).lerp_to_gamma(w.active.bg_fill, i.press);
            let edge = w.inactive.bg_stroke.color.lerp_to_gamma(w.hovered.bg_stroke.color, i.hover);
            (fill, Stroke::new(f.stroke.width, edge))
        } else {
            (f.fill, f.stroke)
        };
        // A slot to tick, where buttons are keys.
        let fill = if crate::looks::is_pixel() { ui.visuals().extreme_bg_color } else { fill };
        let p = ui.painter();
        p.rect(frame.expand(f.inner_margin.left.into()), f.corner_radius, fill, edge, StrokeKind::Inside);
        let tick = crate::design::motion::spring(
            ui.ctx(),
            resp.id.with("motion-tick"),
            *checked as u8 as f32,
            crate::design::tokens::Spring::SNAPPY,
        )
        .clamp(0.0, 1.0);
        if tick > 0.0 {
            // The tick's drawing spans about 70 % of its square, which leaves a
            // margin inside the frame. It fades rather than grows: icons are
            // rasterized per pixel size, so a growing tick would rasterize
            // one icon per frame of the animation.
            let ink = cs.check_stroke.color.gamma_multiply(tick);
            let size = if crate::looks::is_pixel() { style::ICON } else { size.round() };
            icons::paint_sized(p, center, size, Icon::Check, ink);
        }
        if let Some(g) = galley {
            let pos = egui::pos2(rect.min.x + icon_w + gap, rect.center().y - g.size().y / 2.0);
            p.galley(pos, g, visuals.text_color());
        }
    }
    resp
}

/// Size of the glass look's switch.
const SWITCH: Vec2 = Vec2::new(32.0, 18.0);

/// The glass look's switch, from `left_center`: a well that fills with the
/// accent while a clear bead slides across it.
fn paint_switch(ui: &Ui, resp: &Response, left_center: egui::Pos2, on: bool) {
    let snappy = crate::design::tokens::Spring::SNAPPY;
    let t = crate::design::motion::spring(ui.ctx(), resp.id.with("motion-tick"), on as u8 as f32, snappy);
    let hover = crate::design::motion::interact(ui.ctx(), resp).hover;
    let track = egui::Rect::from_min_size(left_center - Vec2::new(0.0, SWITCH.y / 2.0), SWITCH);
    let (v, p) = (ui.visuals(), ui.painter());
    p.rect_filled(track, style::RADIUS, v.extreme_bg_color);
    let lit = t.clamp(0.0, 1.0);
    if lit > 0.02 {
        p.rect_filled(track, style::RADIUS, v.selection.bg_fill.gamma_multiply(lit));
    }
    let r = SWITCH.y / 2.0 - 2.5;
    let x = egui::lerp(track.left() + r + 2.5..=track.right() - r - 2.5, t);
    let w = &v.widgets;
    let fill = w.inactive.bg_fill.lerp_to_gamma(w.active.bg_fill, (0.5 * lit + 0.5 * hover).min(1.0));
    let fill = if ui.is_enabled() { fill } else { fill.gamma_multiply(0.5) };
    // An edge around the track, or an off switch is a dark spot on dark glass.
    let edge = v.weak_text_color().gamma_multiply(0.7 * (1.0 - lit));
    p.rect_stroke(track, style::RADIUS, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    // Outlined in the text's colour, as a slider's knob: a faint outline is a radio button's.
    p.circle(egui::pos2(x, track.center().y), r, fill, Stroke::new(1.0, v.text_color()));
}

/// Height of [`window_title`] (title text, padding, rule), for windows with a fixed size.
pub const WINDOW_TITLE_H: f32 = 30.0;

/// A window's title row: the title and a close button from the icon set,
/// then a rule. Windows use `.title_bar(false)` and call this first, instead
/// of egui's title bar (whose close cross is a 1 px painted line).
///
/// It also makes the window move only by its title bar, like a desktop
/// window: egui moves a window without a title bar by a drag anywhere on
/// it. A drag-only (not focusable) widget behind the content takes body
/// drags and does nothing with them, and the title row (from the window's
/// top edge to the rule) is a drag widget whose drag [`title_drags`] applies
/// at the start of each frame, before the window is laid out.
pub fn window_title(ui: &mut Ui, title: &str, open: &mut bool) {
    let (text, weak) = (ui.visuals().strong_text_color(), ui.visuals().weak_text_color());
    let top = ui.cursor().top();
    let layer = ui.layer_id();
    // The whole window: last frame's rectangle (the frame margin included),
    // or this frame's content area on the first frame.
    let window = egui::AreaState::load(ui.ctx(), layer.id).map_or(ui.max_rect(), |s| s.rect());
    ui.interact(window, layer.id.with("void-body-drag"), Sense::DRAG);
    let bar = egui::Rect::from_x_y_ranges(window.x_range(), window.top()..=top + WINDOW_TITLE_H);
    ui.interact(bar, layer.id.with(TITLE_DRAG), Sense::DRAG);
    // Known to `title_drags`, which starts the move (no allocation once listed).
    let key = egui::Id::unique(TITLE_DRAG);
    if !ui.ctx().data(|d| d.get_temp::<std::sync::Arc<Vec<egui::LayerId>>>(key).is_some_and(|l| l.contains(&layer))) {
        ui.ctx().data_mut(|d| {
            let list = d.get_temp_mut_or_default::<std::sync::Arc<Vec<egui::LayerId>>>(key);
            std::sync::Arc::make_mut(list).push(layer);
        });
    }
    ui.horizontal(|ui| {
        ui.set_height(22.0);
        // Not selectable: a drag on the title text moves the window.
        ui.add(
            egui::Label::new(RichText::new(title).font(style::semibold(style::TEXT_TITLE)).color(text))
                .selectable(false),
        );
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

/// Id salt of a window's title-row drag widget, and the key of the drag in progress.
const TITLE_DRAG: &str = "void-title-drag";

/// Whether the user is moving the window on `layer` by its [`window_title`] row.
pub fn title_dragged(ctx: &egui::Context, layer: egui::LayerId) -> bool {
    ctx.dragged_id() == Some(layer.id.with(TITLE_DRAG))
}

/// A window being moved by its title row: where the press was and where the
/// window's top-left corner was then.
#[derive(Clone, Copy)]
struct TitleDrag {
    layer: egui::LayerId,
    origin: egui::Pos2,
    left_top: egui::Pos2,
}

/// Opens `window` (the one on `layer`, with a [`window_title`] row) in the
/// middle of [`dialog_area`] and keeps it there while it grows or shrinks,
/// until the user takes it by its title row; from then on it stays where
/// they put it until it closes. `centered` is that state: it is set again
/// whenever the window wasn't shown last frame.
///
/// While centred the area is pivoted at the window's centre; a moved window
/// is pivoted at its top-left corner. egui keeps the stored pivot *point*
/// when a window changes its pivot, so on the frame the user takes the
/// window the stored position is rewritten as its top-left corner. Without
/// that the old centre was read as the corner and the window jumped by half
/// its size for one frame on the first drag.
pub fn centre_until_moved<'a>(
    ctx: &egui::Context,
    window: egui::Window<'a>,
    layer: egui::LayerId,
    centered: &mut bool,
) -> egui::Window<'a> {
    if !ctx.memory(|m| m.areas().visible_last_frame(&layer)) {
        *centered = true;
    } else if *centered && title_dragged(ctx, layer) {
        *centered = false;
        if let Some(mut state) = egui::AreaState::load(ctx, layer.id) {
            let left_top = state.left_top_pos();
            state.pivot = egui::Align2::LEFT_TOP;
            state.set_left_top_pos(left_top);
            ctx.memory_mut(|m| m.areas_mut().set_state(layer, state));
        }
    }
    if *centered { window.pivot(egui::Align2::CENTER_CENTER).current_pos(dialog_area(ctx).center()) } else { window }
}

/// Moves the window whose title row is being dragged (see [`window_title`]).
/// Call once at the start of every frame, before any window is shown, so
/// the window is laid out at the pointer's position this frame (no lag).
/// The position is the grab offset from where the drag began, not a sum of
/// deltas, so it never drifts; the window's own screen constraint then keeps
/// it inside the window, and dragging back brings it straight back.
pub fn title_drags(ctx: &egui::Context) {
    let key = egui::Id::unique(TITLE_DRAG);
    let grab = ctx.data(|d| d.get_temp::<TitleDrag>(key)).or_else(|| {
        // egui decides this pass's drag at its start, from last pass's
        // widgets: a title row that just started a drag begins the move.
        let dragged = ctx.dragged_id()?;
        let bars = ctx.data(|d| d.get_temp::<std::sync::Arc<Vec<egui::LayerId>>>(key))?;
        let layer = *bars.iter().find(|l| l.id.with(TITLE_DRAG) == dragged)?;
        let origin = ctx.input(|i| i.pointer.press_origin())?;
        let grab = TitleDrag { layer, origin, left_top: egui::AreaState::load(ctx, layer.id)?.left_top_pos() };
        ctx.data_mut(|d| d.insert_temp(key, grab));
        Some(grab)
    });
    let Some(grab) = grab else { return };
    let (down, pos) = ctx.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos()));
    let live = ctx.dragged_id() == Some(grab.layer.id.with(TITLE_DRAG));
    match (down && live, pos, egui::AreaState::load(ctx, grab.layer.id)) {
        (true, Some(pos), Some(mut state)) => {
            let to = grab.left_top + (pos - grab.origin);
            if state.left_top_pos() != to {
                state.set_left_top_pos(to);
                ctx.memory_mut(|m| m.areas_mut().set_state(grab.layer, state));
            }
        }
        _ => ctx.data_mut(|d| d.remove::<TitleDrag>(key)),
    }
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
    let ring = Stroke::new(theme.focus_width, theme.roles.focus);
    let radius = style::RADIUS + 1.0;
    // The same band as an outside stroke 1 px off the control, kept inside
    // the window: a control flush with the window's edge (the title bar's
    // window buttons) still shows its whole ring.
    let band = rect.expand(1.0 + theme.focus_width).intersect(ctx.content_rect());
    ctx.layer_painter(resp.layer_id).rect_stroke(band, radius, ring, StrokeKind::Inside);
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

    /// A menu longer than its room scrolls inside it, still reaches its last
    /// entry, and one that fits is laid out as without the helper.
    #[test]
    fn long_menus_scroll_in_the_room_they_have() {
        let run = |entries: usize, room: f32| {
            let ctx = egui::Context::default();
            let (mut height, mut plain, mut last) = (0.0, 0.0, false);
            for frame in 0..6 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let mut list = |ui: &mut Ui| {
                        for i in 0..entries {
                            let r = ui.label(format!("entry {i}"));
                            if i + 1 == entries && frame >= 3 {
                                r.scroll_to_me(None);
                                last = ui.is_rect_visible(r.rect);
                            }
                        }
                    };
                    height = ui.vertical(|ui| menu_items(ui, room, &mut list)).response.rect.height();
                    plain = ui.vertical(&mut list).response.rect.height();
                });
                out.textures_delta.clear();
            }
            (height, plain, last)
        };
        let (height, plain, _) = run(5, 400.0);
        assert_eq!(height, plain);
        let (height, plain, last) = run(60, 400.0);
        assert!(plain > 800.0 && height <= 400.0, "{height} of {plain}");
        assert!(last, "the last entry can be scrolled to");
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

    /// A window moves only by its title row: a drag that starts on the body
    /// (a label, empty space, inside a scroll area) leaves it where it is; a
    /// title drag follows the pointer exactly, from the first moved frame,
    /// and the window stays on screen when dragged past an edge.
    #[test]
    fn windows_move_only_by_their_title_row() {
        let (ctx, theme) = context();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 800.0));
        let mut t = 0.0;
        let mut frame = |events: Vec<egui::Event>| {
            t += 1.0 / 60.0;
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() };
            let mut rect = None;
            let mut out = ctx.run_ui(input, |ui| {
                title_drags(ui.ctx());
                let mut open = true;
                rect = dialog_window(ui.ctx(), "Drag test", 300.0)
                    .default_pos(egui::pos2(200.0, 150.0))
                    .title_bar(false)
                    .show(ui.ctx(), |ui| {
                        window_title(ui, "Drag test", &mut open);
                        ui.label("A label");
                        ui.add_space(40.0);
                        egui::ScrollArea::vertical().max_height(80.0).show(ui, |ui| {
                            for i in 0..20 {
                                ui.label(format!("row {i}"));
                            }
                        });
                        dialog_footer(ui, &theme, |ui| primary_button(ui, &theme, "OK"));
                    })
                    .map(|r| r.response.rect);
            });
            out.textures_delta.clear();
            rect.expect("window shown")
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let drag = |frame: &mut dyn FnMut(Vec<egui::Event>) -> egui::Rect, from: egui::Pos2, path: &[Vec2]| {
            frame(vec![egui::Event::PointerMoved(from)]);
            frame(vec![button(from, true)]);
            let mut rects = vec![];
            for d in path {
                rects.push(frame(vec![egui::Event::PointerMoved(from + *d)]));
            }
            let end = from + *path.last().unwrap();
            frame(vec![button(end, false)]);
            rects.push(frame(vec![]));
            rects
        };
        for _ in 0..3 {
            frame(vec![]);
        }
        let start = frame(vec![]);
        let steps: Vec<Vec2> = (1..=10).map(|i| Vec2::new(12.0, 7.0) * i as f32).collect();

        // Body drags: on the label, on empty space, inside the scroll area, on the frame margin.
        let body = [
            start.left_top() + Vec2::new(30.0, crate::widgets::WINDOW_TITLE_H + 18.0),
            start.left_top() + Vec2::new(200.0, crate::widgets::WINDOW_TITLE_H + 40.0),
            start.left_top() + Vec2::new(60.0, crate::widgets::WINDOW_TITLE_H + 90.0),
            start.left_top() + Vec2::new(4.0, start.height() / 2.0),
        ];
        for from in body {
            let rects = drag(&mut frame, from, &steps);
            assert!(rects.iter().all(|r| *r == start), "a body drag from {from:?} moved the window: {rects:?}");
        }

        // A title drag: the window follows the grab point.
        let grab = start.left_top() + Vec2::new(60.0, 14.0);
        let rects = drag(&mut frame, grab, &steps);
        let last = *rects.last().unwrap();
        assert_eq!(last.left_top(), start.left_top() + *steps.last().unwrap(), "follows the pointer");
        assert_eq!(last.size(), start.size(), "same size");
        // Every frame is exactly under the pointer, the first moved one too (no lag, no jump, no drift).
        for (r, d) in rects.iter().zip(&steps) {
            assert_eq!(r.left_top(), start.left_top() + *d);
        }

        // Past the screen edge: the window stays on screen, and comes back with the pointer.
        let moved = last;
        let grab = moved.left_top() + Vec2::new(60.0, 14.0);
        let out_and_back = [Vec2::new(-900.0, -600.0), Vec2::new(-1500.0, -900.0), Vec2::new(-20.0, -10.0)];
        let rects = drag(&mut frame, grab, &out_and_back);
        assert!(rects.iter().all(|r| screen.contains_rect(*r)), "{rects:?}");
        assert_eq!(rects.last().unwrap().left_top(), moved.left_top() + Vec2::new(-20.0, -10.0));
    }

    /// The area for floating windows starts under the top bar and is never
    /// empty or inverted, whatever the bar reports (#95).
    #[test]
    fn dialog_area_is_below_the_top_bar() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 950.0));
        assert_eq!(below_top_bar(screen, 32.0).top(), 32.0);
        assert_eq!(below_top_bar(screen, 32.0).bottom(), 950.0);
        assert_eq!(below_top_bar(screen, -5.0), screen);
        assert!(below_top_bar(screen, 5000.0).height() >= 1.0);
        let want = egui::vec2(900.0, 590.0);
        assert_eq!(fit_window_size(want, below_top_bar(screen, 32.0)), want);
        let small = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 420.0));
        assert_eq!(fit_window_size(want, below_top_bar(small, 32.0)), egui::vec2(720.0, 388.0));
    }

    /// A tall dialog (the Export dialog's Advanced page) opens below the top
    /// bar and stays inside the window, at large and small window sizes and
    /// UI scales (#95).
    #[test]
    fn dialogs_open_below_the_title_bar() {
        for (size, zoom) in
            [([1600.0, 950.0], 1.0), ([1600.0, 950.0], 1.5), ([720.0, 420.0], 1.0), ([1280.0, 720.0], 1.25)]
        {
            let (ctx, theme) = context();
            ctx.set_zoom_factor(zoom);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0], size[1]) / zoom);
            let mut rect = None;
            for _ in 0..4 {
                let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| {
                    set_top_bar_bottom(ui.ctx(), crate::titlebar::HEIGHT);
                    let rows = ((dialog_area(ui.ctx()).height() - 200.0) / 20.0).clamp(4.0, 24.0) as usize;
                    rect = dialog_window(ui.ctx(), "Export", 300.0)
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
            let rect = rect.expect("window shown");
            let area = below_top_bar(ctx.content_rect(), crate::titlebar::HEIGHT);
            assert!(rect.top() >= area.top() - 0.5, "{size:?} x{zoom}: {rect:?} over the bar");
            assert!(rect.bottom() <= area.bottom() + 0.5 && rect.right() <= area.right() + 0.5, "{size:?}: {rect:?}");
        }
    }

    /// A dialog window shrinks back when its content does (Advanced -> Simple).
    #[test]
    fn dialog_windows_fit_their_content() {
        let (ctx, theme) = context();
        let height = |rows: usize| {
            let mut rect = None;
            for _ in 0..3 {
                let mut out = ctx.run_ui(Default::default(), |ui| {
                    rect = dialog_window(ui.ctx(), "Export", 300.0)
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

    /// One frame of a centred, titled dialog with `rows` rows, after
    /// `events`; `open: false` draws nothing. Returns its rectangle.
    fn centred_frame(
        ctx: &egui::Context,
        rows: usize,
        open: bool,
        centered: &mut bool,
        events: Vec<egui::Event>,
    ) -> egui::Rect {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 800.0))),
            events,
            ..Default::default()
        };
        let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("centre-test"));
        let mut rect = egui::Rect::NOTHING;
        let mut out = ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            title_drags(&ctx);
            if !open {
                return;
            }
            let window = dialog_window(&ctx, "Export", 300.0).id(layer.id).title_bar(false);
            let window = centre_until_moved(&ctx, window, layer, centered);
            let shown = window.show(&ctx, |ui| {
                window_title(ui, "Export", &mut true);
                for i in 0..rows {
                    ui.label(format!("row {i}"));
                }
            });
            rect = shown.expect("window shown").response.rect;
        });
        out.textures_delta.clear();
        rect
    }

    /// The first drag of a centred dialog moves it by the drag and nothing
    /// else (it used to jump by half its size for a frame); after that it
    /// stays put while it grows, and the next opening centres it again.
    #[test]
    fn a_centred_dialog_moves_smoothly_from_the_first_drag_frame() {
        let (ctx, _) = context();
        let mut centered = false;
        let mut frame = |rows, open, events| {
            let rect = centred_frame(&ctx, rows, open, &mut centered, events);
            (rect, centered)
        };
        let settle = |frame: &mut dyn FnMut(usize, bool, Vec<egui::Event>) -> (egui::Rect, bool), rows| {
            (0..4).map(|_| frame(rows, true, vec![]).0).last().unwrap()
        };
        let near = |a: egui::Pos2, b: egui::Pos2| (a - b).length() < 1.0;
        let area = dialog_area(&ctx);
        let small = settle(&mut frame, 3);
        let start = settle(&mut frame, 12);
        let middle = below_top_bar(
            egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 800.0)),
            crate::titlebar::HEIGHT,
        )
        .center();
        assert!(near(small.center(), middle) && near(start.center(), middle), "{small:?} {start:?} {area:?}");

        let press = egui::pos2(start.left() + 100.0, start.top() + 14.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(12, true, vec![egui::Event::PointerMoved(press)]);
        let (on_press, _) = frame(12, true, vec![button(press, true)]);
        assert!(near(on_press.min, start.min), "the press moves nothing: {start:?} {on_press:?}");
        for step in 1..=5 {
            let by = Vec2::new(14.0, 9.0) * step as f32;
            let (rect, centered) = frame(12, true, vec![egui::Event::PointerMoved(press + by)]);
            assert!(near(rect.min, start.min + by), "frame {step}: {rect:?}, wanted {:?}", start.min + by);
            assert!(!centered);
        }
        let end = press + Vec2::new(70.0, 45.0);
        frame(12, true, vec![button(end, false)]);
        let grown = settle(&mut frame, 16);
        assert!(near(grown.min, start.min + Vec2::new(70.0, 45.0)), "stays where it was put: {grown:?}");

        frame(12, false, vec![]);
        frame(12, false, vec![]);
        let again = settle(&mut frame, 12);
        assert!(near(again.center(), start.center()), "centred again: {again:?}");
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

    /// Run `frames` frames 1/60 s apart starting at `t0` with the pointer
    /// moved to `at`; returns whether the last frame asked for a repaint.
    fn frames(ctx: &egui::Context, t0: f64, frames: usize, at: egui::Pos2, mut f: impl FnMut(&mut Ui)) -> bool {
        let mut repaint = false;
        for i in 0..frames {
            let mut input = egui::RawInput { time: Some(t0 + i as f64 / 60.0), ..Default::default() };
            if i == 0 {
                // Moved once: the pointer stays there (an input event repaints by itself).
                input.events.push(egui::Event::PointerMoved(at));
            }
            let mut out = ctx.run_ui(input, |ui| f(ui));
            out.textures_delta.clear();
            repaint = out.viewport_output.values().any(|v| v.repaint_delay.is_zero());
        }
        repaint
    }

    /// Plain buttons fade their fill on hover (repainting while it moves),
    /// then settle and stop repainting.
    #[test]
    fn buttons_fade_on_hover_and_settle() {
        let (ctx, _) = context();
        crate::design::set_effects(&ctx, crate::design::Effects::default());
        let rect = std::cell::Cell::new(egui::Rect::NOTHING);
        let mut show = |ui: &mut Ui| rect.set(button(ui, "Open project…").rect);
        frames(&ctx, 0.0, 3, egui::pos2(-50.0, -50.0), &mut show);
        let at = rect.get().center();
        assert!(frames(&ctx, 1.0, 3, at, &mut show), "fading in");
        assert!(!frames(&ctx, 1.05, 40, at, &mut show), "a settled hover asks for no repaint");
    }

    /// A popup that opens is scaled up from 0.98 for the opening time, then
    /// left untransformed; with Reduce animations it is never scaled.
    #[test]
    fn popups_pop_in_and_reduce_animations_skips_it() {
        for reduce in [false, true] {
            let (ctx, _) = context();
            crate::design::set_effects(&ctx, crate::design::Effects { reduce_motion: reduce, ..Default::default() });
            let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("test-popup"));
            let mut scaled = vec![];
            for frame in 0..30 {
                let input = egui::RawInput { time: Some(frame as f64 / 60.0), ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| {
                    if frame >= 2 {
                        egui::Area::new(layer.id).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
                            ui.label("menu");
                        });
                    }
                    pop_in_layers(ui.ctx());
                });
                out.textures_delta.clear();
                scaled.push(ctx.memory(|m| m.to_global.contains_key(&layer)));
            }
            if reduce {
                assert!(scaled.iter().all(|s| !s), "no scaling with Reduce animations");
            } else {
                assert!(scaled[2], "scaled on the frame it opens");
                assert!(!scaled[29], "untransformed once the opening is over");
            }
        }
    }

    /// Reduce animations also takes egui's own fades and openings to zero.
    #[test]
    fn reduce_animations_stops_egui_animations() {
        let (ctx, theme) = context();
        style::apply_look(&ctx, &theme, style::Look { reduce_motion: true, ..Default::default() });
        assert_eq!(ctx.global_style().animation_time, 0.0);
        style::apply_look(&ctx, &theme, style::Look::default());
        assert_eq!(ctx.global_style().animation_time, crate::design::tokens::dur::OPEN);
    }
}
