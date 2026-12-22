//! Blurred-background fill on a headless GPU (skipped without one).

use void_core::{BlurFill, ChromaLocation, ColorMatrix, ColorSpace, Crop, PixelLayout};
use void_render::{Compositor, FULL_FRAME, Layer, Mix, YuvImage, fill_rect, headless_device, layer_fill, layer_rect};

const N: u32 = 64;
/// A tall canvas: the square picture is fitted in the middle, bars above and below.
const CANVAS: [u32; 2] = [64, 128];

fn color() -> ColorSpace {
    ColorSpace { matrix: ColorMatrix::Bt709, full_range: true, chroma: ChromaLocation::Left }
}

/// A square picture: left half `a`, right half `b`.
fn picture(a: [u8; 3], b: [u8; 3]) -> Vec<u8> {
    (0..N * N).flat_map(|i| if i % N < N / 2 { a } else { b }.into_iter().chain([255])).collect()
}

fn layer<'a>(slot: u64, data: &'a [u8], fill: Option<BlurFill>) -> Layer<'a> {
    let rect = layer_rect([N, N], CANVAS, FULL_FRAME, &Default::default());
    Layer {
        slot,
        frame_id: 0,
        image: YuvImage {
            width: N,
            height: N,
            layout: PixelLayout::Rgba,
            planes: [(data, (N * 4) as usize), (&[], 0), (&[], 0)],
            color: color(),
        },
        rect,
        opacity: 1.0,
        key: None,
        crop: Crop::NONE,
        text: false,
        mix: None,
        vignette: None,
        grade: None,
        effects: None,
        glow: None,
        fill: layer_fill(fill.as_ref(), [N, N], CANVAS, FULL_FRAME, &Crop::NONE),
    }
}

fn px(out: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * CANVAS[0] + x) * 4) as usize;
    [out[i], out[i + 1], out[i + 2]]
}

fn near(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= tol)
}

fn run(layers: &[Layer]) -> Option<Vec<u8>> {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return None;
    };
    let mut comp = Compositor::new();
    comp.compose(&device, &queue, layers, &[], FULL_FRAME, CANVAS, CANVAS[0], CANVAS[1], None);
    comp.read_output(&device, &queue)
}

#[test]
fn the_background_covers_the_frame_and_ignores_the_transform() {
    for (src, canvas, crop) in [
        ([1920u32, 1080], [1080u32, 1920], Crop::NONE),
        ([1080, 1920], [1920, 1080], Crop::NONE),
        ([1920, 1080], [1080, 1920], Crop { left: 0.3, top: 0.0, right: 0.2, bottom: 0.1 }),
        ([100, 100], [100, 100], Crop::NONE),
    ] {
        for zoom in [1.0, 1.7] {
            let fill = BlurFill { zoom, ..Default::default() };
            let r = fill_rect(src, canvas, FULL_FRAME, &crop, &fill);
            // Back to the picture's rectangle in canvas fractions.
            let (w, h) = (1.0 / r[2], 1.0 / r[3]);
            let (x, y) = (-r[0] * w, -r[1] * h);
            // The visible part (cropped) covers the whole canvas.
            let (vx, vy) = (x + crop.left * w, y + crop.top * h);
            let (vw, vh) = (w * (1.0 - crop.left - crop.right), h * (1.0 - crop.top - crop.bottom));
            assert!(vx <= 1e-4 && vy <= 1e-4 && vx + vw >= 1.0 - 1e-4 && vy + vh >= 1.0 - 1e-4, "covers: {r:?}");
            // Centred on the visible part.
            assert!((vx + vw / 2.0 - 0.5).abs() < 1e-4 && (vy + vh / 2.0 - 0.5).abs() < 1e-4);
            // Tight: one dimension fits exactly at zoom 1.
            if zoom == 1.0 {
                assert!((vw - 1.0).abs() < 1e-4 || (vh - 1.0).abs() < 1e-4, "tight: {vw} {vh}");
            }
        }
    }
}

