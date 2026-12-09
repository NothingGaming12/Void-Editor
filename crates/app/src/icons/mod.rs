//! The icon set: Phosphor (regular weight) SVG sources in
//! `crates/app/assets/icons`, plus a few custom icons drawn on the same grid
//! (`custom-*.svg`), rasterized at the exact physical pixel size they are
//! shown at ([`raster`]), cached in an atlas per (icon, size) ([`cache`]) and
//! drawn 1:1 on whole physical pixels ([`place`]). Colour is a tint, so
//! hover, pressed, disabled and selected states cost nothing extra.
//!
//! Sizes are [`crate::design::tokens::icon`]: 14 (inline, checkboxes,
//! menus), 16 (tool bar, track headers, buttons; the default), 18 (play / pause).
//! docs/design-system.md, Icons, has the rules; the licence and sources are
//! in `crates/app/assets/icons/README.md`.

pub mod cache;
pub mod raster;
pub mod sheet;

use egui::{Color32, Painter, Pos2, Rect, Response, Sense, Ui, Vec2};

macro_rules! icon_set {
    ($( $(#[$doc:meta])* $name:ident => $file:literal, )*) => {
        /// An icon of the set (the file it is drawn from is [`Icon::file`]).
        #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
        pub enum Icon { $( $(#[$doc])* $name, )* }

        impl Icon {
            /// Every icon (the icon sheet, tests).
            pub const ALL: &[Icon] = &[$(Icon::$name),*];

            /// The SVG file name in `crates/app/assets/icons` (without `.svg`).
            #[cfg_attr(not(test), allow(dead_code))] // tests and the icon sheet's docs
            pub fn file(self) -> &'static str {
                match self { $(Icon::$name => $file),* }
            }

            /// The SVG source (embedded in the binary).
            pub fn svg(self) -> &'static str {
                match self { $(Icon::$name => include_str!(concat!("../../assets/icons/", $file, ".svg"))),* }
            }
        }
    };
}

icon_set! {
    // Transport
    /// Play and pause are Phosphor's fill weight: the one solid control, the primary action.
    Play => "play-fill",
    Pause => "pause-fill",
    /// Previous frame.
    StepBack => "skip-back",
    /// Next frame.
    StepForward => "skip-forward",
    PrevEdit => "caret-double-left",
    NextEdit => "caret-double-right",
    // Timeline tools
    Split => "scissors",
    /// Ripple delete: an arrow closing the gap up to a bar.
    RippleDelete => "arrow-line-left",
    Trash => "trash",
    /// Zoom block.
    Zoom => "magnifying-glass-plus",
    /// Blur block (a droplet, as before).
    Blur => "drop",
    /// Camera follow (a zoom block's focus following a subject). No control
    /// shows it yet; it is in the set for the timeline and tool bar PRs.
    CameraFollow => "crosshair-simple",
    /// Shake block: a frame with a motion line either side (custom).
    Shake => "custom-shake",
    /// Transition: a frame split by a diagonal (custom).
    Transition => "custom-transition",
    Text => "text-t",
    /// Shapes and callouts.
    Shape => "shapes",
    /// Text to speech: a voice.
    Speech => "user-sound",
    Captions => "subtitles",
    /// Bleep: a sine tone.
    Bleep => "wave-sine",
    /// Remove silence: waveform with the gap cut out (custom).
    Silence => "custom-silence",
    // Toggles
    Snap => "magnet-straight",
    Guides => "grid-four",
    /// Audio (a speaker).
    Audio => "speaker-simple-high",
    /// Track mute.
    Mute => "speaker-simple-slash",
    /// Track solo.
    Solo => "headphones",
    /// Proxies: a small frame standing in for a big one.
    Proxy => "picture-in-picture",
    // General
    Import => "download-simple",
    Export => "upload-simple",
    Folder => "folder-simple",
    Plus => "plus",
    Close => "x",
    ChevronDown => "caret-down",
    ChevronRight => "caret-right",
    Undo => "arrow-u-up-left",
    Redo => "arrow-u-up-right",
    Reset => "arrow-counter-clockwise",
    Eyedropper => "eyedropper",
    Warning => "warning",
    Check => "check",
    Keyboard => "keyboard",
    Video => "film-strip",
    Image => "image",
    /// Fit the timeline: arrows out to two bars (custom).
    Fit => "custom-fit",
}

/// Where an icon `size` points square centred on `center` is drawn on a
/// screen at `ppp` physical pixels per point: a whole number of physical
/// pixels wide, its corner on a pixel corner (so texels map 1:1 onto
/// pixels). Returns the rect in points and the size in physical pixels.
pub fn place(center: Pos2, size: f32, ppp: f32) -> (Rect, u32) {
    let size_px = (size * ppp).round().max(1.0);
    let min = ((center.to_vec2() * ppp) - Vec2::splat(size_px / 2.0)).round() / ppp;
    (Rect::from_min_size(min.to_pos2(), Vec2::splat(size_px / ppp)), size_px as u32)
}

/// Draw `icon` centred in `rect`, as large as its shorter side, tinted `color`.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    paint_sized(painter, rect.center(), rect.width().min(rect.height()), icon, color);
}

/// Draw `icon` `size` points square centred on `center`, tinted `color`.
pub fn paint_sized(painter: &Painter, center: Pos2, size: f32, icon: Icon, color: Color32) {
    let ppp = painter.pixels_per_point();
    let (rect, size_px) = place(center, size, ppp);
    if !painter.clip_rect().intersects(rect) {
        return;
    }
    if let Some(e) = cache::get(painter.ctx(), icon, size_px, ppp) {
        painter.image(e.texture, rect, e.uv, color);
    }
}

/// A small frameless icon button: a fill fades in on hover, `hover` colours
/// the icon then. `size` is the button; the icon is 16 pt (14 in buttons under 20).
pub fn button(ui: &mut Ui, icon: Icon, size: f32, color: Color32, hover: Color32, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let t = crate::design::motion::interact(ui.ctx(), &resp).hover;
    if t > 0.0 {
        let fill = ui.visuals().widgets.hovered.weak_bg_fill.gamma_multiply(t);
        ui.painter().rect_filled(rect, crate::style::RADIUS, fill);
    }
    let glyph = if size < 20.0 { crate::design::tokens::icon::SM } else { crate::design::tokens::icon::MD };
    paint_sized(ui.painter(), rect.center(), glyph, icon, crate::theme::mix(color, hover, t));
    resp.on_hover_text(tooltip)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_grid(v: f32, ppp: f32) -> bool {
        ((v * ppp) - (v * ppp).round()).abs() < 1e-3
    }

    /// Icon rects land on whole physical pixels with a whole-pixel size at
    /// any scale and any (fractional) layout position, and stay centred.
    #[test]
    fn icons_are_placed_on_the_pixel_grid() {
        for ppp in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for size in [14.0, 16.0, 18.0] {
                for c in [40.0, 40.3, 40.5, 40.77] {
                    let center = Pos2::new(c, c * 1.7);
                    let (r, px) = place(center, size, ppp);
                    assert_eq!(px as f32, (size * ppp).round());
                    for v in [r.left(), r.top(), r.right(), r.bottom()] {
                        assert!(on_grid(v, ppp), "ppp {ppp} size {size} c {c}: {r:?}");
                    }
                    assert!((r.width() * ppp - px as f32).abs() < 1e-3);
                    assert!((r.center() - center).length() <= 0.75 / ppp, "{r:?} vs {center:?}");
                }
            }
        }
    }

    /// Every icon parses, stays in its square, and draws something at every UI size and scale.
    #[test]
    fn every_icon_rasterizes_at_every_size() {
        for &icon in Icon::ALL {
            let svg = icon.svg();
            // Stroked icons spell the design stroke so it can be snapped; only fill-weight icons have none.
            let filled = icon.file().ends_with("-fill");
            assert!(svg.contains(raster::STROKE_ATTR) != filled, "{icon:?}: 16-unit strokes, or a -fill icon");
            for ppp in [1.0, 1.25, 1.5, 2.0] {
                for size in [14.0f32, 16.0, 18.0] {
                    let px = (size * ppp).round() as u32;
                    let m = raster::rasterize(svg, px).unwrap_or_else(|| panic!("{icon:?} does not parse"));
                    assert_eq!(m.alpha.len(), (px * px) as usize);
                    let ink: f32 = m.alpha.iter().map(|&a| a as f32 / 255.0).sum();
                    assert!(ink >= px as f32 / 2.0, "{icon:?} at {px} px draws almost nothing ({ink})");
                }
            }
        }
    }

    /// The raw coverage of `m` (undoing the text gamma), for measuring blur.
    fn coverage(m: &raster::Mask) -> Vec<f32> {
        m.alpha.iter().map(|&a| (a as f32 / 255.0).powf(1.0 / crate::style::TEXT_GAMMA)).collect()
    }

    /// Grid fitting never makes an icon softer, at any UI size and scale; and
    /// icons built from straight strokes come out crisp at 1x (the owner's
    /// 1080p screen): most of their ink is in fully covered pixels.
    #[test]
    fn grid_fitting_sharpens_and_straight_icons_are_crisp_at_1x() {
        for &icon in Icon::ALL {
            for px in [14, 16, 18, 20, 21, 24, 27, 28, 32, 36] {
                let fitted = raster::blur(&coverage(&raster::rasterize(icon.svg(), px).unwrap()));
                let plain = raster::blur(&coverage(&raster::rasterize_with(icon.svg(), px, false).unwrap()));
                assert!(fitted <= plain + 1e-3, "{icon:?} at {px} px: fitted {fitted:.3} > plain {plain:.3}");
            }
        }
        // Measured: 0.05-0.26 with hinting (0.17-1.23 with a whole-icon shift only).
        for icon in [Icon::Plus, Icon::Pause, Icon::Proxy, Icon::Silence, Icon::Shake, Icon::Guides] {
            for px in [14, 16, 18] {
                let b = raster::blur(&coverage(&raster::rasterize(icon.svg(), px).unwrap()));
                assert!(b < 0.3, "{icon:?} at {px} px: blur {b:.2}");
            }
        }
    }

    /// Drawing icons fills the cache once; later frames only hit it (no
    /// rasterizing per frame); a new scale rasterizes again at the new size.
    #[test]
    fn the_cache_rasterizes_once_per_icon_size_and_scale() {
        let ctx = egui::Context::default();
        let frame = |ctx: &egui::Context, zoom: f32| {
            ctx.set_zoom_factor(zoom);
            let mut out = ctx.run_ui(Default::default(), |ui| {
                let p = ui.painter();
                for (i, &icon) in [Icon::Play, Icon::Trash, Icon::Snap].iter().enumerate() {
                    paint_sized(p, Pos2::new(20.0 + 20.0 * i as f32, 20.0), 16.0, icon, Color32::WHITE);
                }
                paint_sized(p, Pos2::new(100.0, 20.0), 14.0, Icon::Play, Color32::RED);
            });
            out.textures_delta.clear(); // no renderer in tests
        };
        frame(&ctx, 1.0);
        let first = cache::stats(&ctx);
        assert_eq!(first.rasterized, 4, "{first:?}");
        assert_eq!((first.cached, first.pages), (4, 1));
        for _ in 0..10 {
            frame(&ctx, 1.0);
        }
        let later = cache::stats(&ctx);
        assert_eq!(later.rasterized, 4, "nothing rasterized after the first frame");
        assert!(later.hits >= 40);
        // Moving to a 1.5x monitor: rasterized once more at the new pixel sizes, then cached.
        frame(&ctx, 1.5);
        frame(&ctx, 1.5);
        let scaled = cache::stats(&ctx);
        assert_eq!(scaled.rasterized, 8);
        assert_eq!(scaled.cached, 4, "the old scale's entries are gone");
    }

    /// What is drawn is one quad per icon with texel-exact UVs, at the snapped rect.
    #[test]
    fn icons_draw_one_textured_quad_on_the_grid() {
        let ctx = egui::Context::default();
        ctx.set_zoom_factor(1.25);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let p = ui.painter().clone();
            let layer = p.layer_id();
            let before = ui.ctx().graphics(|g| g.get(layer).map_or(0, |l| l.all_entries().count()));
            paint(&p, Rect::from_min_size(Pos2::new(10.3, 10.6), Vec2::splat(16.0)), Icon::Split, Color32::WHITE);
            let shapes: Vec<_> = ui.ctx().graphics(|g| {
                g.get(layer).map(|l| l.all_entries().skip(before).cloned().collect()).unwrap_or_default()
            });
            assert_eq!(shapes.len(), 1);
            let egui::Shape::Mesh(mesh) = &shapes[0].shape else { panic!("{:?}", shapes[0].shape) };
            assert_eq!(mesh.vertices.len(), 4);
            for v in &mesh.vertices {
                assert!(on_grid(v.pos.x, 1.25) && on_grid(v.pos.y, 1.25), "{:?}", v.pos);
                let texel = v.uv * 256.0;
                assert!((texel.x - texel.x.round()).abs() < 1e-3 && (texel.y - texel.y.round()).abs() < 1e-3);
            }
            let w = (mesh.vertices[1].pos.x - mesh.vertices[0].pos.x).abs().max(1e-3) * 1.25;
            assert!((w - 20.0).abs() < 1e-3, "16 pt at 1.25x is 20 px: {w}");
        });
        out.textures_delta.clear();
    }
}
