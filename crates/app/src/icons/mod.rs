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
    (@offset) => { (0.0f32, 0.0f32) };
    (@offset $dx:literal, $dy:literal) => { ($dx as f32, $dy as f32) };
    ($( $(#[$doc:meta])* $name:ident => $file:literal $(@ ($dx:literal, $dy:literal))?, )*) => {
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

            /// How far the drawing is moved (design units of the 256 grid, x right,
            /// y down) so its optical centre sits on the cell centre. See
            /// `crates/app/assets/icons/README.md`, Optical centring.
            pub fn offset(self) -> (f32, f32) {
                match self {
                    $(Icon::$name => icon_set!(@offset $($dx, $dy)?)),*
                }
            }
        }
    };
}

icon_set! {
    // Transport
    /// Play and pause are Phosphor's fill weight: the one solid control, the primary action.
    Play => "play-fill" @ (-12, 0),
    Pause => "pause-fill",
    /// Previous frame.
    StepBack => "skip-back",
    /// Next frame.
    StepForward => "skip-forward",
    PrevEdit => "caret-double-left" @ (7, 0),
    NextEdit => "caret-double-right" @ (-7, 0),
    // Timeline tools
    Split => "scissors" @ (7, 0),
    /// Ripple delete: an arrow closing the gap up to a bar.
    RippleDelete => "arrow-line-left" @ (13, 0),
    Trash => "trash" @ (0, 8),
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
    Text => "text-t" @ (0, 10),
    /// Shapes and callouts.
    Shape => "shapes",
    /// Text to speech: a voice.
    Speech => "user-sound" @ (-8, 0),
    Captions => "subtitles" @ (0, -3),
    /// Bleep: a sine tone.
    Bleep => "wave-sine",
    /// Remove silence: waveform with the gap cut out (custom).
    Silence => "custom-silence",
    // Toggles
    Snap => "magnet-straight",
    Guides => "grid-four",
    /// Audio (a speaker).
    Audio => "speaker-simple-high" @ (-5, 0),
    /// Track mute.
    Mute => "speaker-simple-slash" @ (-5, 0),
    /// Track solo.
    Solo => "headphones" @ (0, 8),
    /// Proxies: a small frame standing in for a big one.
    Proxy => "picture-in-picture" @ (-3, 0),
    // General
    Import => "download-simple" @ (0, -9),
    Export => "upload-simple" @ (0, -3),
    Folder => "folder-simple" @ (0, -7),
    Plus => "plus",
    Close => "x",
    ChevronDown => "caret-down" @ (0, -7),
    ChevronUp => "custom-caret-up" @ (0, 7),
    ChevronRight => "caret-right" @ (-7, 0),
    Undo => "arrow-u-up-left" @ (0, 5),
    Redo => "arrow-u-up-right" @ (0, 5),
    Reset => "arrow-counter-clockwise" @ (6, 5),
    Eyedropper => "eyedropper",
    Warning => "warning" @ (0, -8),
    Check => "check" @ (-4, -13),
    Keyboard => "keyboard",
    Video => "film-strip",
    Image => "image",
    /// Fit the timeline: arrows out to two bars (custom).
    Fit => "custom-fit",
    /// The height of the timeline's tracks: arrows up and down to two bars (custom).
    TrackHeight => "custom-track-height",
    // Window controls (the custom title bar, `crate::titlebar`)
    /// Minimise the window: a bar (custom).
    WindowMinimize => "custom-window-minimize",
    /// Maximise the window: a square (custom).
    WindowMaximize => "custom-window-maximize",
    /// Restore a maximised window: two overlapping squares (custom).
    WindowRestore => "custom-window-restore",
}

