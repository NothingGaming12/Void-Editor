//! Layout and drawing of one text clip into a premultiplied RGBA bitmap.

use crate::effects;
use cosmic_text::{Align, Attrs, Buffer, Family, Metrics, Shaping, Style, SwashContent, Weight};
use void_core::{DEFAULT_FONT, Rgba, TextAlign, TextClip};

/// Largest bitmap side, in pixels (a runaway size × scale can't eat memory).
const MAX_SIDE: usize = 8192;
/// Line height as a multiple of the font size.
const LINE_HEIGHT: f32 = 1.25;

/// A rasterized text clip.
pub struct Rasterized {
    pub width: u32,
    pub height: u32,
    /// Premultiplied RGBA8, tightly packed.
    pub rgba: Vec<u8>,
    /// Size in canvas pixels (`width / scale`): what the layer occupies in
    /// the project frame, shadow and outline margins included.
    pub size: [f32; 2],
}

/// Draw `clip` for a `canvas`-sized frame, `scale` output pixels per canvas
/// pixel. `None` when there's nothing to draw (blank text).
///
/// The bitmap is symmetric about the text block's centre (margins for the
/// outline, shadow and box are the same on every side), so centring the
/// bitmap on a point centres the words on it.
pub fn rasterize(clip: &TextClip, canvas: [u32; 2], scale: f32) -> Option<Rasterized> {
    if clip.text.trim().is_empty() {
        return None;
    }
    let st = clip.style.clone().clamped();
    let k = scale.clamp(0.05, 16.0);
    let mut guard = crate::engine().lock();
    let eng = &mut *guard;

    // Layout.
    let family = if crate::has_family(&st.family).unwrap_or(true) { st.family.as_str() } else { DEFAULT_FONT };
    let attrs = Attrs::new()
        .family(if crate::has_family(family).unwrap_or(true) { Family::Name(family) } else { Family::SansSerif })
        .weight(if st.bold { Weight::BOLD } else { Weight::NORMAL })
        .style(if st.italic { Style::Italic } else { Style::Normal });
    let size = st.size * k;
    let align = Some(match st.align {
        TextAlign::Left => Align::Left,
        TextAlign::Center => Align::Center,
        TextAlign::Right => Align::Right,
    });
    let mut buf = Buffer::new(&mut eng.fonts, Metrics::new(size, size * LINE_HEIGHT));
    let wrap = (st.max_width * canvas[0] as f32 * k).max(size);
    buf.set_size(Some(wrap), None);
    buf.set_text(&clip.text, &attrs, Shaping::Advanced, align);
    buf.shape_until_scroll(&mut eng.fonts, false);
    let widest = buf.layout_runs().map(|r| r.line_w).fold(0.0f32, f32::max);
    // Lay out again at the block's own width, so alignment is within the
    // block (not within the wrap width) and the bitmap hugs the words.
    let block_w = widest.ceil() + 1.0;
    buf.set_size(Some(block_w), None);
    buf.shape_until_scroll(&mut eng.fonts, false);
    let block_h = buf.layout_runs().map(|r| r.line_top + r.line_height).fold(0.0f32, f32::max);
    if widest <= 0.0 || block_h <= 0.0 {
        return None;
    }

    // Margins: room for the outline, shadow and box around the block.
    let outline = st.outline_width * k;
    let box_on = st.box_color[3] > 0;
    let box_pad = if box_on { st.box_padding * k } else { 0.0 };
    let blur_r = (st.shadow_blur * k / 2.0).round() as usize;
    let shadow_on = st.shadow_distance > 0.0 || st.shadow_blur > 0.0;
    let shadow_reach =
        if shadow_on && st.shadow_color[3] > 0 { outline + st.shadow_distance * k + 3.0 * blur_r as f32 } else { 0.0 };
    // A blurred look (blur-in animation) spreads the whole picture.
    let blur_px = if clip.fx.blur > 0 { (clip.fx.blur as f32 * 0.05 * size).round().max(1.0) as usize } else { 0 };
    let margin = box_pad.max(outline).max(shadow_reach).max(3.0 * blur_px as f32).ceil() as usize + 2;
    let (w, h) = (block_w as usize + 2 * margin, block_h.ceil() as usize + 2 * margin);
    if w > MAX_SIDE || h > MAX_SIDE {
        log::warn!("text bitmap {w}×{h} is too large; not drawn");
        return None;
    }

    // Glyph coverage (and colour glyphs such as emoji).
    let mut fill = vec![0.0f32; w * h];
    // Glyphs in the highlight colour (word highlight) are kept apart so the
    // base colour never fringes their edges.
    let mut lit = clip.fx.highlight.map(|_| vec![0.0f32; w * h]);
    // Byte offset of each line in the text, to place a glyph in the whole string.
    let mut line_at = vec![0usize];
    for (i, b) in clip.text.bytes().enumerate() {
        if b == b'\n' {
            line_at.push(i + 1);
        }
    }
    let mut colour = vec![[0.0f32; 4]; w * h]; // premultiplied
    let mut any_colour = false;
    for run in buf.layout_runs() {
        for glyph in run.glyphs {
            let at = line_at.get(run.line_i).copied().unwrap_or(0) + glyph.start;
            // Typewriter: letters past the reveal point are not drawn at all
            // (the layout stays that of the whole text).
            if clip.fx.reveal.is_some_and(|r| at >= r as usize) {
                continue;
            }
            let highlighted = clip.fx.highlight.is_some_and(|(a, b)| at >= a as usize && at < b as usize);
            let pg = glyph.physical((margin as f32, margin as f32 + run.line_y), 1.0);
            let Some(img) = eng.swash.get_image(&mut eng.fonts, pg.cache_key).as_ref() else { continue };
            let (gx, gy) = (pg.x + img.placement.left, pg.y - img.placement.top);
            let (gw, gh) = (img.placement.width as usize, img.placement.height as usize);
            for row in 0..gh {
                let y = gy + row as i32;
                if y < 0 || y >= h as i32 {
                    continue;
                }
                for col in 0..gw {
                    let x = gx + col as i32;
                    if x < 0 || x >= w as i32 {
                        continue;
                    }
                    let i = y as usize * w + x as usize;
                    match img.content {
                        SwashContent::Mask => {
                            let a = img.data[row * gw + col] as f32 / 255.0;
                            let mask = match (&mut lit, highlighted) {
                                (Some(l), true) => l,
                                _ => &mut fill,
                            };
                            mask[i] = mask[i] + a - mask[i] * a;
                        }
                        SwashContent::Color => {
                            let p = &img.data[(row * gw + col) * 4..][..4];
                            let a = p[3] as f32 / 255.0;
                            let px = [p[0] as f32 / 255.0 * a, p[1] as f32 / 255.0 * a, p[2] as f32 / 255.0 * a, a];
                            for c in 0..4 {
                                colour[i][c] = px[c] + colour[i][c] * (1.0 - a);
                            }
                            any_colour = true;
                        }
                        SwashContent::SubpixelMask => {}
                    }
                }
            }
        }
    }
    // Colour glyphs count as ink for the outline and shadow.
    let mut ink = fill.clone();
    if let Some(l) = &lit {
        for (m, x) in ink.iter_mut().zip(l) {
            *m = (*m).max(*x);
        }
    }
    if any_colour {
        for (m, c) in ink.iter_mut().zip(&colour) {
            *m = (*m).max(c[3]);
        }
    }

    // Compose bottom to top: box, shadow, outline, fill.
    let mut out = vec![[0.0f32; 4]; w * h];
    if box_on {
        let r = [
            margin as f32 - box_pad,
            margin as f32 - box_pad,
            (margin + block_w as usize) as f32 + box_pad,
            margin as f32 + block_h.ceil() + box_pad,
        ];
        over_mask(&mut out, &effects::rounded_rect(w, h, r, st.box_radius * k), st.box_color);
    }
    let stroke = (outline > 0.0 && st.outline_color[3] > 0).then(|| effects::outline(&ink, w, h, outline));
    if shadow_reach > 0.0 {
        let mut s = match &stroke {
            Some(o) => o.iter().zip(&ink).map(|(&a, &b)| a.max(b)).collect(),
            None => ink.clone(),
        };
        let d = st.shadow_distance * k * std::f32::consts::FRAC_1_SQRT_2;
        let mut shifted = shift(&s, w, h, d.round() as i32, d.round() as i32);
        s.clear();
        effects::blur(&mut shifted, w, h, blur_r);
        over_mask(&mut out, &shifted, st.shadow_color);
    }
    if let Some(o) = &stroke {
        over_mask(&mut out, o, st.outline_color);
    }
    over_mask(&mut out, &fill, st.color);
    if let Some(l) = &lit {
        over_mask(&mut out, l, st.highlight_color);
    }
    if any_colour {
        for (o, c) in out.iter_mut().zip(&colour) {
            for ch in 0..4 {
                o[ch] = c[ch] + o[ch] * (1.0 - c[3]);
            }
        }
    }

    if blur_px > 0 {
        // Premultiplied channels blur independently and stay premultiplied.
        for c in 0..4 {
            let mut plane: Vec<f32> = out.iter().map(|p| p[c]).collect();
            effects::blur(&mut plane, w, h, blur_px);
            for (p, v) in out.iter_mut().zip(plane) {
                p[c] = v;
            }
        }
    }
    let rgba: Vec<u8> = out.iter().flat_map(|p| p.map(|c| (c * 255.0 + 0.5).clamp(0.0, 255.0) as u8)).collect();
    Some(Rasterized { width: w as u32, height: h as u32, rgba, size: [w as f32 / k, h as f32 / k] })
}

/// Blend `colour` (straight RGBA) over `dst` (premultiplied) through `mask`.
fn over_mask(dst: &mut [[f32; 4]], mask: &[f32], colour: Rgba) {
    let [r, g, b, a] = colour.map(|c| c as f32 / 255.0);
    for (d, &m) in dst.iter_mut().zip(mask) {
        let sa = a * m;
        if sa <= 0.0 {
            continue;
        }
        let src = [r * sa, g * sa, b * sa, sa];
        for c in 0..4 {
            d[c] = src[c] + d[c] * (1.0 - sa);
        }
    }
}

/// `mask` moved by (`dx`, `dy`) pixels, edges filled with 0.
fn shift(mask: &[f32], w: usize, h: usize, dx: i32, dy: i32) -> Vec<f32> {
    let mut out = vec![0.0; mask.len()];
    for y in 0..h as i32 {
        let sy = y - dy;
        if sy < 0 || sy >= h as i32 {
            continue;
        }
        for x in 0..w as i32 {
            let sx = x - dx;
            if sx >= 0 && sx < w as i32 {
                out[y as usize * w + x as usize] = mask[sy as usize * w + sx as usize];
            }
        }
    }
    out
}