#[test]
fn without_a_fill_nothing_changes() {
    let data = picture([200, 30, 30], [30, 30, 200]);
    let Some(a) = run(&[layer(1, &data, None)]) else { return };
    let b = run(&[Layer { fill: None, ..layer(1, &data, None) }]).unwrap();
    assert_eq!(a, b);
    assert!(near(px(&a, 10, 10), [0, 0, 0], 0), "bars are black: {:?}", px(&a, 10, 10));
    // Black bars stay exactly as before with the option off, and the picture is untouched by a fill.
    let with = run(&[layer(1, &data, Some(BlurFill { strength: 0.3, dim: 0.0, zoom: 1.0 }))]).unwrap();
    for y in 33..95 {
        for x in 0..CANVAS[0] {
            assert_eq!(px(&a, x, y), px(&with, x, y), "the fitted picture is drawn the same at {x},{y}");
        }
    }
}

#[test]
fn the_bars_show_a_blurred_copy_that_dims() {
    let data = picture([220, 20, 20], [20, 20, 220]);
    let fill = BlurFill { strength: 0.2, dim: 0.0, zoom: 1.0 };
    let Some(out) = run(&[layer(1, &data, Some(fill))]) else { return };
    let (l, r) = (px(&out, 6, 10), px(&out, 58, 10));
    assert!(l[0] > 150 && l[2] < 80, "left bar is the red half: {l:?}");
    assert!(r[2] > 150 && r[0] < 80, "right bar is the blue half: {r:?}");
    let (l, r) = (px(&out, 6, 120), px(&out, 58, 120));
    assert!(l[0] > 150 && r[2] > 150, "the lower bar too: {l:?} {r:?}");
    // The middle blends the two halves (a blur, not a copy).
    let m = px(&out, 32, 10);
    assert!(m[0] > 40 && m[2] > 40, "blurred across the seam: {m:?}");

    // Dimming scales the background, never the picture.
    let dim = BlurFill { dim: 0.5, ..fill };
    let dimmed = run(&[layer(1, &data, Some(dim))]).unwrap();
    let d = px(&dimmed, 6, 10);
    assert!(near(d, [l_half(px(&out, 6, 10)[0]), l_half(px(&out, 6, 10)[1]), l_half(px(&out, 6, 10)[2])], 3), "{d:?}");
    assert_eq!(px(&dimmed, 10, 64), px(&out, 10, 64));
    let black = run(&[layer(1, &data, Some(BlurFill { dim: 1.0, ..fill }))]).unwrap();
    assert!(near(px(&black, 6, 10), [0, 0, 0], 1));
}

fn l_half(v: u8) -> u8 {
    (v as f32 * 0.5).round() as u8
}

#[test]
fn a_stronger_blur_spreads_further() {
    let data = picture([255, 255, 255], [0, 0, 0]);
    let at = |strength: f32| {
        let out = run(&[layer(1, &data, Some(BlurFill { strength, dim: 0.0, zoom: 1.0 }))]);
        out.map(|o| px(&o, 40, 10)[0])
    };
    let (Some(weak), Some(strong)) = (at(0.05), at(1.0)) else { return };
    // The seam is at x = 32: a pixel 8 px right of it is nearly black with a
    // small blur and noticeably lit with a large one.
    assert!(strong > weak + 20, "weak {weak}, strong {strong}");
}

#[test]
fn a_fade_and_a_dissolve_take_the_background_with_them() {
    let red = picture([200, 0, 0], [200, 0, 0]);
    let blue = picture([0, 0, 200], [0, 0, 200]);
    let fill = Some(BlurFill { strength: 0.2, dim: 0.0, zoom: 1.0 });
    // Half opacity over black: the bar is half as bright as the picture colour.
    let Some(out) = run(&[Layer { opacity: 0.5, ..layer(1, &red, fill) }]) else { return };
    assert!(near(px(&out, 32, 10), [100, 0, 0], 2), "{:?}", px(&out, 32, 10));
    // A cross dissolve at the middle: the two backgrounds average, and no black shows through.
    let half = Some((7, Mix { weight: 0.5, dim: 1.0, wipe: None, pair: None }));
    let out =
        run(&[Layer { mix: half, ..layer(1, &red, fill) }, Layer { mix: half, ..layer(2, &blue, fill) }]).unwrap();
    assert!(near(px(&out, 32, 10), [100, 0, 100], 3), "bar: {:?}", px(&out, 32, 10));
    assert!(near(px(&out, 32, 64), [100, 0, 100], 3), "picture: {:?}", px(&out, 32, 64));
    // A dip to black dims the background with the picture.
    let dip = Some((7, Mix { weight: 1.0, dim: 0.5, wipe: None, pair: None }));
    let out = run(&[Layer { mix: dip, ..layer(1, &red, fill) }]).unwrap();
    assert!(near(px(&out, 32, 10), [100, 0, 0], 3), "{:?}", px(&out, 32, 10));
}

