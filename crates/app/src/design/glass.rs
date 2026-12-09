//! The glass material (docs/design-system.md section 6): a reusable
//! primitive for panels, the pill toolbar, menus and dialogs.
//!
//! Glass is painted with ordinary egui shapes, back to front: the
//! elevation's shadow, an opaque base of what is behind (the window
//! background), the **blurred preview picture** where the surface lies over
//! it, a tint, a tiling grain, a top sheen and an edge highlight.
//!
//! The blurred picture comes from `void_render::Backdrop`, run by the
//! preview ([`crate::app::EditorApp::redraw_preview`]) only when a glass
//! surface overlapped the picture in the last frame: surfaces report that
//! through [`take_wanted`], and the preview publishes the texture and the
//! picture's screen rect with [`publish`]. Behind chrome there is only flat
//! colour, so there the base colour *is* the blur (the "cheap fake").

use super::tokens::{Elevation, GlassLevel, radius};
use crate::theme::{Theme, with_alpha};
use egui::{Color32, CornerRadius, InnerResponse, Margin, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, epaint};

/// Size of the tiling grain texture (px).
const GRAIN: usize = 64;
/// Sheen: strongest at the top, gone at this fraction of the height.
const SHEEN_DEPTH: f32 = 0.45;
/// Sheen strength at the top (times the level's `sheen`).
const SHEEN_ALPHA: f32 = 0.06;

/// What the preview publishes each frame for glass to sample.
#[derive(Clone, Copy, Debug)]
pub struct Backdrop {
    /// The blurred picture (registered with egui), if one has been made.
    pub texture: Option<egui::TextureId>,
    /// Where the picture is on screen (`Rect::NOTHING` when none is shown).
    pub picture: Rect,
}

impl Default for Backdrop {
    fn default() -> Self {
        Self { texture: None, picture: Rect::NOTHING }
    }
}

fn backdrop_id() -> egui::Id {
    egui::Id::unique("glass-backdrop")
}

fn wanted_id() -> egui::Id {
    egui::Id::unique("glass-backdrop-wanted")
}

/// Publish the blurred picture and where the picture is (the preview, once
/// per frame).
pub fn publish(ctx: &egui::Context, backdrop: Backdrop) {
    ctx.data_mut(|d| d.insert_temp(backdrop_id(), backdrop));
}

/// The last published backdrop.
pub fn backdrop(ctx: &egui::Context) -> Backdrop {
    ctx.data(|d| d.get_temp(backdrop_id())).unwrap_or_default()
}

/// Whether a glass surface overlapped the picture since the last call (and
/// so wants the blurred picture): the preview blurs only then.
pub fn take_wanted(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(wanted_id())).unwrap_or(false)
}

fn mark_wanted(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(wanted_id(), true));
}

/// One glass surface's shape and depth.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Glass {
    pub radius: f32,
    pub elevation: Elevation,
}

impl Glass {
    /// A docked card.
    pub const CARD: Glass = Glass { radius: radius::CARD, elevation: Elevation::Card };
    /// A dialog or window.
    pub const DIALOG: Glass = Glass { radius: radius::XL, elevation: Elevation::Dialog };
    /// A menu, popover or tooltip (used from `design-dialogs` on).
    #[allow(dead_code)]
    pub const POPOVER: Glass = Glass { radius: radius::LG, elevation: Elevation::Popover };

    /// A pill `height` tall (the floating toolbar).
    pub fn pill(height: f32) -> Glass {
        Glass { radius: radius::pill(height), elevation: Elevation::Float }
    }

    /// Menus and dialogs tint with `raised`, cards and pills with `glass`.
    fn raised(&self) -> bool {
        matches!(self.elevation, Elevation::Popover | Elevation::Dialog)
    }
}

/// The grain and sheen textures, made once per context.
#[derive(Clone)]
struct Textures {
    grain: egui::TextureHandle,
    sheen: egui::TextureHandle,
}

