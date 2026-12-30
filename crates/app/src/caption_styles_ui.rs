//! Caption styles in the UI: the gallery shared by the Captions dialog and
//! the properties panel, saving a caption's look as your own style, and the
//! one-shot preview of a text animation.
//!
//! A style is plain data ([`CaptionStyle`]); the six built-in ones are made
//! for the project's frame, your own live in `settings.toml`
//! (`caption_styles`) and scale to whatever frame they are applied to.

use crate::app::EditorApp;
use crate::theme::Theme;
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use void_core::{CaptionSetId, CaptionStyle, ClipId, Highlight, Time};

/// A style in the gallery.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub style: CaptionStyle,
    /// One of the user's own (can be deleted).
    pub custom: bool,
}

/// What the user did in the gallery.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    Apply(CaptionStyle),
    Delete(String),
}

/// The built-in styles for a frame, then the user's own.
pub fn entries(custom: &[CaptionStyle], canvas: [u32; 2]) -> Vec<Entry> {
    CaptionStyle::builtins(canvas)
        .into_iter()
        .map(|style| Entry { style, custom: false })
        .chain(custom.iter().cloned().map(|style| Entry { style, custom: true }))
        .collect()
}

/// `custom` with `style` added; a style of the same name is replaced (names
/// of built-in styles are taken: the new one gets " 2", " 3"...).
pub fn with_saved(custom: &[CaptionStyle], mut style: CaptionStyle) -> Vec<CaptionStyle> {
    let builtin: Vec<String> = void_core::BuiltinCaptionStyle::ALL.iter().map(|b| b.name().to_string()).collect();
    style.name = style.name.trim().to_string();
    if style.name.is_empty() {
        style.name = "My style".into();
    }
    let base = style.name.clone();
    let mut n = 1;
    while builtin.contains(&style.name) {
        n += 1;
        style.name = format!("{base} {n}");
    }
    let mut out: Vec<CaptionStyle> = custom.iter().filter(|s| s.name != style.name).cloned().collect();
    out.push(style);
    out
}

/// Width and height of a gallery card.
fn card_size() -> Vec2 {
    if crate::looks::is_pixel() { Vec2::new(121.6, 54.4) } else { Vec2::new(96.0, 48.0) }
}

/// A small sample of a style: "Hello there" in its font colours, outline,
/// box and highlight, painted on the card. (Approximate: the real picture
/// is drawn by the text rasterizer.)
fn paint_sample(ui: &egui::Ui, rect: Rect, s: &CaptionStyle) {
    let st = &s.style;
    let col = |c: [u8; 4]| Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
    let font = if st.bold { crate::style::semibold(14.0) } else { FontId::proportional(14.0) };
    let painter = ui.painter_at(rect);
    let centre = rect.center() + Vec2::new(0.0, -2.0);
    let galley = painter.layout_no_wrap("Hello there".into(), font.clone(), Color32::WHITE);
    let text_rect = Rect::from_center_size(centre, galley.size());
    if st.box_color[3] > 0 {
        painter.add(crate::looks::real_colour(text_rect.expand(3.0), 3.0, col(st.box_color)));
    }
    let first = painter.layout_no_wrap("Hello ".into(), font.clone(), Color32::WHITE).size().x;
    let split = |ui_pos: Pos2, color: Color32, painter: &egui::Painter| {
        // The first word may take the highlight colour; the rest the fill.
        let lit = match st.highlight {
            Highlight::Off => color,
            _ => col(st.highlight_color),
        };
        let a = painter.layout_no_wrap("Hello".into(), font.clone(), if color == col(st.color) { lit } else { color });
        painter.galley(ui_pos, a, color);
        let b = painter.layout_no_wrap("there".into(), font.clone(), color);
        painter.galley(Pos2::new(ui_pos.x + first, ui_pos.y), b, color);
    };
    if st.outline_width > 0.0 && st.outline_color[3] > 0 {
        let o = (st.outline_width / s.ref_height.max(1) as f32 * 540.0).clamp(1.0, 2.0);
        for (dx, dy) in [(-o, 0.0), (o, 0.0), (0.0, -o), (0.0, o), (-o, -o), (o, o), (-o, o), (o, -o)] {
            split(text_rect.min + Vec2::new(dx, dy), col(st.outline_color), &painter);
        }
    }
    split(text_rect.min, col(st.color), &painter);
}

