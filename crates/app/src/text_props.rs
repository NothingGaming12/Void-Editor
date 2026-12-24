//! Properties of a text clip: words, font, size, colours and effects, fades.
//!
//! Every change is applied live (the preview redraws as you type or drag)
//! and the whole gesture becomes one undo step when it ends.

use crate::app::EditorApp;
use egui::{RichText, TextEdit};
use void_core::{
    AnimKind, Clip, Edge, Highlight, LoopKind, Project, Rgba, TextAlign, TextAnim, TextClip, TextLoop, Time,
};

/// Undo label of every text edit (they merge into one step per gesture).
const LABEL: &str = "Edit text";

/// What a control did this frame.
#[derive(Copy, Clone, PartialEq, Eq)]
pub(crate) enum Change {
    None,
    /// Still going (typing, dragging): apply live.
    Live,
    /// A discrete change (a click, a colour chosen): apply and close the step.
    Done,
}

impl Change {
    pub(crate) fn of_drag(resp: &egui::Response) -> Self {
        if resp.changed() { Change::Live } else { Change::None }
    }

    pub(crate) fn merge(&mut self, other: Change) {
        if other != Change::None && (*self == Change::None || other == Change::Done) {
            *self = other;
        }
    }
}

/// A labelled row: the label on the left, controls right-aligned.
pub(crate) fn row<R>(ui: &mut egui::Ui, label: &str, hint: egui::Color32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        crate::widgets::row_label(ui, label, hint);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add).inner
    })
    .inner
}

/// The Distance row of a slide (nothing for other animations). `end` names
/// the row's end of the clip ("In", "Out").
pub(crate) fn distance_row(ui: &mut egui::Ui, theme: &crate::theme::Theme, end: &str, a: &mut TextAnim) -> Change {
    if !a.kind.is_slide() {
        return Change::None;
    }
    let [near, far] = TextAnim::DISTANCE;
    let range = [near, far, TextAnim::DEFAULT_DISTANCE];
    let tip = "How far the slide travels, in percent of the frame";
    live(crate::effects_props::slider_row(
        ui,
        &theme.roles,
        &format!("{end} distance"),
        tip,
        &mut a.distance,
        range,
        100.0,
        " %",
    ))
}

/// The outcome of a [`crate::effects_props::slider_row`] as a [`Change`].
fn live(hit: Option<bool>) -> Change {
    match hit {
        None => Change::None,
        Some(false) => Change::Live,
        Some(true) => Change::Done,
    }
}

/// The Speed row of an animation that shows `count` letters or words one by
/// one: another way to set its length.
fn speed_row(ui: &mut egui::Ui, theme: &crate::theme::Theme, end: &str, count: usize, a: &mut TextAnim) -> Change {
    let unit = match a.kind {
        AnimKind::Typewriter => " letters/s",
        AnimKind::Words => " words/s",
        _ => return Change::None,
    };
    let mut change = Change::None;
    let count = count.max(1) as f32;
    row(ui, &format!("{end} speed"), theme.roles.text_hint, |ui| {
        let mut speed = count / a.seconds;
        let range = count / TextAnim::MAX_SECONDS..=count / 0.05;
        let field = egui::DragValue::new(&mut speed).range(range).speed(0.1).max_decimals(1).suffix(unit);
        let resp = crate::widgets::field(ui, field);
        if resp.changed() {
            a.seconds = (count / speed).clamp(0.05, TextAnim::MAX_SECONDS);
            change = Change::Live;
        }
        resp.on_hover_text("Sets the length from the speed (a longer text at this length runs faster)");
    });
    change
}