fn textures(ctx: &egui::Context) -> Textures {
    let id = egui::Id::unique("glass-textures");
    if let Some(t) = ctx.data(|d| d.get_temp::<Textures>(id)) {
        return t;
    }
    // Deterministic white noise (a hash, no RNG state): white at a random alpha.
    let grain = egui::ColorImage::new(
        [GRAIN, GRAIN],
        (0..GRAIN * GRAIN)
            .map(|i| {
                let mut x = (i as u32).wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
                x ^= x >> 16;
                x = x.wrapping_mul(0x7FEB_352D);
                x ^= x >> 15;
                Color32::from_white_alpha((x >> 24) as u8)
            })
            .collect(),
    );
    // A vertical ramp: opaque white at the top, clear from SHEEN_DEPTH down.
    let rows = 64;
    let sheen = egui::ColorImage::new(
        [1, rows],
        (0..rows)
            .map(|y| {
                let t = (y as f32 + 0.5) / rows as f32;
                Color32::from_white_alpha(((1.0 - t / SHEEN_DEPTH).max(0.0) * 255.0).round() as u8)
            })
            .collect(),
    );
    let t = Textures {
        grain: ctx.load_texture("glass-grain", grain, egui::TextureOptions::LINEAR_REPEAT),
        sheen: ctx.load_texture("glass-sheen", sheen, egui::TextureOptions::LINEAR),
    };
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

/// Per-corner radii of `part` (a piece of `whole`): round where a corner of
/// `part` is a corner of `whole`, square where `part` was cut.
fn cut_corners(whole: Rect, part: Rect, r: u8) -> CornerRadius {
    let at = |a: Pos2, b: Pos2| if (a - b).length() < 0.5 { r } else { 0 };
    CornerRadius {
        nw: at(part.left_top(), whole.left_top()),
        ne: at(part.right_top(), whole.right_top()),
        sw: at(part.left_bottom(), whole.left_bottom()),
        se: at(part.right_bottom(), whole.right_bottom()),
    }
}

/// The shapes of a glass surface at `rect`, back to front.
pub fn shapes(ctx: &egui::Context, theme: &Theme, rect: Rect, glass: Glass) -> Vec<Shape> {
    let effects = super::effects(ctx);
    let level: GlassLevel = effects.glass_level();
    let r = &theme.roles;
    let corners = radius::corners(glass.radius.min(rect.height() / 2.0).min(rect.width() / 2.0));
    let mut out = Vec::with_capacity(8);
    if let Some(s) = effects.shadow(glass.elevation) {
        let shadow = epaint::Shadow {
            offset: [0, s.offset_y.round() as i8],
            blur: s.blur.round().clamp(0.0, 255.0) as u8,
            spread: 0,
            color: with_alpha(r.shadow, s.alpha),
        };
        out.push(Shape::Rect(shadow.as_shape(rect, corners)));
    }
    // What is behind: the window background (opaque), so nothing sharp
    // shows through and glass over chrome matches glass over a black frame.
    out.push(Shape::Rect(epaint::RectShape::filled(rect, corners, r.letterbox)));
    if level.blur.is_some() {
        let b = backdrop(ctx);
        let part = rect.intersect(b.picture);
        if part.is_positive() && part.width() >= 1.0 && part.height() >= 1.0 {
            mark_wanted(ctx);
            if b.texture.is_none() {
                // The preview blurs it at the start of the next frame.
                ctx.request_repaint();
            }
            if let Some(texture) = b.texture {
                let uv = Rect::from_min_max(
                    ((part.min - b.picture.min) / b.picture.size()).to_pos2(),
                    ((part.max - b.picture.min) / b.picture.size()).to_pos2(),
                );
                // Multiplying by `glass_dim` keeps text readable over a white frame.
                let dim = (theme.glass_dim * 255.0).round() as u8;
                out.push(Shape::Rect(
                    epaint::RectShape::filled(
                        part,
                        cut_corners(rect, part, corners.nw),
                        Color32::from_rgb(dim, dim, dim),
                    )
                    .with_texture(texture, uv),
                ));
            }
        }
    }
    let (tint, alpha) = if glass.raised() { (r.raised, level.tint_raised) } else { (r.glass, level.tint) };
    out.push(Shape::Rect(epaint::RectShape::filled(rect, corners, with_alpha(tint, alpha))));
    if level.grain > 0.0 || level.sheen > 0.0 {
        let tex = textures(ctx);
        if level.grain > 0.0 {
            let g = GRAIN as f32;
            let uv = Rect::from_min_max((rect.min.to_vec2() / g).to_pos2(), (rect.max.to_vec2() / g).to_pos2());
            let a = (theme.glass_noise_alpha * level.grain * 255.0).round() as u8;
            out.push(Shape::Rect(
                epaint::RectShape::filled(rect, corners, Color32::from_white_alpha(a)).with_texture(tex.grain.id(), uv),
            ));
        }
        if level.sheen > 0.0 {
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            out.push(Shape::Rect(
                epaint::RectShape::filled(rect, corners, with_alpha(r.highlight, SHEEN_ALPHA * level.sheen))
                    .with_texture(tex.sheen.id(), uv),
            ));
        }
    }
    out.push(Shape::Rect(epaint::RectShape::stroke(
        rect,
        corners,
        Stroke::new(1.0, with_alpha(r.glass_edge, theme.glass_edge_alpha)),
        StrokeKind::Inside,
    )));
    // The top edge catches the light: a hairline between the corners.
    let inset = corners.nw.max(corners.ne) as f32;
    if rect.width() > 2.0 * inset + 2.0 {
        out.push(Shape::line_segment(
            [Pos2::new(rect.left() + inset, rect.top() + 0.5), Pos2::new(rect.right() - inset, rect.top() + 0.5)],
            Stroke::new(1.0, with_alpha(r.highlight, theme.highlight_alpha)),
        ));
    }
    out
}

/// The glass sheen alone (a highlight fading out down the top of `rect`),
/// in `color` (its alpha is the strength at the top): accent buttons.
pub fn sheen(painter: &egui::Painter, rect: Rect, corners: CornerRadius, color: Color32) {
    let tex = textures(painter.ctx());
    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    painter.add(epaint::RectShape::filled(rect, corners, color).with_texture(tex.sheen.id(), uv));
}

/// Paint glass at `rect` with `painter` (surfaces of a known size: cards,
/// the pill).
pub fn paint(painter: &egui::Painter, theme: &Theme, rect: Rect, glass: Glass) {
    painter.add(Shape::Vec(shapes(painter.ctx(), theme, rect, glass)));
}

/// Glass sized to its contents (dialogs): runs `add` inside `margin`, then
/// paints the glass behind what it drew. The shadow is not clipped to the
/// surrounding area (dialogs cast it outside their window).
pub fn frame<R>(
    ui: &mut Ui,
    theme: &Theme,
    glass: Glass,
    margin: Margin,
    add: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    let slot = ui.painter().add(Shape::Noop);
    let inner = ui.available_rect_before_wrap() - margin;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(*ui.layout()));
    let ret = add(&mut child);
    let rect = child.min_rect() + margin;
    let mut painter = ui.ctx().layer_painter(ui.layer_id());
    painter.set_opacity(ui.opacity());
    painter.set(slot, Shape::Vec(shapes(ui.ctx(), theme, rect, glass)));
    let response = ui.allocate_rect(rect, egui::Sense::hover());
    InnerResponse::new(ret, response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::{Effects, Quality};

    fn ctx(quality: Quality, glass: bool) -> egui::Context {
        let ctx = egui::Context::default();
        crate::design::set_effects(&ctx, Effects { quality, glass, reduce_motion: false });
        ctx
    }

    fn count(shapes: &[Shape], textured: bool) -> usize {
        shapes
            .iter()
            .filter(|s| matches!(s, Shape::Rect(r) if r.brush.is_some() == textured && r.fill != Color32::TRANSPARENT))
            .count()
    }

    /// Over the picture, Medium/High glass asks for the blur and draws it
    /// only on the overlapping part; Low and glass-off never do.
    #[test]
    fn only_real_glass_over_the_picture_wants_the_blur() {
        let theme = Theme::load_default();
        let picture = Rect::from_min_size(Pos2::new(100.0, 100.0), egui::vec2(400.0, 225.0));
        let dialog = Rect::from_min_size(Pos2::new(300.0, 200.0), egui::vec2(300.0, 300.0));
        let elsewhere = Rect::from_min_size(Pos2::new(700.0, 100.0), egui::vec2(100.0, 100.0));
        for (q, glass, wants) in [
            (Quality::Low, true, false),
            (Quality::Medium, true, true),
            (Quality::High, true, true),
            (Quality::High, false, false),
        ] {
            let ctx = ctx(q, glass);
            let mut out = ctx.run_ui(Default::default(), |ui| {
                let ctx = ui.ctx();
                publish(ctx, Backdrop { texture: Some(egui::TextureId::User(7)), picture });
                let s = shapes(ctx, &theme, dialog, Glass::DIALOG);
                let blurred = s.iter().find_map(|s| match s {
                    Shape::Rect(r)
                        if r.brush.as_ref().is_some_and(|b| b.fill_texture_id == egui::TextureId::User(7)) =>
                    {
                        Some(r.clone())
                    }
                    _ => None,
                });
                assert_eq!(blurred.is_some(), wants, "{q:?} glass {glass}");
                if let Some(b) = blurred {
                    assert_eq!(b.rect, dialog.intersect(picture), "blur only over the picture");
                    // Cut at the picture's right and bottom edges: only the dialog's top-left corner is round.
                    assert!(b.corner_radius.nw > 0 && b.corner_radius.se == 0);
                    assert!(b.brush.unwrap().uv.min.x > 0.0);
                }
                assert_eq!(take_wanted(ctx), wants);
                assert!(!take_wanted(ctx), "taking clears it");
                shapes(ctx, &theme, elsewhere, Glass::CARD);
                assert!(!take_wanted(ctx), "glass away from the picture wants nothing");
                // Grain and sheen only above Low.
                let card = shapes(ctx, &theme, elsewhere, Glass::CARD);
                let textured = count(&card, true);
                assert_eq!(textured > 0, q != Quality::Low && glass, "{q:?}");
            });
            out.textures_delta.clear();
        }
    }

    #[test]
    fn frame_wraps_its_contents() {
        let theme = Theme::load_default();
        let ctx = ctx(Quality::Medium, true);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let r = frame(ui, &theme, Glass::DIALOG, Margin::same(20), |ui| {
                ui.allocate_exact_size(egui::vec2(100.0, 50.0), egui::Sense::hover());
                7
            });
            assert_eq!(r.inner, 7);
            assert_eq!(r.response.rect.size(), egui::vec2(140.0, 90.0));
        });
        out.textures_delta.clear();
    }
}
