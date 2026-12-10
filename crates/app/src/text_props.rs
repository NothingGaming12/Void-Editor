//! Properties of a text clip: words, font, size, colours and effects, fades.
//!
//! Every change is applied live (the preview redraws as you type or drag)
//! and the whole gesture becomes one undo step when it ends.

use crate::app::EditorApp;
use egui::{RichText, TextEdit};
use void_core::{AnimKind, Clip, Edge, Highlight, Project, Rgba, TextAlign, TextAnim, TextClip, Time};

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

/// A colour button for a straight RGBA colour (the alpha is part of the
/// colour). The picker's hue/saturation state is kept between frames: the
/// 8-bit colour alone loses the hue at black, white and grey.
pub(crate) fn color_button(ui: &mut egui::Ui, salt: &str, c: &mut Rgba) -> Change {
    let id = ui.make_persistent_id(("text-colour", salt));
    let mut hsva: egui::ecolor::Hsva = ui
        .data_mut(|d| d.get_temp::<egui::ecolor::Hsva>(id))
        .filter(|h| h.to_srgba_unmultiplied() == *c)
        .unwrap_or_else(|| egui::ecolor::Hsva::from_srgba_unmultiplied(*c));
    let changed =
        egui::color_picker::color_edit_button_hsva(ui, &mut hsva, egui::color_picker::Alpha::OnlyBlend).changed();
    if changed {
        *c = hsva.to_srgba_unmultiplied();
    }
    ui.data_mut(|d| d.insert_temp(id, hsva));
    if changed { Change::Live } else { Change::None }
}

fn amount(ui: &mut egui::Ui, v: &mut f32, max: f32, suffix: &str, tip: &str) -> Change {
    let resp =
        crate::widgets::field(ui, egui::DragValue::new(v).range(0.0..=max).speed(0.25).max_decimals(1).suffix(suffix));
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
    // Effects: a tick turns each on; its colour and amounts follow.
    let mut outline = st.outline_width > 0.0;
    let mut shadow = st.shadow_distance > 0.0;
    let mut boxed = st.box_color[3] > 0;
    row_toggle(ui, "Outline", &mut outline, hint, |ui| {
        change.merge(amount(ui, &mut st.outline_width, void_core::TextStyle::MAX_LENGTH, " px", "Outline thickness"));
        change.merge(color_button(ui, "outline", &mut st.outline_color));
    });
    row_toggle(ui, "Shadow", &mut shadow, hint, |ui| {
        change.merge(amount(ui, &mut st.shadow_blur, void_core::TextStyle::MAX_LENGTH, " blur", "Shadow softness"));
        change.merge(amount(ui, &mut st.shadow_distance, void_core::TextStyle::MAX_LENGTH, " px", "Shadow distance"));
        change.merge(color_button(ui, "shadow", &mut st.shadow_color));
    });
    row_toggle(ui, "Box", &mut boxed, hint, |ui| {
        change.merge(amount(ui, &mut st.box_padding, void_core::TextStyle::MAX_LENGTH, " px", "Space around the text"));
        change.merge(color_button(ui, "box", &mut st.box_color));
    });
    // Ticks: switching on picks a visible default; off sets the amount to 0.
    if outline != (st.outline_width > 0.0) {
        st.outline_width = if outline { 4.0 } else { 0.0 };
        change.merge(Change::Done);
    }
    if shadow != (st.shadow_distance > 0.0) {
        st.shadow_distance = if shadow { 6.0 } else { 0.0 };
        if shadow && st.shadow_color[3] == 0 {
            st.shadow_color[3] = 160;
        }
        change.merge(Change::Done);
    }
    if boxed != (st.box_color[3] > 0) {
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

    crate::widgets::section(ui, &theme, "Animation").on_hover_text(
        "How the text arrives and leaves. Slides, pops and fades reuse one picture; typewriter and blur draw a few",
    );
    let mut previewed = None;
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
                a.kind = kind;
                change.merge(Change::Done);
                previewed = (kind != AnimKind::None).then_some(intro);
            }
        });
    }
    let mut regenerate = false;
    if let Some(set) = set {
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
        let anims_changed = (tc.anim_in, tc.anim_out) != (original.anim_in, original.anim_out);
        let (style, anims) = (tc.style.clone(), (tc.anim_in, tc.anim_out));
        p.set_text(clip.id, tc);
        // A generated caption: the look is shared by the whole set (its
        // words never are), so one gesture restyles every caption.
        if let Some(set) = set.filter(|_| app.windows.captions.edit_all && style_changed) {
            p.set_caption_style(set, &style, None);
        }
        if let Some(set) = set.filter(|_| app.windows.captions.edit_all && anims_changed) {
            p.set_caption_anims(set, anims.0, anims.1);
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
fn row_toggle(
    ui: &mut egui::Ui,
    label: &str,
    on: &mut bool,
    hint: egui::Color32,
    controls: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        crate::widgets::checkbox(ui, on, RichText::new(label).color(hint));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_enabled_ui(*on, controls);
        });
    });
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