/// The Emphasis rows: a movement that repeats while the text is shown.
fn emphasis_rows(ui: &mut egui::Ui, theme: &crate::theme::Theme, e: &mut TextLoop) -> Change {
    let mut change = Change::None;
    row(ui, "Emphasis", theme.roles.text_hint, |ui| {
        crate::widgets::combo("text-emphasis").width(110.0).selected_text(e.kind.label()).show_ui(ui, |ui| {
            for k in LoopKind::ALL {
                if ui.selectable_label(e.kind == k, k.label()).clicked() && e.kind != k {
                    *e = TextLoop { amount: e.amount, ..TextLoop::new(k) };
                    change = Change::Done;
                }
            }
        });
    });
    if e.is_none() || matches!(e.kind, LoopKind::Unknown(_)) {
        return change;
    }
    let r = &theme.roles;
    let strength = [0.0, 1.0, TextLoop::DEFAULT_AMOUNT];
    let tip = "How strong the movement is";
    change.merge(live(crate::effects_props::slider_row(ui, r, "Strength", tip, &mut e.amount, strength, 100.0, " %")));
    // The slider covers the useful range; faster values can be in a project.
    let [slow, fast] = [TextLoop::HZ[0], e.hz.max(15.0)];
    let speed = [slow, fast, e.kind.default_hz()];
    let tip = "Repeats per second";
    change.merge(live(crate::effects_props::slider_row(ui, r, "Speed", tip, &mut e.hz, speed, 1.0, " /s")));
    change
}

/// A colour button for a straight RGBA colour (the alpha is part of the
/// colour). The picker's hue/saturation state is kept between frames: the
/// 8-bit colour alone loses the hue at black, white and grey.
pub(crate) fn color_button(ui: &mut egui::Ui, salt: &str, c: &mut Rgba) -> Change {
    color_button_with(ui, salt, c, egui::color_picker::Alpha::OnlyBlend)
}

/// [`color_button`], with or without an opacity slider.
pub(crate) fn color_button_with(
    ui: &mut egui::Ui,
    salt: &str,
    c: &mut Rgba,
    alpha: egui::color_picker::Alpha,
) -> Change {
    let id = ui.make_persistent_id(("text-colour", salt));
    let mut hsva: egui::ecolor::Hsva = ui
        .data_mut(|d| d.get_temp::<egui::ecolor::Hsva>(id))
        .filter(|h| h.to_srgba_unmultiplied() == *c)
        .unwrap_or_else(|| egui::ecolor::Hsva::from_srgba_unmultiplied(*c));
    let button = egui::color_picker::color_edit_button_hsva(ui, &mut hsva, alpha);
    let changed = button.changed();
    // Themes with strong outlines outline this too (a black colour on a black panel).
    let (edge, panel) = (ui.visuals().widgets.inactive.bg_stroke, ui.visuals().panel_fill);
    if crate::theme::contrast(edge.color, panel) >= 3.0 {
        ui.painter().rect_stroke(button.rect, crate::style::RADIUS, edge, egui::StrokeKind::Inside);
    }
    if changed {
        *c = hsva.to_srgba_unmultiplied();
    }
    if crate::looks::is_pixel() {
        crate::looks::pixel::swatch(ui.painter(), button.rect, *c);
    }
    ui.data_mut(|d| d.insert_temp(id, hsva));
    if changed { Change::Live } else { Change::None }
}

fn amount(ui: &mut egui::Ui, v: &mut f32, max: f32, suffix: &str, tip: &str) -> Change {
    let resp =
        // As wide as its column: a wider field would be cut off at the scroll bar.
        crate::widgets::field_min(
            ui,
            egui::DragValue::new(v).range(0.0..=max).speed(0.25).max_decimals(1).suffix(suffix),
            crate::style::PROP_FIELD_W,
        );
    let ch = Change::of_drag(&resp);
    resp.on_hover_text(tip);
    ch
}