#[test]
fn the_fill_goes_under_the_layers_above_it() {
    // A second, unfilled layer (a small square) over the first one's bars.
    let red = picture([200, 0, 0], [200, 0, 0]);
    let green = picture([0, 200, 0], [0, 200, 0]);
    let fill = Some(BlurFill { strength: 0.2, dim: 0.0, zoom: 1.0 });
    let mut top = layer(2, &green, None);
    top.rect =
        layer_rect([N, N], CANVAS, FULL_FRAME, &void_core::Transform { x: 0.0, y: -0.35, scale: 0.3, opacity: 1.0 });
    let Some(out) = run(&[layer(1, &red, fill), top]) else { return };
    assert!(near(px(&out, 32, 16), [0, 200, 0], 3), "overlay on top: {:?}", px(&out, 32, 16));
    assert!(near(px(&out, 4, 8), [200, 0, 0], 3), "background around it: {:?}", px(&out, 4, 8));
}

/// Shorts "fit": the bars around the canvas hold a blurred copy of the whole
/// finished picture; without the option they stay black, and a frame with no
/// bars is unchanged.
#[test]
fn fit_bars_are_filled_from_the_finished_picture() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    // A square canvas fitted into a tall output: window = the canvas centred, 2x tall.
    let data = picture([220, 20, 20], [20, 20, 220]);
    let canvas = [N, N];
    let window = [0.0, -0.5, 1.0, 2.0];
    let mut layer = layer(1, &data, None);
    layer.rect = layer_rect([N, N], canvas, window, &Default::default());
    let fill = BlurFill { strength: 0.2, dim: 0.0, zoom: 1.0 };
    let mut comp = Compositor::new();
    comp.compose_framed(&device, &queue, std::slice::from_ref(&layer), &[], window, canvas, 64, 128, None, Some(fill));
    let out = comp.read_output(&device, &queue).unwrap();
    assert!(near(px(&out, 6, 10), [220, 20, 20], 40) && px(&out, 6, 10)[0] > 150, "{:?}", px(&out, 6, 10));
    assert!(px(&out, 58, 120)[2] > 150, "{:?}", px(&out, 58, 120));
    assert!(near(px(&out, 10, 64), [220, 20, 20], 2), "the picture itself: {:?}", px(&out, 10, 64));
    comp.compose_framed(&device, &queue, std::slice::from_ref(&layer), &[], window, canvas, 64, 128, None, None);
    let plain = comp.read_output(&device, &queue).unwrap();
    assert!(near(px(&plain, 6, 10), [0, 0, 0], 0), "no option: black bars");
    // The picture is the same either way.
    for y in 32..96 {
        for x in 0..64 {
            assert_eq!(px(&out, x, y), px(&plain, x, y));
        }
    }
    // Nothing to fill when the canvas covers the output.
    let mut full = layer;
    full.rect = layer_rect([N, N], canvas, FULL_FRAME, &Default::default());
    comp.compose_framed(
        &device,
        &queue,
        std::slice::from_ref(&full),
        &[],
        FULL_FRAME,
        canvas,
        64,
        64,
        None,
        Some(fill),
    );
    let a = comp.read_output(&device, &queue).unwrap();
    comp.compose_framed(&device, &queue, std::slice::from_ref(&full), &[], FULL_FRAME, canvas, 64, 64, None, None);
    assert_eq!(a, comp.read_output(&device, &queue).unwrap());
}