/// The gallery: one card per style. Clicking applies it; right-clicking one of
/// your own offers Delete. Styles that need word timings are dimmed (and do
/// nothing) while `words_ok` is false.
pub fn gallery(
    ui: &mut egui::Ui,
    theme: &Theme,
    entries: &[Entry],
    selected: Option<&str>,
    words_ok: bool,
) -> Option<Pick> {
    let r = &theme.roles;
    let mut pick = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(6.0);
        for e in entries {
            let usable = words_ok || !e.style.needs_words();
            let (rect, resp) = ui.allocate_exact_size(card_size(), Sense::click());
            let on = selected == Some(e.style.name.as_str());
            let bg = if resp.hovered() && usable { r.widget_hover } else { r.field };
            ui.painter().rect_filled(rect, 4.0, bg);
            let name_h = if crate::looks::is_pixel() { 20.0 } else { 17.0 };
            // Dark backdrop for the sample, like a video frame.
            let sample = Rect::from_min_max(rect.min + Vec2::new(3.0, 3.0), rect.max - Vec2::new(3.0, name_h));
            ui.painter().rect_filled(sample, 3.0, theme.overlay.lanes);
            let mut art = ui.new_child(egui::UiBuilder::new().max_rect(sample));
            if !usable {
                art.set_opacity(0.35);
            }
            paint_sample(&art, sample, &e.style);
            ui.painter().text(
                Pos2::new(rect.center().x, rect.bottom() - 0.5 * name_h + 0.5),
                Align2::CENTER_CENTER,
                &e.style.name,
                FontId::proportional(crate::style::TEXT_MICRO),
                if usable { r.text } else { r.text_disabled },
            );
            ui.painter().rect_stroke(
                rect,
                4.0,
                Stroke::new(if on { 1.5 } else { 1.0 }, if on { r.accent } else { r.border_subtle }),
                StrokeKind::Inside,
            );
            let mut resp = resp;
            if !usable {
                resp = resp.on_hover_text("Needs word timing: regenerate these captions to use it");
            } else if e.style.needs_words() {
                resp = resp.on_hover_text("Highlights each word as it is spoken");
            }
            if resp.clicked() && usable {
                pick = Some(Pick::Apply(e.style.clone()));
            }
            if e.custom {
                crate::widgets::context_menu(&resp, |ui| {
                    if crate::widgets::button(ui, "Delete style").clicked() {
                        pick = Some(Pick::Delete(e.style.name.clone()));
                        ui.close();
                    }
                });
            }
        }
    });
    pick
}

impl EditorApp {
    /// The styles on offer for this project (built-ins, then saved ones).
    pub fn caption_style_entries(&self) -> Vec<Entry> {
        entries(&self.settings.caption_styles, [self.project.width, self.project.height])
    }

    /// The style new captions get: the one last picked, else Default.
    pub fn chosen_caption_style(&self) -> CaptionStyle {
        let all = self.caption_style_entries();
        all.iter().find(|e| e.style.name == self.settings.caption_style).unwrap_or(&all[0]).style.clone()
    }

    /// Give a whole caption set `style` (one undo step).
    pub fn apply_caption_style(&mut self, set: CaptionSetId, style: &CaptionStyle) {
        self.edit("Caption style", |p| p.apply_caption_style(set, style));
        self.settings.caption_style = style.name.clone();
        self.settings.save();
        self.status = Some(format!("Caption style: {}", style.name));
    }

    /// Keep the look of caption `clip` as one of your own styles.
    pub fn save_caption_style(&mut self, clip: ClipId, name: &str) {
        let Some((_, c)) = self.project.clip(clip) else { return };
        let Some(text) = c.text.as_ref() else { return };
        let style = CaptionStyle::from_clip(name, text, c.transform, self.project.height);
        let saved = with_saved(&self.settings.caption_styles, style);
        self.settings.caption_style = saved.last().map(|s| s.name.clone()).unwrap_or_default();
        self.status = Some(format!("Saved caption style \"{}\"", self.settings.caption_style));
        self.settings.caption_styles = saved;
        self.settings.save();
    }

    /// Delete one of your own styles.
    pub fn delete_caption_style(&mut self, name: &str) {
        self.settings.caption_styles.retain(|s| s.name != name);
        if self.settings.caption_style == name {
            self.settings.caption_style = "Default".into();
        }
        self.settings.save();
    }