/// A searchable list of installed font families.
fn font_picker(ui: &mut egui::Ui, family: &mut String) -> Change {
    let mut change = Change::None;
    crate::widgets::combo("text-font")
        .selected_text(family.as_str())
        .width(ui.available_width())
        // The default closes the popup on any click inside it, including the
        // click that focuses the search field. Close on outside clicks and on
        // picking a font instead.
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let filter_id = ui.scope_id().with("font-filter");
            let mut filter: String = ui.data_mut(|d| d.get_temp(filter_id).unwrap_or_default());
            ui.add(TextEdit::singleline(&mut filter).hint_text("Search fonts"));
            ui.data_mut(|d| d.insert_temp(filter_id, filter.clone()));
            let Some(families) = void_text::families() else {
                ui.label("Loading fonts…");
                return;
            };
            let needle = filter.to_lowercase();
            egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                for name in families.iter().filter(|n| needle.is_empty() || n.to_lowercase().contains(&needle)) {
                    if ui.selectable_label(name == family, name).clicked() {
                        *family = name.clone();
                        change = Change::Done;
                        ui.close();
                    }
                }
            });
        });
    change
}

/// The text section of the properties panel for one text clip.
pub fn show(app: &mut EditorApp, ui: &mut egui::Ui, clip: &Clip) {
    let Some(original) = clip.text.as_ref().filter(|_| clip.is_text()) else { return };
    let r = app.theme.roles.clone();
    let hint = r.text_hint;
    let mut tc: TextClip = original.clone();
    let mut change = Change::None;

    let set = app.project.caption_set_of(clip.id);
    if let Some(set) = set {
        caption_set_controls(app, ui, clip, set);
    }
    let theme = app.theme.clone();
    crate::widgets::section(ui, &theme, "Text");
    let resp = ui.add(
        TextEdit::multiline(&mut tc.text).desired_rows(3).desired_width(f32::INFINITY).hint_text("Type some text"),
    );
    change.merge(Change::of_drag(&resp));
    let typing = resp.has_focus();
    if tc.text != original.text {
        // The word timings point into the old text.
        tc.words.clear();
    }

    ui.add_space(4.0);
    change.merge(font_picker(ui, &mut tc.style.family));
    let st = &mut tc.style;
    row(ui, "Size", hint, |ui| {
        let resp = crate::widgets::field(
            ui,
            egui::DragValue::new(&mut st.size)
                .range(void_core::TextStyle::MIN_SIZE..=void_core::TextStyle::MAX_SIZE)
                .speed(0.5)
                .max_decimals(0)
                .suffix(" px"),
        );
        change.merge(Change::of_drag(&resp));
        resp.on_hover_text("Font size in pixels of the project frame");
        for (on, label, tip) in [(&mut st.italic, "I", "Italic"), (&mut st.bold, "B", "Bold")] {
            if ui.selectable_label(*on, RichText::new(label).strong()).on_hover_text(tip).clicked() {
                *on = !*on;
                change.merge(Change::Done);
            }
        }
    });
    row(ui, "Align", hint, |ui| {
        let options = [(TextAlign::Left, "Left"), (TextAlign::Center, "Centre"), (TextAlign::Right, "Right")];
        if crate::widgets::segmented(ui, &theme, &mut st.align, &options) {
            change.merge(Change::Done);
        }
    });
    row(ui, "Colour", hint, |ui| change.merge(color_button(ui, "fill", &mut st.color)));

    crate::widgets::section(ui, &theme, "Effects");
    crate::screenshot::scroll_here(ui, "text-effects");
    // Effects: a tick turns each on; its colour and amounts follow.
    // The ticks read the same rules the rasterizer draws by.
    let mut outline = st.outline_on();
    let mut shadow = st.shadow_on();
    let mut boxed = st.box_on();
    // One grid for the three rows: tick and label | swatch | two amount
    // columns, the px amount always in the right one.
    let max = void_core::TextStyle::MAX_LENGTH;
    let stacked = !effect_labels_fit(ui, &["Outline", "Shadow", "Box"]);
    change.merge(effect_row(
        ui,
        "Outline",
        &mut outline,
        hint,
        stacked,
        |ui| color_button(ui, "outline", &mut st.outline_color),
        None::<fn(&mut egui::Ui) -> Change>,
        |ui| amount(ui, &mut st.outline_width, max, " px", "Outline thickness"),
    ));
    change.merge(effect_row(
        ui,
        "Shadow",
        &mut shadow,
        hint,
        stacked,
        |ui| color_button(ui, "shadow", &mut st.shadow_color),
        Some(|ui: &mut egui::Ui| amount(ui, &mut st.shadow_blur, max, " blur", "Shadow softness")),
        |ui| amount(ui, &mut st.shadow_distance, max, " px", "Shadow distance"),
    ));
    change.merge(effect_row(
        ui,
        "Box",
        &mut boxed,
        hint,
        stacked,
        |ui| color_button(ui, "box", &mut st.box_color),
        None::<fn(&mut egui::Ui) -> Change>,
        |ui| amount(ui, &mut st.box_padding, max, " px", "Space around the text"),
    ));
    // Ticks: switching on picks a visible default; off sets the amount to 0.
    if outline != st.outline_on() {
        st.outline_width = if outline { st.outline_width.max(4.0) } else { 0.0 };
        if outline && st.outline_color[3] == 0 {
            st.outline_color[3] = 255;
        }
        change.merge(Change::Done);
    }
    if shadow != st.shadow_on() {
        st.shadow_distance = if shadow { 6.0 } else { 0.0 };
        if shadow && st.shadow_color[3] == 0 {
            st.shadow_color[3] = 160;
        }
        change.merge(Change::Done);
    }
    if boxed != st.box_on() {
        st.box_color[3] = if boxed { 190 } else { 0 };
        change.merge(Change::Done);
    }

    crate::widgets::section(ui, &theme, "Fade")
        .on_hover_text("Opacity ramps linearly (also draggable on the clip's top corners)");
    let max_fade = clip.duration.as_seconds() as f32;
    let (mut fade_in, mut fade_out) = (clip.fade_in.as_seconds() as f32, clip.fade_out.as_seconds() as f32);
    let mut fade_edit = None;
    for (label, value, edge) in [("Fade in", &mut fade_in, Edge::Start), ("Fade out", &mut fade_out, Edge::End)] {
        row(ui, label, hint, |ui| {
            let resp = crate::widgets::field(
                ui,
                egui::DragValue::new(value).range(0.0..=max_fade).speed(0.02).fixed_decimals(2).suffix(" s"),
            );
            if resp.changed() {
                fade_edit = Some((edge, Time::from_seconds(*value as f64)));
            }
            resp.on_hover_text("Opacity ramps linearly (also draggable on the clip's top corners)");
        });
    }

    crate::screenshot::scroll_here(ui, "text-animation");
    crate::widgets::section(ui, &theme, "Animation")
        .on_hover_text("How the text arrives (In) and leaves (Out), and a movement that repeats in between (Emphasis)");
    let mut previewed = None;
    let counts = [tc.text.chars().count(), tc.text.split_whitespace().count()];
    for (label, intro) in [("In", true), ("Out", false)] {
        let a = if intro { &mut tc.anim_in } else { &mut tc.anim_out };
        row(ui, label, hint, |ui| {
            let mut seconds = a.seconds;
            ui.add_enabled_ui(!a.is_none(), |ui| {
                let resp = crate::widgets::field(
                    ui,
                    egui::DragValue::new(&mut seconds)
                        .range(0.05..=TextAnim::MAX_SECONDS)
                        .speed(0.01)
                        .fixed_decimals(2)
                        .suffix(" s"),
                );
                if resp.changed() {
                    a.seconds = seconds;
                    change.merge(Change::Live);
                }
                resp.on_hover_text("Length of the animation");
            });
            let mut kind = a.kind;
            crate::widgets::combo(("text-anim", label)).width(110.0).selected_text(kind.label()).show_ui(ui, |ui| {
                for k in AnimKind::ALL {
                    ui.selectable_value(&mut kind, k, k.label());
                }
            });
            if kind != a.kind {
                a.set_kind(kind);
                change.merge(Change::Done);
                previewed = (kind != AnimKind::None).then_some(intro);
            }
        });
        change.merge(distance_row(ui, &theme, label, a));
        change.merge(speed_row(ui, &theme, label, counts[(a.kind == AnimKind::Words) as usize], a));
    }
    change.merge(emphasis_rows(ui, &theme, &mut tc.emphasis));
    if !tc.anim_in.is_none() || !tc.anim_out.is_none() || !tc.emphasis.is_none() {
        row(ui, "", hint, |ui| {
            if crate::widgets::small_button(ui, "Reset animation").on_hover_text("No In, Out or Emphasis").clicked() {
                (tc.anim_in, tc.anim_out, tc.emphasis) = (TextAnim::NONE, TextAnim::NONE, TextLoop::NONE);
                change.merge(Change::Done);
            }
        });
    }
    let mut regenerate = false;
    if let Some(set) = set {
        crate::screenshot::scroll_here(ui, "text-highlight");
        crate::widgets::section(ui, &theme, "Word highlight");
        if tc.has_word_timing() {
            row(ui, "Highlight", hint, |ui| {
                let mut h = tc.style.highlight;
                if crate::widgets::segmented(
                    ui,
                    &theme,
                    &mut h,
                    &[(Highlight::Fill, "Fill"), (Highlight::Word, "Word"), (Highlight::Off, "Off")],
                ) {
                    tc.style.highlight = h;
                    change.merge(Change::Done);
                }
            });
            row(ui, "Colour", hint, |ui| change.merge(color_button(ui, "highlight", &mut tc.style.highlight_color)));
            crate::widgets::hint(ui, &theme, "Word: the spoken word. Fill: every word spoken so far.");
            let tip = "Each word appears when it is spoken (works with the highlight and a box)";
            if crate::widgets::checkbox(ui, &mut tc.style.word_reveal, "Show words as spoken")
                .on_hover_text(tip)
                .changed()
            {
                change.merge(Change::Done);
            }
        } else {
            ui.label(
                RichText::new(
                    "These captions have no word timing (they were made before it was stored, or the clip is reversed), so word-by-word styles are off.",
                )
                .color(r.warning),
            );
            regenerate = crate::widgets::button(ui, "Regenerate captions")
                .on_hover_text("Transcribe again and replace this set")
                .clicked();
        }
        let _ = set;
    }

    // Apply what changed as one live edit; a gesture closes once the pointer
    // is up and no text is being typed.
    let mut edited: Option<Project> = None;
    if change != Change::None && tc != *original {
        let mut p = app.project.clone();
        let style_changed = tc.style != original.style;
        let anims = (tc.anim_in, tc.anim_out, tc.emphasis);
        let anims_changed = anims != (original.anim_in, original.anim_out, original.emphasis);
        let style = tc.style.clone();
        p.set_text(clip.id, tc);
        // A generated caption: the look is shared by the whole set (its
        // words never are), so one gesture restyles every caption.
        if let Some(set) = set.filter(|_| app.windows.captions.edit_all && style_changed) {
            p.set_caption_style(set, &style, None);
        }
        if let Some(set) = set.filter(|_| app.windows.captions.edit_all && anims_changed) {
            p.set_caption_anims(set, anims.0, anims.1, anims.2);
        }
        edited = Some(p);
    }
    if let Some((edge, len)) = fade_edit {
        let mut p = edited.take().unwrap_or_else(|| app.project.clone());
        p.set_fade(clip.id, edge, len);
        edited = Some(p);
    }
    match edited {
        Some(p) => app.apply_live(LABEL, p, change == Change::Done),
        None if !typing && !ui.input(|i| i.pointer.any_down()) => app.finish_live(LABEL),
        None => {}
    }
    // Picking a preset plays it once in the preview.
    if let Some(intro) = previewed {
        app.preview_text_anim(clip.id, intro);
    }
    if regenerate && let Some(set) = set {
        app.regenerate_captions(set);
    }
}