impl Icon {
    /// The icon's mask at `size_px` physical pixels: [`raster::rasterize_with`]
    /// with its optical-centring [`Icon::offset`].
    pub fn rasterize(self, size_px: u32) -> Option<raster::Mask> {
        raster::rasterize_with(self.svg(), self.offset(), size_px, true)
    }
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

/// Where an icon about `size` points square goes so that its *ink* (see
/// [`raster::Mask::ink_offset`], given per physical size by `ink`) is centred
/// in `rect` to the physical pixel. [`place`] centres the icon's cell, which
/// leaves the ink half a pixel off whenever the room around it is an odd
/// number of pixels (a 21 px close cross in a 60 x 48 px button at 150 %).
/// The nominal size is tried first, then a pixel smaller and larger; when
/// none centres exactly (an odd-width ink in an even-width rect at every
/// size) the nominal one stays. Returns the rect in points and the size in physical px.
pub fn place_centred(rect: Rect, size: f32, ppp: f32, mut ink: impl FnMut(u32) -> Option<[f32; 2]>) -> (Rect, u32) {
    let centre = rect.center().to_vec2() * ppp;
    let nominal = (size * ppp).round().max(1.0) as u32;
    let mut best: Option<(f32, Vec2, u32)> = None;
    for px in [nominal, nominal.saturating_sub(1).max(1), nominal + 1] {
        let Some(o) = ink(px) else { continue };
        let min = centre - Vec2::splat(px as f32 / 2.0) - Vec2::new(o[0], o[1]);
        let err = (min.x - min.x.round()).abs() + (min.y - min.y.round()).abs();
        if best.is_none_or(|b| err < b.0 - 1e-3) {
            best = Some((err, min.round(), px));
        }
        if err < 1e-3 {
            break;
        }
    }
    match best {
        Some((_, min, px)) => (Rect::from_min_size((min / ppp).to_pos2(), Vec2::splat(px as f32 / ppp)), px),
        None => place(rect.center(), size, ppp),
    }
}

/// Draw `icon` about `size` points square with its ink centred in `rect` to
/// the physical pixel ([`place_centred`]): for glyphs alone in a button,
/// where half a pixel shows (the title bar's window buttons).
pub fn paint_centred(painter: &Painter, rect: Rect, size: f32, icon: Icon, color: Color32) {
    if crate::looks::is_pixel() {
        return crate::looks::pixel::icons::paint(painter, rect.center(), size, icon, color);
    }
    let ppp = painter.pixels_per_point();
    let ctx = painter.ctx();
    let (rect, size_px) = place_centred(rect, size, ppp, |px| cache::get(ctx, icon, px, ppp).map(|e| e.ink));
    if !painter.clip_rect().intersects(rect) {
        return;
    }
    if let Some(e) = cache::get(ctx, icon, size_px, ppp) {
        painter.image(e.texture, rect, e.uv, color);
    }
}

/// Draw `icon` centred in `rect`, as large as its shorter side, tinted `color`.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    paint_sized(painter, rect.center(), rect.width().min(rect.height()), icon, color);
}

