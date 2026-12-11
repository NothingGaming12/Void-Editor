//! The text rasterizer: sizes, margins, style layers and invariants.
//! Uses whatever fonts the machine has (the default family falls back to a
//! generic sans), so assertions are about geometry and colour, not glyph shapes.

use void_core::{TextAlign, TextClip};
use void_text::{Rasterized, rasterize};

const CANVAS: [u32; 2] = [1920, 1080];

fn px(r: &Rasterized, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * r.width + x) * 4) as usize;
    r.rgba[i..i + 4].try_into().unwrap()
}

fn plain(text: &str) -> TextClip {
    let mut c = TextClip::new(text);
    c.style.outline_width = 0.0;
    c.style.shadow_distance = 0.0;
    c.style.shadow_blur = 0.0;
    c.style.color = [255, 0, 0, 255];
    c
}

/// `[x0, y0, x1, y1]` of the non-transparent pixels.
fn ink_bounds(r: &Rasterized) -> [u32; 4] {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..r.height {
        for x in 0..r.width {
            if px(r, x, y)[3] > 0 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
    }
    [x0, y0, x1, y1]
}

#[test]
fn blank_text_draws_nothing() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    assert!(rasterize(&plain(""), CANVAS, 1.0).is_none());
    assert!(rasterize(&plain("  \n "), CANVAS, 1.0).is_none());
}

#[test]
fn bitmap_is_premultiplied_and_fill_is_the_chosen_colour() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let r = rasterize(&plain("HHH"), CANVAS, 1.0).unwrap();
    assert_eq!(r.rgba.len(), (r.width * r.height * 4) as usize);
    assert!(r.rgba.chunks(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
    assert!(r.rgba.chunks(4).any(|p| p == [255, 0, 0, 255]), "a solid red pixel inside a letter");
    assert!(r.rgba.chunks(4).all(|p| p[1] == 0 && p[2] == 0), "nothing but red");
    assert_eq!(r.size, [r.width as f32, r.height as f32], "scale 1: canvas pixels");
}

#[test]
fn margins_are_symmetric_so_the_bitmap_centres_the_text() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let mut c = plain("HHHH");
    c.style.outline_width = 10.0;
    c.style.outline_color = [0, 0, 255, 255];
    let outlined = rasterize(&c, CANVAS, 1.0).unwrap();
    let [x0, y0, x1, y1] = ink_bounds(&outlined);
    assert!(x0.abs_diff(outlined.width - 1 - x1) <= 2, "centred horizontally");
    // Vertically the bitmap is centred on the line box, not on the ink, so
    // where the capitals sit depends on the font's ascent and descent: 20/22
    // px for JetBrains Mono, 26/18 for Segoe UI (the fallback on a Windows
    // machine without it, such as the CI runner). Check it with the default
    // font only.
    if void_text::has_family(void_core::DEFAULT_FONT) == Some(true) {
        assert!(y0.abs_diff(outlined.height - 1 - y1) <= 2, "centred vertically");
    }
    // An offset shadow gets more room but must not unbalance the bitmap: the
    // words stay at the same place relative to the centre.
    c.style.shadow_distance = 20.0;
    c.style.shadow_blur = 8.0;
    c.style.shadow_color = [0, 0, 0, 255];
    let shadowed = rasterize(&c, CANVAS, 1.0).unwrap();
    assert!(shadowed.width > outlined.width && shadowed.height > outlined.height);
    let red = |r: &Rasterized| {
        let (mut x0, mut x1) = (u32::MAX, 0);
        for y in 0..r.height {
            for x in 0..r.width {
                if px(r, x, y) == [255, 0, 0, 255] {
                    (x0, x1) = (x0.min(x), x1.max(x));
                }
            }
        }
        (x0 as f32 + x1 as f32) / 2.0 - r.width as f32 / 2.0
    };
    assert!((red(&shadowed) - red(&outlined)).abs() < 1.5, "{} vs {}", red(&shadowed), red(&outlined));
}

#[test]
fn outline_surrounds_the_letters_in_its_colour() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let mut c = plain("I");
    c.style.size = 200.0;
    c.style.outline_width = 12.0;
    c.style.outline_color = [0, 0, 255, 255];
    let with = rasterize(&c, CANVAS, 1.0).unwrap();
    c.style.outline_width = 0.0;
    let without = rasterize(&c, CANVAS, 1.0).unwrap();
    let (wb, nb) = (ink_bounds(&with), ink_bounds(&without));
    let (letter, outlined) = (nb[2] - nb[0], wb[2] - wb[0]);
    assert!((outlined as i32 - letter as i32 - 24).abs() <= 3, "outline adds 12 px each side: {outlined} vs {letter}");
    let y = (wb[1] + wb[3]) / 2;
    let first = (0..with.width).find(|&x| px(&with, x, y)[3] == 255).unwrap();
    assert_eq!(px(&with, first, y), [0, 0, 255, 255], "the ring is blue");
    assert!(with.rgba.chunks(4).any(|p| p == [255, 0, 0, 255]), "the fill is red");
}

