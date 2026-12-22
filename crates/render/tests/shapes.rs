//! Shapes and callouts on a headless GPU (skipped without one): fill, outline,
//! anti-aliasing, ellipse, line and arrow, highlight box, opacity, wipe
//! draw, shadow, zoom window, shake and resolution independence.

use void_core::{
    ChromaLocation, ColorMatrix, ColorSpace, Crop, PixelLayout, ShapeDraw, ShapeKind, ShapeShadow, ShapeStyle,
};
use void_render::{Compositor, FULL_FRAME, Layer, YuvImage, headless_device};

const N: u32 = 128;

fn color() -> ColorSpace {
    ColorSpace { matrix: ColorMatrix::Bt709, full_range: true, chroma: ChromaLocation::Left }
}

fn layer(data: &[u8]) -> Layer<'_> {
    Layer {
        slot: 1,
        frame_id: 0,
        image: YuvImage {
            width: N,
            height: N,
            layout: PixelLayout::Rgba,
            planes: [(data, (N * 4) as usize), (&[], 0), (&[], 0)],
            color: color(),
        },
        rect: FULL_FRAME,
        opacity: 1.0,
        key: None,
        crop: Crop::NONE,
        text: false,
        mix: None,
        vignette: None,
        grade: None,
        effects: None,
        glow: None,
        fill: None,
    }
}

fn grey(v: u8) -> Vec<u8> {
    (0..N * N).flat_map(|_| [v, v, v, 255]).collect()
}

/// A shape of `kind` between `a` and `b` with the given look, fully drawn.
fn shape(kind: ShapeKind, a: [f32; 2], b: [f32; 2], style: ShapeStyle) -> ShapeDraw {
    ShapeDraw { kind, a, b, style, opacity: 1.0, reveal: 1.0 }
}

fn style(fill: [u8; 4], outline: [u8; 4], width: f32) -> ShapeStyle {
    ShapeStyle { fill, outline, outline_width: width, radius: 0.25, shadow: None, both_ends: false, dim: 0.5 }
}

struct Frame {
    data: Vec<u8>,
    w: u32,
}

impl Frame {
    fn px(&self, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * self.w + x) * 4) as usize;
        [self.data[i], self.data[i + 1], self.data[i + 2]]
    }
}

/// `shapes` over a flat grey picture, at `size` pixels showing `window` of a 128 px canvas.
fn render(
    bg: u8,
    shapes: &[ShapeDraw],
    window: [f32; 4],
    size: u32,
    shake: Option<void_core::ShakeView>,
) -> Option<Frame> {
    let (device, queue) = headless_device().or_else(|| {
        eprintln!("SKIPPED: no GPU adapter");
        None
    })?;
    let pic = grey(bg);
    let mut comp = Compositor::new();
    comp.compose_all(&device, &queue, &[layer(&pic)], &[], window, [N, N], size, size, shake, None, shapes);
    Some(Frame { data: comp.read_output(&device, &queue)?, w: size })
}