/// Draw `icon` `size` points square centred on `center`, tinted `color`.
pub fn paint_sized(painter: &Painter, center: Pos2, size: f32, icon: Icon, color: Color32) {
    if crate::looks::is_pixel() {
        return crate::looks::pixel::icons::paint(painter, center, size, icon, color);
    }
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
                    let m = icon.rasterize(px).unwrap_or_else(|| panic!("{icon:?} does not parse"));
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

    /// Grid fitting never makes an icon softer (beyond 2 %, the price of
    /// symmetry on diagonal-only icons), at any UI size and scale; and
    /// icons built from straight strokes come out crisp at 1x (the owner's
    /// 1080p screen): most of their ink is in fully covered pixels.
    #[test]
    fn grid_fitting_sharpens_and_straight_icons_are_crisp_at_1x() {
        for &icon in Icon::ALL {
            for px in [14, 16, 18, 20, 21, 24, 27, 28, 32, 36] {
                let fitted = raster::blur(&coverage(&icon.rasterize(px).unwrap()));
                let plain =
                    raster::blur(&coverage(&raster::rasterize_with(icon.svg(), icon.offset(), px, false).unwrap()));
                // Symmetric diagonal-only icons (PrevEdit, NextEdit) give up a little: the
                // shift is limited to ones that keep them symmetric and the anti-aliasing
                // noise between their halves is averaged out (at most +1.1 % measured).
                assert!(fitted <= plain * 1.02 + 1e-3, "{icon:?} at {px} px: fitted {fitted:.3} > plain {plain:.3}");
            }
        }
        // Measured: 0.05-0.26 with hinting (0.17-1.23 with a whole-icon shift only).
        for icon in [Icon::Plus, Icon::Pause, Icon::Proxy, Icon::Silence, Icon::Shake, Icon::Guides] {
            for px in [14, 16, 18] {
                let b = raster::blur(&coverage(&icon.rasterize(px).unwrap()));
                assert!(b < 0.3, "{icon:?} at {px} px: blur {b:.2}");
            }
        }
    }

    /// The optical centre of `m` relative to its cell centre, in pixels: the
    /// midpoint of the ink's bounding box (pixels at least a quarter covered)
    /// and its centroid. The box alone would call a top-heavy T or a play
    /// triangle centred; the centroid alone would push a tray's arrow off.
    fn optical_offset(m: &raster::Mask) -> (f32, f32) {
        let n = m.size as usize;
        let (mut lo, mut hi) = ([n, n], [0, 0]);
        let (mut sum, mut ink) = ([0.0f32; 2], 0.0f32);
        for y in 0..n {
            for x in 0..n {
                let a = m.alpha[y * n + x] as f32 / 255.0;
                if a >= 0.25 {
                    lo = [lo[0].min(x), lo[1].min(y)];
                    hi = [hi[0].max(x), hi[1].max(y)];
                }
                sum[0] += a * (x as f32 + 0.5);
                sum[1] += a * (y as f32 + 0.5);
                ink += a;
            }
        }
        let c = n as f32 / 2.0;
        let axis = |i: usize| ((lo[i] + hi[i] + 1) as f32 / 2.0 + sum[i] / ink) / 2.0 - c;
        (axis(0), axis(1))
    }

    /// Every icon's optical centre is within a pixel of its cell centre at
    /// every UI size and scale, so icons in one row (tool bar, transport,
    /// track headers, menus) line up. A new or redrawn icon that fails this
    /// needs an `@ (dx, dy)` offset in `icon_set!` (icons README).
    #[test]
    fn every_icon_is_optically_centred() {
        let mut worst = (Icon::Plus, 0, 0.0f32);
        for &icon in Icon::ALL {
            for ppp in [1.0, 1.25, 1.5, 2.0] {
                for size in [14.0f32, 16.0, 18.0] {
                    let px = (size * ppp).round() as u32;
                    let (dx, dy) = optical_offset(&icon.rasterize(px).unwrap());
                    let d = dx.abs().max(dy.abs());
                    if d > worst.2 {
                        worst = (icon, px, d);
                    }
                    assert!(d <= 1.0, "{icon:?} at {px} px: optical centre off by ({dx:+.2}, {dy:+.2}) px");
                }
            }
        }
        eprintln!("worst optical offset: {:?} at {} px, {:.2} px", worst.0, worst.1, worst.2);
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

    /// The sizes and scales icons are drawn at, as physical pixel sizes.
    fn ui_pixel_sizes() -> Vec<u32> {
        let mut v: Vec<u32> = [1.0f32, 1.25, 1.5, 2.0]
            .iter()
            .flat_map(|ppp| [14.0f32, 16.0, 18.0].map(|s| (s * ppp).round() as u32))
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// The T's top bar overhangs its stem by the same number of pixels on
    /// both sides at every UI size and scale. (Stems snapped one by one put a
    /// 1 px stem half a pixel right of the bar's centre at 14-18 px at 1x.)
    #[test]
    fn the_text_icon_bar_overhangs_its_stem_equally() {
        for px in ui_pixel_sizes() {
            let m = Icon::Text.rasterize(px).unwrap();
            let n = m.size as usize;
            let inked = |x: usize, y: usize| m.alpha[y * n + x] >= 128;
            let span = |y: usize| {
                let xs: Vec<usize> = (0..n).filter(|&x| inked(x, y)).collect();
                Some((*xs.first()?, *xs.last()?))
            };
            // The bar: the row with the widest ink; the stem: a row in its lower part.
            let (_, (bar_l, bar_r)) =
                (0..n).filter_map(|y| span(y).map(|s| (y, s))).max_by_key(|&(_, (l, r))| r - l).unwrap();
            let (stem_l, stem_r) = span(n / 2 + n / 8).unwrap();
            let (left, right) = (stem_l - bar_l, bar_r - stem_r);
            assert_eq!(left, right, "Text at {px} px: bar {bar_l}..{bar_r}, stem {stem_l}..{stem_r}");
        }
    }

    /// Largest alpha difference (0-1) between `m` and its mirror image about
    /// the best mirror line (left-right if `vertical`, else top-bottom).
    fn mirror_difference(m: &raster::Mask, vertical: bool) -> f32 {
        let n = m.size as usize;
        let get = |x: usize, y: usize| m.alpha[if vertical { y * n + x } else { x * n + y }] as f32 / 255.0;
        (n as i32 - 8..=n as i32 + 8)
            .map(|k| {
                let mut worst = 0.0f32;
                for y in 0..n {
                    for x in 0..n {
                        let mx = k - 1 - x as i32;
                        let b = if (0..n as i32).contains(&mx) { get(mx as usize, y) } else { 0.0 };
                        worst = worst.max((get(x, y) - b).abs());
                    }
                }
                worst
            })
            .fold(f32::MAX, f32::min)
    }

    /// Icons drawn mirror-symmetric come out mirror-symmetric pixel for pixel
    /// at every UI size and scale: no stroke a pixel longer on one side, no
    /// corner darker than its mirror. The list is every icon whose drawing is
    /// symmetric (checked on a 256 px raster when it was written); a new
    /// symmetric icon belongs in it.
    #[test]
    fn mirror_symmetric_icons_render_symmetric() {
        use Icon::*;
        let left_right = [
            Pause,
            Trash,
            CameraFollow,
            Shake,
            Text,
            Silence,
            Guides,
            Solo,
            Import,
            Export,
            Plus,
            Close,
            ChevronDown,
            ChevronUp,
            Warning,
            Keyboard,
            Video,
            Fit,
            TrackHeight,
            WindowMinimize,
            WindowMaximize,
        ];
        let top_bottom = [
            Play,
            Pause,
            StepBack,
            StepForward,
            PrevEdit,
            NextEdit,
            RippleDelete,
            CameraFollow,
            Shake,
            Silence,
            Guides,
            Audio,
            Plus,
            Close,
            ChevronRight,
            Video,
            Fit,
            TrackHeight,
            WindowMinimize,
            WindowMaximize,
        ];
        for (icons, vertical) in [(&left_right[..], true), (&top_bottom[..], false)] {
            for &icon in icons {
                for px in ui_pixel_sizes() {
                    let d = mirror_difference(&icon.rasterize(px).unwrap(), vertical);
                    let axis = if vertical { "left-right" } else { "top-bottom" };
                    assert!(d <= 2.0 / 255.0, "{icon:?} at {px} px is not {axis} symmetric (differs by {d:.2})");
                }
            }
        }
    }
}