#[test]
fn box_fills_behind_the_text_with_padding() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let mut c = plain("Hi");
    c.style.box_color = [0, 255, 0, 255];
    c.style.box_padding = 30.0;
    c.style.box_radius = 0.0;
    let r = rasterize(&c, CANVAS, 1.0).unwrap();
    let b = ink_bounds(&r);
    assert_eq!(px(&r, b[0] + 1, b[1] + 1), [0, 255, 0, 255], "box corner");
    assert!(b[0] <= 3 && b[1] <= 3 && r.width - 1 - b[2] <= 3, "box reaches the bitmap edge: {b:?}");
    let bare = rasterize(&plain("Hi"), CANVAS, 1.0).unwrap();
    assert!(r.width as i32 - bare.width as i32 >= 50, "padding adds about 2 × 30 px");
}

#[test]
fn transparent_box_is_off() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let mut c = plain("Hi");
    c.style.box_color = [255, 255, 255, 0];
    c.style.box_padding = 50.0;
    let (a, b) = (rasterize(&c, CANVAS, 1.0).unwrap(), rasterize(&plain("Hi"), CANVAS, 1.0).unwrap());
    assert_eq!((a.width, a.height), (b.width, b.height));
}

#[test]
fn scale_multiplies_pixels_but_not_canvas_size() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let c = plain("Scaling");
    let (one, two) = (rasterize(&c, CANVAS, 1.0).unwrap(), rasterize(&c, CANVAS, 2.0).unwrap());
    assert!((two.width as f32 / one.width as f32 - 2.0).abs() < 0.1, "{} vs {}", two.width, one.width);
    assert!((two.size[0] - one.size[0]).abs() < 6.0, "same canvas size: {:?} {:?}", two.size, one.size);
}

#[test]
fn long_text_wraps_at_max_width() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let mut c = plain(&"word ".repeat(60));
    c.style.max_width = 0.5;
    let r = rasterize(&c, CANVAS, 1.0).unwrap();
    assert!(r.width <= 960 + 10, "wrapped to half the frame: {}", r.width);
    assert!(r.height > 3 * 72, "several lines: {}", r.height);
}

#[test]
fn alignment_moves_short_lines_within_the_block() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let mut c = plain("WWWWWWWW\nW");
    let mut second_line_left_edge = |align| {
        c.style.align = align;
        let r = rasterize(&c, CANVAS, 1.0).unwrap();
        let y = r.height * 3 / 4;
        (0..r.width).find(|&x| px(&r, x, y)[3] > 0).unwrap()
    };
    let (l, m, r) = (
        second_line_left_edge(TextAlign::Left),
        second_line_left_edge(TextAlign::Center),
        second_line_left_edge(TextAlign::Right),
    );
    assert!(l < m && m < r, "{l} {m} {r}");
}

#[test]
fn unknown_family_falls_back() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let mut c = plain("Hello");
    c.style.family = "No Such Font 12345".into();
    assert!(rasterize(&c, CANVAS, 1.0).is_some());
}

#[test]
fn same_input_same_pixels() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let c = plain("Deterministic");
    assert_eq!(rasterize(&c, CANVAS, 1.0).unwrap().rgba, rasterize(&c, CANVAS, 1.0).unwrap().rgba);
}

fn skip() -> bool {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return true;
    }
    false
}

fn ink(r: &Rasterized) -> u64 {
    r.rgba.chunks(4).map(|p| p[3] as u64).sum()
}

#[test]
fn typewriter_hides_the_rest_but_keeps_the_layout() {
    if skip() {
        return;
    }
    let full = rasterize(&plain("HHHH HHHH"), CANVAS, 1.0).unwrap();
    let mut c = plain("HHHH HHHH");
    c.fx.reveal = Some(4);
    let part = rasterize(&c, CANVAS, 1.0).unwrap();
    assert_eq!((part.width, part.height), (full.width, full.height), "same size, so nothing jumps");
    assert!(ink(&part) < ink(&full) * 6 / 10 && ink(&part) > 0);
    let b = ink_bounds(&part);
    assert!(b[2] < full.width / 2 + 4, "only the left word: {b:?} of {}", full.width);
    c.fx.reveal = Some(0);
    assert_eq!(ink(&rasterize(&c, CANVAS, 1.0).unwrap()), 0, "nothing yet");
}

#[test]
fn highlighted_words_take_the_highlight_colour_and_the_rest_keeps_its_own() {
    if skip() {
        return;
    }
    let mut c = plain("HHH HHH");
    c.style.highlight_color = [0, 255, 0, 255];
    c.fx.highlight = Some((4, 7));
    let r = rasterize(&c, CANVAS, 1.0).unwrap();
    let (left, right): (Vec<_>, Vec<_>) = (0..r.height)
        .flat_map(|y| (0..r.width).map(move |x| (x, y)))
        .map(|(x, y)| (x, px(&r, x, y)))
        .filter(|(_, p)| p[3] == 255)
        .partition(|(x, _)| *x < r.width / 2);
    assert!(!left.is_empty() && !right.is_empty());
    assert!(left.iter().all(|(_, p)| *p == [255, 0, 0, 255]), "first word stays red");
    assert!(right.iter().all(|(_, p)| *p == [0, 255, 0, 255]), "second word is green");
    // The same text without a highlight is all red and the same shape.
    let plain_r = rasterize(&plain("HHH HHH"), CANVAS, 1.0).unwrap();
    assert_eq!(ink(&plain_r), ink(&r));
}