fn plain(bg: u8, shapes: &[ShapeDraw]) -> Option<Frame> {
    render(bg, shapes, FULL_FRAME, N, None)
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const NONE: [u8; 4] = [0, 0, 0, 0];

fn near(a: u8, b: u8, tol: u8) -> bool {
    a.abs_diff(b) <= tol
}

#[test]
fn nothing_is_drawn_without_shapes() {
    let Some((device, queue)) = headless_device() else { return eprintln!("SKIPPED: no GPU adapter") };
    let pic = grey(90);
    let mut comp = Compositor::new();
    comp.compose(&device, &queue, &[layer(&pic)], &[], FULL_FRAME, [N, N], N, N, None);
    let want = comp.read_output(&device, &queue).unwrap();
    comp.compose_all(&device, &queue, &[layer(&pic)], &[], FULL_FRAME, [N, N], N, N, None, None, &[]);
    assert_eq!(comp.read_output(&device, &queue).unwrap(), want, "an empty shape list changes nothing");
    // A fully transparent shape is skipped too.
    let ghost =
        ShapeDraw { opacity: 0.0, ..shape(ShapeKind::Rectangle, [0.2, 0.2], [0.8, 0.8], style(RED, BLUE, 6.0)) };
    comp.compose_all(&device, &queue, &[layer(&pic)], &[], FULL_FRAME, [N, N], N, N, None, None, &[ghost]);
    assert_eq!(comp.read_output(&device, &queue).unwrap(), want);
}

#[test]
fn rectangle_has_a_fill_and_a_centred_outline() {
    let Some(f) = plain(60, &[shape(ShapeKind::Rectangle, [0.25, 0.25], [0.75, 0.75], style(RED, BLUE, 8.0))]) else {
        return;
    };
    assert_eq!(f.px(64, 64), [255, 0, 0], "fill inside");
    assert_eq!(f.px(10, 10), [60, 60, 60], "the picture outside is untouched");
    // The outline is 8 px wide centred on the edge at x = 32: pixels 28..36.
    let blue: Vec<u32> = (0..64).filter(|x| f.px(*x, 64) == [0, 0, 255]).collect();
    assert_eq!((blue.first(), blue.last()), (Some(&28), Some(&35)), "{blue:?}");
    assert_eq!(f.px(27, 64), [60, 60, 60]);
    assert_eq!(f.px(36, 64), [255, 0, 0]);
}

#[test]
fn edges_are_antialiased_at_fractional_positions() {
    // The left edge sits at x = 0.3 * 128 = 38.4: pixel 38 is 60 % covered.
    let Some(f) = plain(0, &[shape(ShapeKind::Rectangle, [0.3, 0.3], [0.7, 0.7], style([255; 4], NONE, 0.0))]) else {
        return;
    };
    assert_eq!(f.px(37, 64)[0], 0);
    assert!(near(f.px(38, 64)[0], 153, 3), "{}", f.px(38, 64)[0]);
    assert_eq!(f.px(39, 64)[0], 255);
    // And the top edge at y = 38.4 the same way.
    assert!(near(f.px(64, 38)[0], 153, 3));
}

#[test]
fn ellipse_leaves_the_corners_of_its_box() {
    let Some(f) = plain(0, &[shape(ShapeKind::Ellipse, [0.25, 0.25], [0.75, 0.75], style(RED, NONE, 0.0))]) else {
        return;
    };
    assert_eq!(f.px(64, 64), [255, 0, 0]);
    assert_eq!(f.px(34, 34), [0, 0, 0], "the corner of the box is empty");
    assert_eq!(f.px(64, 33), [255, 0, 0], "the top of the ellipse");
}

#[test]
fn rounded_rectangle_rounds_its_corners() {
    let rounded = ShapeStyle { radius: 1.0, ..style(RED, NONE, 0.0) };
    let Some(f) = plain(0, &[shape(ShapeKind::RoundedRect, [0.25, 0.25], [0.75, 0.75], rounded)]) else { return };
    assert_eq!(f.px(33, 33), [0, 0, 0], "a full radius is a pill: the corner is empty");
    assert_eq!(f.px(64, 33), [255, 0, 0]);
    let sharp = plain(0, &[shape(ShapeKind::Rectangle, [0.25, 0.25], [0.75, 0.75], rounded)]).unwrap();
    assert_eq!(sharp.px(33, 33), [255, 0, 0], "a plain rectangle ignores the radius");
}

#[test]
fn lines_have_their_thickness_and_arrows_a_head() {
    let st = style(NONE, RED, 8.0);
    let Some(line) = plain(0, &[shape(ShapeKind::Line, [0.1, 0.5], [0.9, 0.5], st)]) else { return };
    let rows: Vec<u32> = (0..N).filter(|y| line.px(64, *y) == [255, 0, 0]).collect();
    assert_eq!((rows.first(), rows.last()), (Some(&60), Some(&67)), "{rows:?}");
    assert_eq!(line.px(64, 52), [0, 0, 0]);
    // The arrow is wider than its shaft near the tip.
    let arrow = plain(0, &[shape(ShapeKind::Arrow, [0.1, 0.5], [0.9, 0.5], st)]).unwrap();
    assert!(arrow.px(95, 56)[0] > 128, "head is wider than the shaft: {:?}", arrow.px(95, 56));
    assert_eq!(line.px(95, 56), [0, 0, 0]);
    assert_eq!(arrow.px(33, 56), [0, 0, 0], "no head at the start");
    let both =
        plain(0, &[shape(ShapeKind::Arrow, [0.1, 0.5], [0.9, 0.5], ShapeStyle { both_ends: true, ..st })]).unwrap();
    assert!(both.px(33, 56)[0] > 128, "a head at the start too: {:?}", both.px(33, 56));
    // The shaft doesn't poke out past the tip.
    assert_eq!(arrow.px(120, 64), [0, 0, 0]);
}

#[test]
fn highlight_dims_everything_outside_the_box() {
    let Some(f) = plain(200, &[shape(ShapeKind::Highlight, [0.3, 0.3], [0.7, 0.7], style(NONE, NONE, 0.0))]) else {
        return;
    };
    assert_eq!(f.px(64, 64), [200; 3], "inside is untouched");
    assert!(near(f.px(5, 5)[0], 100, 1), "outside is half dark: {}", f.px(5, 5)[0]);
    assert!(near(f.px(120, 64)[0], 100, 1));
    // Dim 1 is black, dim 0 nothing.
    let black = plain(
        200,
        &[shape(ShapeKind::Highlight, [0.3, 0.3], [0.7, 0.7], ShapeStyle { dim: 1.0, ..style(NONE, NONE, 0.0) })],
    )
    .unwrap();
    assert_eq!(black.px(5, 5), [0, 0, 0]);
    let none = plain(
        200,
        &[shape(ShapeKind::Highlight, [0.3, 0.3], [0.7, 0.7], ShapeStyle { dim: 0.0, ..style(NONE, NONE, 0.0) })],
    )
    .unwrap();
    assert_eq!(none.px(5, 5), [200; 3]);
    // Rounded corners let the dimming in.
    let round = plain(
        200,
        &[shape(
            ShapeKind::Highlight,
            [0.3, 0.3],
            [0.7, 0.7],
            ShapeStyle { radius: 1.0, dim: 1.0, ..style(NONE, NONE, 0.0) },
        )],
    )
    .unwrap();
    assert_eq!(round.px(40, 40), [0, 0, 0]);
    assert_eq!(round.px(64, 40), [200; 3]);
}

#[test]
fn opacity_scales_the_whole_shape() {
    let half = ShapeDraw {
        opacity: 0.5,
        ..shape(ShapeKind::Rectangle, [0.2, 0.2], [0.8, 0.8], style([255; 4], [255; 4], 4.0))
    };
    let Some(f) = plain(0, &[half]) else { return };
    assert!(near(f.px(64, 64)[0], 128, 2), "{}", f.px(64, 64)[0]);
}

#[test]
fn fill_alpha_blends_over_the_picture() {
    let Some(f) =
        plain(100, &[shape(ShapeKind::Rectangle, [0.2, 0.2], [0.8, 0.8], style([255, 255, 255, 128], NONE, 0.0))])
    else {
        return;
    };
    // 100 + (255 - 100) * 128/255 = 177.8
    assert!(near(f.px(64, 64)[0], 178, 2), "{}", f.px(64, 64)[0]);
}

#[test]
fn wipe_draws_a_line_part_way_and_a_box_outline_round_its_edge() {
    let st = style(NONE, RED, 6.0);
    let half = ShapeDraw { reveal: 0.5, ..shape(ShapeKind::Line, [0.1, 0.5], [0.9, 0.5], st) };
    let Some(f) = plain(0, &[half]) else { return };
    assert_eq!(f.px(40, 64), [255, 0, 0], "the first half is drawn");
    assert_eq!(f.px(90, 64), [0, 0, 0], "the second half is not");
    // A box outlines itself clockwise from the top: at 25 % the top edge is
    // drawn and the bottom is not; at 100 % everything is.
    let mk = |reveal| ShapeDraw { reveal, ..shape(ShapeKind::Rectangle, [0.25, 0.25], [0.75, 0.75], st) };
    let q = plain(0, &[mk(0.25)]).unwrap();
    assert_eq!(q.px(80, 32), [255, 0, 0], "top edge, right of centre");
    assert_eq!(q.px(48, 32), [0, 0, 0], "top edge, left of centre: the sweep hasn't got there");
    assert_eq!(q.px(64, 96), [0, 0, 0], "bottom edge");
    let all = plain(0, &[mk(1.0)]).unwrap();
    assert_eq!((all.px(48, 32), all.px(64, 96)), ([255, 0, 0], [255, 0, 0]));
    let none = plain(0, &[mk(0.0)]).unwrap();
    assert!(none.data.chunks(4).all(|p| p[..3] == [0, 0, 0]), "nothing at 0");
}

#[test]
fn a_shadow_falls_behind_the_outline_and_fill() {
    let shadow = Some(ShapeShadow { dx: 10.0, dy: 10.0, blur: 0.0, color: [0, 0, 0, 255] });
    // Filled: the whole silhouette casts, so the strip right of the box is dark.
    let filled = ShapeStyle { shadow, ..style(RED, NONE, 0.0) };
    let Some(f) = plain(200, &[shape(ShapeKind::Rectangle, [0.25, 0.25], [0.5, 0.5], filled)]) else { return };
    assert_eq!(f.px(40, 40), [255, 0, 0]);
    assert!(f.px(68, 50)[0] < 20, "shadow right of the box: {:?}", f.px(68, 50));
    assert_eq!(f.px(80, 50), [200; 3], "beyond the shadow nothing");
    // Hollow: only the outline casts; the inside stays clear.
    let hollow = ShapeStyle { shadow, ..style(NONE, RED, 6.0) };
    let h = plain(200, &[shape(ShapeKind::Rectangle, [0.25, 0.25], [0.75, 0.75], hollow)]).unwrap();
    assert_eq!(h.px(64, 64), [200; 3], "the inside of a hollow box has no shadow");
    assert!(h.px(106, 70)[0] < 60, "shadow of the right edge: {:?}", h.px(106, 70));
}

#[test]
fn shapes_follow_the_zoom_window_and_scale_with_the_output() {
    // Zoomed into the centre quarter: a box from 0.4 to 0.6 spans 15..113
    // of the 128 px output (edge at 0.15 / 0.5 * 128 = 38.4 ... 0.35 / 0.5).
    let window = [0.25, 0.25, 0.5, 0.5];
    let st = style([255; 4], NONE, 0.0);
    let Some(f) = render(0, &[shape(ShapeKind::Rectangle, [0.4, 0.4], [0.6, 0.6], st)], window, N, None) else {
        return;
    };
    assert_eq!(f.px(37, 64)[0], 0);
    assert!(near(f.px(38, 64)[0], 153, 3), "{}", f.px(38, 64)[0]);
    assert_eq!(f.px(64, 64)[0], 255);
    assert_eq!(f.px(88, 64)[0], 255);
    assert!(near(f.px(89, 64)[0], 153, 3), "right edge at 0.35/0.5*128 = 89.6: {}", f.px(89, 64)[0]);
    assert_eq!(f.px(90, 64)[0], 0);
    // Twice the output size: same picture, edges at twice the pixels, and an
    // outline of 8 canvas px is 16 output px.
    let st = style(RED, BLUE, 8.0);
    let big =
        render(0, &[shape(ShapeKind::Rectangle, [0.25, 0.25], [0.75, 0.75], st)], FULL_FRAME, 2 * N, None).unwrap();
    let blue = (0..2 * N).filter(|x| big.px(*x, 128) == [0, 0, 255]).count();
    assert!((31..=33).contains(&blue), "both edges are 16 px wide at twice the size: {blue}");
    assert_eq!(big.px(128, 128), [255, 0, 0]);
}

#[test]
fn shapes_stay_steady_under_a_shake() {
    let st = style([255; 4], NONE, 0.0);
    let s = shape(ShapeKind::Rectangle, [0.4, 0.4], [0.6, 0.6], st);
    let still = render(0, &[s], FULL_FRAME, N, None);
    let Some(still) = still else { return };
    let shaken =
        render(0, &[s], FULL_FRAME, N, Some(void_core::ShakeView { x: 0.1, y: 0.05, angle: 0.0, scale: 1.2 })).unwrap();
    assert_eq!(still.data, shaken.data, "the shake moves the picture, not the shapes (a flat picture shows no change)");
    // And the picture does move: a half-white picture shifts under the same shake.
    let (device, queue) = headless_device().unwrap();
    let pic: Vec<u8> =
        (0..N * N).flat_map(|i| if i % N < N / 2 { [255, 255, 255, 255] } else { [0, 0, 0, 255] }).collect();
    let mut comp = Compositor::new();
    let view = Some(void_core::ShakeView { x: 0.1, y: 0.0, angle: 0.0, scale: 1.0 });
    comp.compose_all(&device, &queue, &[layer(&pic)], &[], FULL_FRAME, [N, N], N, N, view, None, &[s]);
    let out = Frame { data: comp.read_output(&device, &queue).unwrap(), w: N };
    assert_eq!(out.px(74, 20)[0], 255, "the picture shook");
    assert_eq!(out.px(64, 64)[0], 255, "the shape is where it was");
    assert_eq!(out.px(52, 52)[0], 255 * ((52 >= 51) as u8), "its edge at 51.2 is not shifted");
}

#[test]
fn shapes_draw_in_track_order_and_under_the_text_on_top() {
    let a = shape(ShapeKind::Rectangle, [0.2, 0.2], [0.6, 0.6], style(RED, NONE, 0.0));
    let b = shape(ShapeKind::Rectangle, [0.4, 0.4], [0.8, 0.8], style([0, 255, 0, 255], NONE, 0.0));
    let Some(f) = plain(0, &[a, b]) else { return };
    assert_eq!(f.px(60, 60), [0, 255, 0], "the later shape is on top");
    assert_eq!(f.px(30, 30), [255, 0, 0]);
    // Text above all footage is composited after the shapes.
    let (device, queue) = headless_device().unwrap();
    let pic = grey(0);
    let text = grey(128);
    let text_layer = Layer { slot: 2, rect: [-3.5, -3.5, 8.0, 8.0], text: true, ..layer(&text) };
    let mut comp = Compositor::new();
    comp.compose_all(&device, &queue, &[layer(&pic), text_layer], &[], FULL_FRAME, [N, N], N, N, None, None, &[a]);
    let out = Frame { data: comp.read_output(&device, &queue).unwrap(), w: N };
    assert_eq!(out.px(64, 64)[0], 128, "text covers the shape");
    assert_eq!(out.px(30, 30), [255, 0, 0]);
}