/// `label [tick]  <controls>`: the controls only respond while ticked.
/// One row of the Effects grid, the same columns in every row so nothing
/// overlaps at any panel width (down to [`crate::style::PROPS_MIN_W`]) or UI
/// scale: the tick and its label, then the colour swatch, then two amount
/// columns ([`crate::style::PROP_FIELD_W`] each; `a` may be empty). Each
/// control is exactly its column's width (clipped). `stacked` (the labels
/// don't fit beside the columns, see [`effect_labels_fit`]): the tick and label
/// get a line of their own above the columns. The swatch and amounts are
/// disabled while the tick is off.
#[allow(clippy::too_many_arguments)]
fn effect_row(
    ui: &mut egui::Ui,
    label: &str,
    on: &mut bool,
    hint: egui::Color32,
    stacked: bool,
    colour: impl FnOnce(&mut egui::Ui) -> Change,
    a: Option<impl FnOnce(&mut egui::Ui) -> Change>,
    b: impl FnOnce(&mut egui::Ui) -> Change,
) -> Change {
    use crate::style::SWATCH_W;
    let h = ui.spacing().interact_size.y;
    let line = |ui: &mut egui::Ui| ui.allocate_exact_size(egui::vec2(effect_width(ui), h), egui::Sense::hover()).0;
    // A cell: a child Ui on exactly this rectangle (it takes no space in the
    // parent), its widget stretched to the cell and clipped to it.
    let cell = |ui: &mut egui::Ui, rect: egui::Rect, enabled: bool, add: &mut dyn FnMut(&mut egui::Ui) -> Change| {
        let layout = egui::Layout::centered_and_justified(egui::Direction::LeftToRight);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
        child.set_clip_rect(rect.expand(1.0).intersect(ui.clip_rect()));
        if !enabled {
            child.disable();
        }
        add(&mut child)
    };
    let first = line(ui);
    let grid = if stacked { line(ui) } else { first };
    let cols = effect_columns(grid.left(), grid.width(), h).at(grid.top());
    let label_rect = if stacked { first } else { cols.label };
    let mut label_ui = ui.new_child(
        egui::UiBuilder::new().max_rect(label_rect).layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    label_ui.set_clip_rect(label_rect.intersect(ui.clip_rect()));
    label_ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    crate::widgets::checkbox(&mut label_ui, on, RichText::new(label).color(hint));

    let enabled = *on;
    let mut change = Change::None;
    let mut colour = Some(colour);
    change.merge(cell(ui, cols.swatch, enabled, &mut |ui| {
        ui.spacing_mut().interact_size.x = SWATCH_W;
        colour.take().map_or(Change::None, |f| f(ui))
    }));
    let mut fields = [a.map(|f| Box::new(f) as Box<dyn FnOnce(&mut egui::Ui) -> Change>), Some(Box::new(b))];
    for (rect, f) in [cols.a, cols.b].into_iter().zip(&mut fields) {
        if let Some(f) = f.take() {
            let mut f = Some(f);
            change.merge(cell(ui, rect, enabled, &mut |ui| {
                // Tighter than other fields, so "12.5 blur" fits the column.
                ui.spacing_mut().button_padding.x = crate::style::S4;
                f.take().map_or(Change::None, |f| f(ui))
            }));
        }
    }
    change
}

/// Width of an Effects row: the available width, but never past the visible
/// (clipped) area, where a field's right edge would be cut off (a panel
/// without a scroll bar clips a little inside its available width).
fn effect_width(ui: &egui::Ui) -> f32 {
    let avail = ui.available_rect_before_wrap();
    (avail.right().min(ui.clip_rect().right() - 1.0) - avail.left()).max(0.0)
}

/// Whether every label (tick included) fits beside the Effects columns in
/// this Ui's width; if not, the rows stack (all of them, so they stay alike).
fn effect_labels_fit(ui: &egui::Ui, labels: &[&str]) -> bool {
    let room = effect_columns(0.0, effect_width(ui), 0.0).label.width();
    let s = ui.spacing();
    let font = egui::TextStyle::Button.resolve(ui.style());
    let widest = ui.fonts_mut(|f| {
        labels
            .iter()
            .map(|l| f.layout_no_wrap((*l).to_owned(), font.clone(), egui::Color32::WHITE).size().x)
            .fold(0.0, f32::max)
    });
    s.icon_width + s.icon_spacing + widest <= room
}

/// The cells of an Effects row (see [`effect_row`]).
#[derive(Clone, Copy, Debug)]
struct EffectColumns {
    label: egui::Rect,
    swatch: egui::Rect,
    a: egui::Rect,
    b: egui::Rect,
}

/// Columns for a row starting at `left`, `width` wide, `height` high (at y 0;
/// [`EffectColumns::at`] moves them): fixed swatch and amount columns from
/// the right, the label column the rest (never negative).
fn effect_columns(left: f32, width: f32, height: f32) -> EffectColumns {
    use crate::style::{PROP_FIELD_W, S4, SWATCH_W};
    let right = left + width;
    let span = |x0: f32, x1: f32| egui::Rect::from_min_max(egui::pos2(x0, 0.0), egui::pos2(x1.max(x0), height));
    let b = span(right - PROP_FIELD_W, right);
    let a = span(b.left() - S4 - PROP_FIELD_W, b.left() - S4);
    let swatch = span(a.left() - S4 - SWATCH_W, a.left() - S4);
    let label = span(left, (swatch.left() - S4).max(left));
    EffectColumns { label, swatch, a, b }
}

impl EffectColumns {
    fn at(self, top: f32) -> Self {
        let d = egui::vec2(0.0, top);
        Self {
            label: self.label.translate(d),
            swatch: self.swatch.translate(d),
            a: self.a.translate(d),
            b: self.b.translate(d),
        }
    }
}

/// The "generated caption" block at the top of a caption's properties: its
/// set, selecting and removing the whole set, and the switch that makes style
/// edits apply to all of it.
fn caption_set_controls(app: &mut EditorApp, ui: &mut egui::Ui, clip: &Clip, set: u64) {
    let r = app.theme.roles.clone();
    let members = app.project.caption_set_clips(set);
    ui.add_space(8.0);
    ui.label(
        RichText::new(format!("Generated caption ({} in this set)", members.len()))
            .color(r.text)
            .font(crate::style::semibold(crate::style::TEXT_BODY)),
    );
    let theme = app.theme.clone();
    crate::widgets::section(ui, &theme, "Caption style");
    let words_ok = app.project.caption_set_has_words(set);
    if !words_ok {
        ui.label(
            RichText::new("No word timing in this set: Shorts pop and Karaoke are off until you regenerate it.")
                .color(r.warning),
        );
    }
    let entries = app.caption_style_entries();
    let chosen = app.settings.caption_style.clone();
    match crate::caption_styles_ui::gallery(ui, &theme, &entries, Some(&chosen), words_ok) {
        Some(crate::caption_styles_ui::Pick::Apply(style)) => app.apply_caption_style(set, &style),
        Some(crate::caption_styles_ui::Pick::Delete(name)) => app.delete_caption_style(&name),
        None => {}
    }
    let name_id = ui.make_persistent_id("caption-style-name");
    let mut name: String = ui.data_mut(|d| d.get_temp(name_id).unwrap_or_default());
    ui.horizontal(|ui| {
        ui.add(TextEdit::singleline(&mut name).desired_width(110.0).hint_text("Name"));
        if crate::widgets::add_button_enabled(ui, !name.trim().is_empty(), egui::Button::new("Save as style"))
            .on_hover_text("Keep this caption's font, colours, position and animations as your own style")
            .clicked()
        {
            app.save_caption_style(clip.id, &name);
            name.clear();
        }
    });
    ui.data_mut(|d| d.insert_temp(name_id, name));
    crate::widgets::checkbox(ui, &mut app.windows.captions.edit_all, "Edit style for all captions together").on_hover_text(
        "On: font, size, colours and effects apply to every caption of the set as you change them. Each caption keeps its own words",
    );
    ui.horizontal(|ui| {
        if crate::widgets::button(ui, "Select all").clicked() {
            app.selection = members.iter().copied().collect();
        }
        if crate::widgets::button(ui, "Position for all")
            .on_hover_text("Put every caption of the set where this one is")
            .clicked()
        {
            let (style, transform) = (clip.text.as_ref().map(|t| t.style.clone()), clip.transform);
            if let Some(style) = style {
                app.edit("Caption position", |p| p.set_caption_style(set, &style, Some(transform)));
            }
        }
        if crate::widgets::button(ui, "Remove all")
            .on_hover_text("Delete every caption of the set (one undo step)")
            .clicked()
        {
            app.selection = [clip.id].into_iter().collect();
            app.remove_captions();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Effects grid: fixed swatch and amount columns, the same in every
    /// row, never overlapping each other or the label, from the narrowest
    /// panel to a wide one; at the default panel width the labels fit beside
    /// them, at the narrowest they stack (no "O..." labels).
    #[test]
    fn effect_rows_share_one_grid_that_never_overlaps() {
        use crate::style::{PROP_FIELD_W, PROPS_MIN_W, SWATCH_W};
        // Inner width of the panel: its frame margins and the scroll bar off.
        for panel in [PROPS_MIN_W, 250.0, 400.0] {
            let inner = panel - 28.0;
            let c = effect_columns(10.0, inner, 20.0);
            assert_eq!((c.swatch.width(), c.a.width(), c.b.width()), (SWATCH_W, PROP_FIELD_W, PROP_FIELD_W));
            assert!(c.label.right() < c.swatch.left() && c.swatch.right() < c.a.left() && c.a.right() < c.b.left());
            assert!((c.b.right() - (10.0 + inner)).abs() < 1e-3, "right-aligned to the row");
            assert!(c.label.width() >= 0.0);
            // Moving to another row keeps the columns.
            let d = c.at(40.0);
            assert_eq!((d.swatch.left(), d.b.left(), d.swatch.top()), (c.swatch.left(), c.b.left(), 40.0));
        }
        let ctx = egui::Context::default();
        crate::style::apply(&ctx, &crate::theme::Theme::load());
        let fits = |panel: f32| {
            let mut fit = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(panel - 28.0);
                ui.allocate_ui(egui::vec2(panel - 28.0, 100.0), |ui| {
                    fit = Some(effect_labels_fit(ui, &["Outline", "Shadow", "Box"]))
                });
            });
            out.textures_delta.clear(); // no renderer here
            fit.unwrap()
        };
        assert!(fits(250.0), "the default panel shows label and columns on one line");
        assert!(!fits(PROPS_MIN_W), "the narrowest stacks them");
    }

    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, family: &mut String) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 400.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                font_picker(ui, family);
            });
        });
        out.textures_delta.clear();
    }

    fn click(pos: egui::Pos2) -> Vec<egui::Event> {
        [true, false]
            .into_iter()
            .map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            })
            .collect()
    }

    /// Clicking inside the open font list (the search field) used to close it
    /// at once, so nothing could be typed. It must stay open and keep focus.
    #[test]
    fn clicking_the_search_field_keeps_the_font_list_open() {
        let ctx = egui::Context::default();
        let mut family = "JetBrains Mono".to_string();
        frame(&ctx, vec![], &mut family);
        // Open the combo box by clicking it.
        let box_pos = egui::pos2(60.0, 20.0);
        frame(&ctx, vec![egui::Event::PointerMoved(box_pos)], &mut family);
        frame(&ctx, click(box_pos), &mut family);
        frame(&ctx, vec![], &mut family);
        assert!(egui::Popup::is_any_open(&ctx), "the list should be open");
        // Click inside the list (where the search field is).
        let below = box_pos + egui::vec2(0.0, 30.0);
        frame(&ctx, vec![egui::Event::PointerMoved(below)], &mut family);
        frame(&ctx, click(below), &mut family);
        frame(&ctx, vec![], &mut family);
        assert!(egui::Popup::is_any_open(&ctx), "clicking inside the list must not close it");
    }
}