    /// Play a text clip's In (or Out) animation once in the preview: a moment
    /// before it starts to a moment after it ends, then pause.
    pub fn preview_text_anim(&mut self, clip: ClipId, intro: bool) {
        let Some((_, c)) = self.project.clip(clip) else { return };
        let anims = match (c.text.as_ref(), c.shape.as_ref()) {
            (Some(t), _) => (t.anim_in, t.anim_out),
            (_, Some(s)) => (s.anim_in, s.anim_out),
            _ => return,
        };
        let len = Time::from_seconds((if intro { anims.0 } else { anims.1 }).clamped().seconds as f64);
        let lead = Time::from_seconds(0.2);
        let (from, until) = if intro {
            ((c.start - lead).max(Time::ZERO), c.start + len + lead)
        } else {
            ((c.end() - len - lead).max(c.start), c.end() + lead)
        };
        self.player.pause();
        self.player.seek(from);
        self.player.play();
        self.tools.anim_preview_until = Some(until);
    }

    /// Stop the one-shot animation preview when it has run its course.
    pub fn step_anim_preview(&mut self) {
        let Some(until) = self.tools.anim_preview_until else { return };
        if !self.player.is_playing() {
            self.tools.anim_preview_until = None;
        } else if self.player.position() >= until {
            self.player.pause();
            self.tools.anim_preview_until = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{BuiltinCaptionStyle, TextClip, Transform};

    #[test]
    fn built_ins_come_first_then_your_own() {
        let mine = CaptionStyle { name: "Mine".into(), ..CaptionStyle::default() };
        let all = entries(std::slice::from_ref(&mine), [1920, 1080]);
        assert_eq!(all.len(), 7);
        assert!(all[..6].iter().all(|e| !e.custom) && all[6].custom && all[6].style.name == "Mine");
        assert_eq!(all[3].style.name, BuiltinCaptionStyle::ShortsPop.name());
    }

    #[test]
    fn saving_replaces_the_same_name_and_never_takes_a_built_in_name() {
        let clip = TextClip::new("x");
        let a = CaptionStyle::from_clip("Mine", &clip, Transform { y: 0.1, ..Transform::IDENTITY }, 1080);
        let b = CaptionStyle::from_clip("Mine", &clip, Transform { y: 0.4, ..Transform::IDENTITY }, 1080);
        let list = with_saved(&with_saved(&[], a), b);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].y, 0.4);
        let karaoke = CaptionStyle::from_clip("Karaoke", &clip, Transform::IDENTITY, 1080);
        let list = with_saved(&list, karaoke);
        assert_eq!(list.last().unwrap().name, "Karaoke 2");
        assert_eq!(
            with_saved(&[], CaptionStyle::from_clip("  ", &clip, Transform::IDENTITY, 1080))[0].name,
            "My style"
        );
    }

    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, words_ok: bool, out: &mut Option<Pick>) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(700.0, 200.0))),
            events,
            ..Default::default()
        };
        let theme = Theme::load_default();
        let all = entries(&[], [1920, 1080]);
        let mut out_frame = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                if let Some(p) = gallery(ui, &theme, &all, Some("Boxed"), words_ok) {
                    *out = Some(p);
                }
            });
        });
        out_frame.textures_delta.clear();
    }

    fn click(pos: Pos2) -> Vec<egui::Event> {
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

    #[test]
    fn clicking_a_card_applies_that_style_and_word_styles_wait_for_timings() {
        // Cards are laid out left to right from the panel's corner.
        let card = |i: usize| {
            Pos2::new(8.0 + (card_size().x + 6.0) * i as f32 + card_size().x / 2.0, 8.0 + card_size().y / 2.0)
        };
        for (words_ok, index, expect) in
            [(true, 1, Some("Boxed")), (true, 4, Some("Karaoke")), (false, 4, None), (false, 5, Some("Minimal"))]
        {
            let ctx = egui::Context::default();
            let mut got = None;
            frame(&ctx, vec![], words_ok, &mut got);
            frame(&ctx, vec![egui::Event::PointerMoved(card(index))], words_ok, &mut got);
            frame(&ctx, click(card(index)), words_ok, &mut got);
            frame(&ctx, vec![], words_ok, &mut got);
            let name = got.map(|p| match p {
                Pick::Apply(s) => s.name,
                Pick::Delete(n) => n,
            });
            assert_eq!(name.as_deref(), expect, "card {index} with words_ok={words_ok}");
        }
    }
}