#[test]
fn a_second_line_is_found_by_its_byte_offset() {
    if skip() {
        return;
    }
    let mut c = plain("HHH\nHHH");
    c.style.highlight_color = [0, 255, 0, 255];
    c.fx.highlight = Some((4, 7));
    let r = rasterize(&c, CANVAS, 1.0).unwrap();
    let green_rows: Vec<u32> =
        (0..r.height).filter(|&y| (0..r.width).any(|x| px(&r, x, y) == [0, 255, 0, 255])).collect();
    let red_rows: Vec<u32> =
        (0..r.height).filter(|&y| (0..r.width).any(|x| px(&r, x, y) == [255, 0, 0, 255])).collect();
    assert!(green_rows.iter().min() > red_rows.iter().min(), "green is the lower line");
    assert!(red_rows.iter().max() < green_rows.iter().max());
    assert!(green_rows.iter().all(|y| *y > r.height / 2 - 6));
}

#[test]
fn blur_softens_and_spreads_inside_a_bigger_bitmap() {
    if skip() {
        return;
    }
    let sharp = rasterize(&plain("HHH"), CANVAS, 1.0).unwrap();
    let mut c = plain("HHH");
    c.fx.blur = 3;
    let soft = rasterize(&c, CANVAS, 1.0).unwrap();
    assert!(soft.width > sharp.width && soft.height > sharp.height, "room for the spread");
    assert!(!soft.rgba.chunks(4).any(|p| p == [255, 0, 0, 255]), "no solid pixel left");
    assert!(soft.rgba.chunks(4).all(|p| p[0] <= p[3]), "still premultiplied");
    // Light is spread, not lost (within rounding).
    let (a, b) = (ink(&sharp) as f64, ink(&soft) as f64);
    assert!((a - b).abs() / a < 0.08, "{a} vs {b}");
    // Symmetric margins: the words stay centred.
    let bounds = ink_bounds(&soft);
    assert!((bounds[0] as i64 - (soft.width - 1 - bounds[2]) as i64).abs() <= 3, "{bounds:?}");
}

/// The Effects ticks are the only switches: an effect that is ticked off
/// draws nothing, whatever its other amounts (a new text keeps a shadow blur
/// of 6 for when the shadow is ticked; it was drawn as a dark halo with the
/// tick off). Preview and export share this rasterizer, so both follow.
#[test]
fn effects_ticked_off_draw_nothing_and_new_text_has_no_shadow_or_box() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let new = TextClip::default();
    let st = &new.style;
    assert!(!st.shadow_on() && !st.box_on(), "a new text starts without shadow and box");
    assert!(st.outline_on(), "and with its outline (ticked in Effects)");
    assert!(st.shadow_blur > 0.0, "the case that drew a halo: blur kept, distance 0");

    let draw = |c: &TextClip| rasterize(c, CANVAS, 1.0).expect("drawn");
    let same = |a: &Rasterized, b: &Rasterized| a.width == b.width && a.height == b.height && a.rgba == b.rgba;
    // Shadow off (distance 0): the blur, colour and alpha change nothing.
    let mut none = new.clone();
    none.style.shadow_blur = 0.0;
    none.style.shadow_color = [0, 0, 0, 0];
    let base = draw(&none);
    let mut c = new.clone();
    c.style.shadow_blur = 40.0;
    c.style.shadow_color = [255, 0, 0, 255];
    assert!(same(&draw(&new), &base) && same(&draw(&c), &base), "shadow ticked off draws nothing");
    // Ticked on, it draws.
    c.style.shadow_distance = 6.0;
    assert!(c.style.shadow_on() && !same(&draw(&c), &base), "shadow ticked on draws");
    // Outline off: width 0, whatever its colour; box off: alpha 0, whatever its padding.
    let mut a = new.clone();
    a.style.outline_width = 0.0;
    let mut b = a.clone();
    b.style.outline_color = [255, 0, 0, 255];
    b.style.box_padding = 80.0;
    b.style.box_radius = 0.0;
    b.style.box_color = [255, 255, 0, 0];
    assert!(!b.style.outline_on() && !b.style.box_on());
    assert!(same(&draw(&a), &draw(&b)), "outline and box ticked off draw nothing");
    // An outline whose colour is transparent reads as off, and draws as off.
    let mut t = new.clone();
    t.style.outline_color[3] = 0;
    assert!(!t.style.outline_on() && same(&draw(&t), &draw(&a)));
}
