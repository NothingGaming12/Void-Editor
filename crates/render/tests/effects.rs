//! Chroma key and blur regions on a headless GPU (skipped without one).

use void_core::{ChromaKey, ChromaLocation, ColorMatrix, ColorSpace, PixelLayout};
use void_render::{BlurPass, Compositor, FULL_FRAME, Layer, YuvImage, headless_device};

const N: u32 = 64;

fn color() -> ColorSpace {
    ColorSpace { matrix: ColorMatrix::Bt709, full_range: true, chroma: ChromaLocation::Left }
}

/// An opaque RGBA picture of `N`×`N` pixels from a per-pixel function.
fn picture(f: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    (0..N * N).flat_map(|i| f(i % N, i / N).into_iter().chain([255])).collect()
}

fn layer(slot: u64, data: &[u8], key: Option<ChromaKey>) -> Layer<'_> {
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
        rect: FULL_FRAME,
        opacity: 1.0,
        key,
        crop: Default::default(),
        text: false,
        mix: None,
        vignette: None,
        grade: None,
        effects: None,
        glow: None,
        fill: None,
    }
}

fn px(out: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * N + x) * 4) as usize;
    [out[i], out[i + 1], out[i + 2]]
}

fn near(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= tol)
}

#[test]
fn chroma_key_removes_the_key_colour_and_keeps_the_rest() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let under = picture(|_, _| [40, 40, 200]);
    // Left half: green screen with a bit of noise; right half: a red subject.
    let top =
        picture(
            |x, y| if x < N / 2 { [(x + y) as u8 % 6, 177 - (x % 4) as u8, 64 + (y % 5) as u8] } else { [200, 30, 30] },
        );
    let key = ChromaKey { tolerance: 0.3, softness: 0.1, spill: 0.5, ..Default::default() };
    let mut comp = Compositor::new();
    comp.draw(&device, &queue, &[layer(1, &under, None), layer(2, &top, Some(key))], N, N);
    let out = comp.read_output(&device, &queue).unwrap();
    assert!(near(px(&out, 8, 8), [40, 40, 200], 2), "the key colour shows what is below: {:?}", px(&out, 8, 8));
    assert!(near(px(&out, 20, 40), [40, 40, 200], 2), "noise around the key colour is still keyed");
    assert!(near(px(&out, 50, 30), [200, 30, 30], 2), "the subject stays: {:?}", px(&out, 50, 30));
    // Unkeyed: nothing is removed.
    comp.draw(&device, &queue, &[layer(1, &under, None), layer(2, &top, None)], N, N);
    let out = comp.read_output(&device, &queue).unwrap();
    assert!(near(px(&out, 8, 8), [2, 177, 66], 8), "{:?}", px(&out, 8, 8));
}

#[test]
fn chroma_key_tolerance_softness_and_spill() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let under = picture(|_, _| [0, 0, 0]);
    // A greenish-yellow subject: not the key colour, but with a green cast.
    let subject = picture(|_, _| [200, 220, 80]);
    let mut comp = Compositor::new();
    let run = |comp: &mut Compositor, key: ChromaKey| {
        comp.draw(&device, &queue, &[layer(1, &under, None), layer(2, &subject, Some(key))], N, N);
        px(&comp.read_output(&device, &queue).unwrap(), 10, 10)
    };
    // A tight tolerance keeps it; a huge one removes everything.
    let tight = ChromaKey { tolerance: 0.1, softness: 0.0, spill: 0.0, ..Default::default() };
    assert!(near(run(&mut comp, tight), [200, 220, 80], 2));
    let huge = ChromaKey { tolerance: 1.0, softness: 0.0, spill: 0.0, ..Default::default() };
    assert!(near(run(&mut comp, huge), [0, 0, 0], 1), "everything keyed away shows the black below");
    // Spill pulls the green cast down towards the mean of red and blue.
    let spill = ChromaKey { tolerance: 0.1, softness: 0.0, spill: 1.0, ..Default::default() };
    let despilled = run(&mut comp, spill);
    assert!(despilled[1] < 200 && despilled[1] >= 138, "green limited to (200 + 80) / 2 = 140: {despilled:?}");
    assert!(near([despilled[0], despilled[2], 0], [200, 80, 0], 2), "red and blue untouched");
    // Softness gives a partial result between kept and keyed.
    let near_key = picture(|_, _| [30, 170, 70]);
    comp.draw(
        &device,
        &queue,
        &[
            layer(1, &under, None),
            layer(2, &near_key, Some(ChromaKey { tolerance: 0.0, softness: 0.4, spill: 0.0, ..Default::default() })),
        ],
        N,
        N,
    );
    let soft = px(&comp.read_output(&device, &queue).unwrap(), 10, 10);
    assert!(soft[1] > 0 && soft[1] < 170, "partially transparent: {soft:?}");
}

/// Left half white, right half black: a hard vertical edge at x = 32.
fn edge() -> Vec<u8> {
    picture(|x, _| if x < N / 2 { [255; 3] } else { [0; 3] })
}

fn rect_pass(rect: [f32; 4], strength: f32) -> BlurPass {
    BlurPass { rect, ellipse: false, mosaic: false, black: false, strength, text: false }
}

#[test]
fn gaussian_blur_softens_only_inside_the_region() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let data = edge();
    let mut comp = Compositor::new();
    comp.draw(&device, &queue, &[layer(1, &data, None)], N, N);
    // The region covers the edge from x = 16 to 48 and y = 16 to 48.
    comp.apply_blurs(&device, &queue, FULL_FRAME, [N, N], &[rect_pass([0.25, 0.25, 0.5, 0.5], 1.0)]);
    let out = comp.read_output(&device, &queue).unwrap();
    let mid = px(&out, 32, 32)[0];
    assert!((100..160).contains(&mid), "the edge is half way: {mid}");
    let (a, b) = (px(&out, 28, 32)[0], px(&out, 36, 32)[0]);
    assert!(a < 255 && a > b && b > 0, "a smooth ramp: {a} {b}");
    assert_eq!(px(&out, 4, 32), [255; 3], "outside the region: untouched");
    assert_eq!(px(&out, 60, 32), [0; 3]);
    assert_eq!(px(&out, 20, 10), [255; 3], "above the region: untouched");
    // A stronger blur spreads wider than a weaker one.
    comp.draw(&device, &queue, &[layer(1, &data, None)], N, N);
    comp.apply_blurs(&device, &queue, FULL_FRAME, [N, N], &[rect_pass([0.25, 0.25, 0.5, 0.5], 0.0)]);
    let weak = comp.read_output(&device, &queue).unwrap();
    assert!(px(&weak, 28, 32)[0] > px(&out, 28, 32)[0], "weak keeps the edge sharper");
}

#[test]
fn ellipse_leaves_the_corners_alone() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let data = edge();
    let mut comp = Compositor::new();
    comp.draw(&device, &queue, &[layer(1, &data, None)], N, N);
    let pass =
        BlurPass { rect: [0.1, 0.1, 0.8, 0.8], ellipse: true, mosaic: false, black: false, strength: 1.0, text: false };
    comp.apply_blurs(&device, &queue, FULL_FRAME, [N, N], &[pass]);
    let out = comp.read_output(&device, &queue).unwrap();
    assert_ne!(px(&out, 32, 32)[0], 255, "centre is blurred");
    assert!((100..160).contains(&px(&out, 32, 32)[0]));
    // Near the box's corner (outside the ellipse) the edge is still hard.
    assert_eq!(px(&out, 12, 10), [255; 3]);
    assert_eq!(px(&out, 52, 10), [0; 3]);
}

#[test]
fn mosaic_makes_flat_cells_on_a_canvas_grid() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    // A gradient, so cells are distinguishable.
    let data = picture(|x, _| [(x * 4) as u8, 0, 0]);
    let mut comp = Compositor::new();
    comp.draw(&device, &queue, &[layer(1, &data, None)], N, N);
    let pass =
        BlurPass { rect: [0.0, 0.0, 1.0, 1.0], ellipse: false, mosaic: true, black: false, strength: 1.0, text: false };
    comp.apply_blurs(&device, &queue, FULL_FRAME, [N, N], &[pass]);
    let out = comp.read_output(&device, &queue).unwrap();
    // Strength 1: cells of (0.004 + 0.056) × 64 = 3.84 px. Neighbouring pixels
    // inside a cell match; the gradient across the row only steps.
    let row: Vec<u8> = (0..N).map(|x| px(&out, x, 10)[0]).collect();
    let distinct = row.windows(2).filter(|w| w[0] != w[1]).count();
    assert!(distinct < 25 && distinct > 8, "stepped, not smooth: {distinct} steps in {row:?}");
    assert_eq!(px(&out, 10, 0), px(&out, 10, 2), "constant down a cell");
}

#[test]
fn blur_follows_the_zoom_window() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    // Zoomed 2× on the lower right quarter: the output shows canvas [0.5, 0.5, 0.5, 0.5].
    // The edge at canvas x = 0.75 (white left of it) lands at output x = 0.5.
    let data = picture(|x, _| if x < 48 { [255; 3] } else { [0; 3] });
    let window = [0.5, 0.5, 0.5, 0.5];
    let mut comp = Compositor::new();
    let rect = void_render::layer_rect([N, N], [N, N], window, &void_core::Transform::IDENTITY);
    let mut l = layer(1, &data, None);
    l.rect = rect;
    comp.draw(&device, &queue, &[l], N, N);
    // The region in canvas fractions covers the edge: x 0.6…0.9, y 0.6…0.9.
    comp.apply_blurs(&device, &queue, window, [N, N], &[rect_pass([0.6, 0.6, 0.3, 0.3], 1.0)]);
    let out = comp.read_output(&device, &queue).unwrap();
    let mid = px(&out, 32, 32)[0];
    assert!((90..170).contains(&mid), "the edge is blurred where the region lands: {mid}");
    assert_eq!(px(&out, 4, 4), [255; 3], "outside the region");
}

#[test]
fn mosaic_cells_on_the_region_border_see_the_whole_cell() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    // The left edge (x = 18.9 px) sits late in a 3.84 px cell whose centre (17.28)
    // is more than a pixel outside the region. A uniform picture: whatever the cells read, they must read the picture,
    // not untouched (black) texels beyond the copied area.
    let data = picture(|_, _| [200, 120, 40]);
    let mut comp = Compositor::new();
    comp.draw(&device, &queue, &[layer(1, &data, None)], N, N);
    let pass = BlurPass {
        rect: [0.2953, 0.3, 0.4, 0.4],
        ellipse: false,
        mosaic: true,
        black: false,
        strength: 1.0,
        text: false,
    };
    comp.apply_blurs(&device, &queue, FULL_FRAME, [N, N], &[pass]);
    let out = comp.read_output(&device, &queue).unwrap();
    for y in 0..N {
        for x in 0..N {
            assert!(near(px(&out, x, y), [200, 120, 40], 2), "({x}, {y}) = {:?}", px(&out, x, y));
        }
    }
}

/// A text-like picture: transparent but for an opaque red line at x = 40.
fn red_line() -> Vec<u8> {
    (0..N * N).flat_map(|i| if i % N == 40 { [255, 0, 0, 255] } else { [0; 4] }).collect()
}

#[test]
fn text_on_top_is_drawn_over_the_blur_unless_the_block_blurs_text() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let footage = edge();
    let line = red_line();
    let text = Layer { text: true, ..layer(9, &line, None) };
    let region = [0.25, 0.25, 0.5, 0.5];
    let mut comp = Compositor::new();
    let mut run = |layers: &[Layer], passes: &[BlurPass]| {
        comp.compose(&device, &queue, layers, passes, FULL_FRAME, [N, N], N, N, None);
        comp.read_output(&device, &queue).unwrap()
    };

    // Default: the footage is blurred, the text over it is untouched.
    let out = run(&[layer(1, &footage, None), text], &[rect_pass(region, 1.0)]);
    let mid = px(&out, 32, 32)[0];
    assert!((100..160).contains(&mid), "the footage edge is blurred: {mid}");
    assert_eq!(px(&out, 40, 32), [255, 0, 0], "the line is as sharp as outside the region");
    let beside = px(&out, 42, 32);
    assert!(beside[0] == beside[1] && beside[1] == beside[2], "no red bled into the footage: {beside:?}");
    assert_eq!(px(&out, 40, 4), [255, 0, 0]);

    // "Blur text too": the line is smeared with the footage.
    let both = BlurPass { text: true, ..rect_pass(region, 1.0) };
    let text = Layer { text: true, ..layer(9, &line, None) };
    let out = run(&[layer(1, &footage, None), text], &[both]);
    let (on, beside) = (px(&out, 40, 32), px(&out, 42, 32));
    assert!(on[0] < 200 && beside[0] > beside[1] + 20, "the line is blurred: {on:?} {beside:?}");
    assert_eq!(px(&out, 40, 4), [255, 0, 0], "outside the region it stays");

    // Text under an overlay belongs to the picture the overlay covers: the
    // stacking order is kept and it is blurred with the rest.
    let clear_overlay = vec![0u8; (N * N * 4) as usize];
    let text = Layer { text: true, ..layer(9, &line, None) };
    let out = run(&[layer(1, &footage, None), text, layer(2, &clear_overlay, None)], &[rect_pass(region, 1.0)]);
    assert!(px(&out, 40, 32)[0] < 200, "{:?}", px(&out, 40, 32));

    // Text alone (no footage under it) over black, with and without a block.
    let text = Layer { text: true, ..layer(9, &line, None) };
    let out = run(&[text], &[rect_pass(region, 1.0)]);
    assert_eq!((px(&out, 40, 32), px(&out, 42, 32)), ([255, 0, 0], [0; 3]));
    let out = run(&[], &[]);
    assert_eq!(px(&out, 40, 32), [0; 3], "nothing on screen is black, not the last picture");
}

#[test]
fn overlapping_blocks_all_apply_in_lane_order() {
    use void_core::{BlurBlock, BlurKind, BlurRegion, BlurShape, Time};
    let block = |lane, kind, rect, blur_text| BlurBlock {
        lane,
        kind,
        blur_text,
        strength: 1.0,
        regions: vec![BlurRegion { shape: BlurShape::Rectangle, rect }],
        ..BlurBlock::new(1, Time::ZERO, Time::from_seconds(1.0))
    };
    let top = block(0, BlurKind::Mosaic, [0.0, 0.0, 1.0, 0.5], false);
    let bottom = block(1, BlurKind::Gaussian, [0.0, 0.25, 1.0, 0.5], true);
    let passes = BlurPass::of_blocks([&top, &bottom]);
    assert_eq!(passes.iter().map(|p| (p.mosaic, p.text)).collect::<Vec<_>>(), vec![(true, false), (false, true)]);

    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    // Fine vertical stripes: any blur flattens them.
    let data = picture(|x, _| if x % 2 == 0 { [255; 3] } else { [0; 3] });
    let detail =
        |out: &[u8], y: u32| (8..56).map(|x| px(out, x, y)[0].abs_diff(px(out, x + 1, y)[0]) as u32).sum::<u32>();
    let mut comp = Compositor::new();
    let mut run = |passes: &[BlurPass]| {
        comp.compose(&device, &queue, &[layer(1, &data, None)], passes, FULL_FRAME, [N, N], N, N, None);
        comp.read_output(&device, &queue).unwrap()
    };
    let plain = run(&[]);
    let out = run(&passes);
    assert_eq!(detail(&plain, 8), 48 * 255);
    assert!(detail(&out, 8) < 48 * 40, "only the top block: {}", detail(&out, 8));
    assert!(detail(&out, 24) < 48 * 40, "both blocks: {}", detail(&out, 24));
    assert!(detail(&out, 40) < 48 * 40, "only the bottom block: {}", detail(&out, 40));
    assert_eq!(detail(&out, 60), 48 * 255, "neither");
    // Where they overlap, each block sees the result of the ones above it:
    // the other order gives another picture.
    let swapped = run(&BlurPass::of_blocks([&BlurBlock { blur_text: false, ..bottom.clone() }, &top]));
    let same_order = run(&BlurPass::of_blocks([&top, &BlurBlock { blur_text: false, ..bottom.clone() }]));
    let diff = |a: &[u8], b: &[u8]| a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 2).count();
    assert_eq!(diff(&out, &same_order), 0, "without text, the text switch changes nothing");
    assert!(diff(&same_order, &swapped) > 50, "order matters: {}", diff(&same_order, &swapped));
}

#[test]
fn crop_cuts_edges_without_moving_the_picture() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    use void_core::{Crop, Transform};
    let under = picture(|_, _| [40, 40, 200]);
    // A picture whose pixels say where they are: red = x, green = y.
    let top = picture(|x, y| [(x * 4) as u8, (y * 4) as u8, 0]);
    let mut comp = Compositor::new();
    let run = |comp: &mut Compositor, l: Layer| {
        comp.draw(&device, &queue, &[layer(1, &under, None), l], N, N);
        comp.read_output(&device, &queue).unwrap()
    };
    // Uncropped: identical to a layer without the field set (no edge ramp).
    let plain = run(&mut comp, layer(2, &top, None));
    let none = run(&mut comp, Layer { crop: Crop::NONE, ..layer(2, &top, None) });
    assert_eq!(plain, none);
    // A quarter off the left, an eighth off the bottom, on pixel boundaries:
    // the cut parts show the layer below, the rest is untouched in place.
    let crop = Crop { left: 0.25, bottom: 0.125, ..Crop::NONE };
    let out = run(&mut comp, Layer { crop, ..layer(2, &top, None) });
    for (x, y) in [(0, 0), (15, 30), (40, 60), (63, 56)] {
        assert_eq!(px(&out, x, y), [40, 40, 200], "cut at ({x}, {y})");
    }
    for (x, y) in [(16, 0), (30, 20), (63, 55)] {
        assert_eq!(px(&out, x, y), px(&plain, x, y), "kept at ({x}, {y})");
    }
    // An edge between pixels is blended over one pixel (anti-aliased).
    let half = Crop { left: 0.25 + 0.5 / N as f32, ..Crop::NONE };
    let out = run(&mut comp, Layer { crop: half, ..layer(2, &top, None) });
    let (cut, kept, edge) = (px(&out, 15, 10), px(&out, 17, 10), px(&out, 16, 10));
    assert_eq!(cut, [40, 40, 200]);
    assert_eq!(kept, px(&plain, 17, 10));
    let mid = px(&plain, 16, 10);
    assert!(edge[2].abs_diff(100) <= 3 && edge[0].abs_diff(mid[0] / 2 + 20) <= 3, "half covered: {edge:?}");
    // Moved and scaled, then cropped: the crop follows the source, so the
    // cut picture is the same part of the source, at the placed spot.
    let t = Transform { x: 0.25, y: 0.25, scale: 0.5, opacity: 1.0 };
    let rect = void_render::layer_rect([N, N], [N, N], FULL_FRAME, &t);
    let crop = Crop { left: 0.5, top: 0.25, ..Crop::NONE };
    let out = run(&mut comp, Layer { rect, crop, ..layer(2, &top, None) });
    // Placed at 32..64 on both axes; the left half (32..48) and top quarter (32..40) are cut.
    assert_eq!(px(&out, 40, 50), [40, 40, 200]);
    assert_eq!(px(&out, 50, 36), [40, 40, 200]);
    assert_eq!(px(&out, 20, 20), [40, 40, 200], "outside the placed layer");
    let p = px(&out, 50, 50);
    assert!(p[0].abs_diff(36 * 4) <= 4 && p[1].abs_diff(36 * 4) <= 4, "source pixel (36, 36) lands at (50, 50): {p:?}");
}

fn black_pass(rect: [f32; 4], ellipse: bool) -> BlurPass {
    BlurPass { rect, ellipse, mosaic: false, black: true, strength: 0.3, text: false }
}

#[test]
fn black_box_fills_the_region_with_black_and_leaves_the_rest() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let data = picture(|_, _| [200, 120, 40]);
    let mut comp = Compositor::new();
    comp.draw(&device, &queue, &[layer(1, &data, None)], N, N);
    comp.apply_blurs(&device, &queue, FULL_FRAME, [N, N], &[black_pass([0.25, 0.25, 0.5, 0.5], false)]);
    let out = comp.read_output(&device, &queue).unwrap();
    // Exactly black inside, untouched outside, whole-pixel edges with no seam.
    assert_eq!(px(&out, 32, 32), [0; 3]);
    assert_eq!(px(&out, 16, 16), [0; 3], "first pixel of the region");
    assert_eq!(px(&out, 47, 47), [0; 3], "last pixel of the region");
    assert_eq!(px(&out, 15, 32), [200, 120, 40]);
    assert_eq!(px(&out, 48, 32), [200, 120, 40]);
    assert_eq!(px(&out, 2, 2), [200, 120, 40]);
    assert_eq!(out[((32 * N + 32) * 4 + 3) as usize], 255, "stays opaque");
}

#[test]
fn black_box_edges_are_antialiased_and_ellipses_leave_the_corners() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let data = picture(|_, _| [200, 200, 200]);
    let mut comp = Compositor::new();
    comp.draw(&device, &queue, &[layer(1, &data, None)], N, N);
    // A left edge at x = 16.5 px: pixel 16 is half covered.
    let edge = 16.5 / N as f32;
    comp.apply_blurs(&device, &queue, FULL_FRAME, [N, N], &[black_pass([edge, 0.25, 0.5, 0.5], false)]);
    let out = comp.read_output(&device, &queue).unwrap();
    let half = px(&out, 16, 32)[0];
    assert!((90..110).contains(&half), "half covered pixel is half black: {half}");
    assert_eq!(px(&out, 15, 32)[0], 200);
    assert_eq!(px(&out, 17, 32)[0], 0);

    comp.draw(&device, &queue, &[layer(1, &data, None)], N, N);
    comp.apply_blurs(&device, &queue, FULL_FRAME, [N, N], &[black_pass([0.1, 0.1, 0.8, 0.8], true)]);
    let out = comp.read_output(&device, &queue).unwrap();
    assert_eq!(px(&out, 32, 32), [0; 3]);
    assert_eq!(px(&out, 12, 10), [200; 3], "corner outside the ellipse");
    // The ellipse's left rim is at x = 6.4 px on the middle row: pixel 6 is 60 % covered.
    let rim = px(&out, 6, 32)[0];
    assert!((50..110).contains(&rim), "soft rim: {rim}");
    assert_eq!((px(&out, 5, 32)[0], px(&out, 7, 32)[0]), (200, 0));
}

#[test]
fn black_box_follows_the_zoom_window_and_ignores_strength() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let data = picture(|_, _| [255; 3]);
    let window = [0.5, 0.5, 0.5, 0.5];
    let mut comp = Compositor::new();
    let rect = void_render::layer_rect([N, N], [N, N], window, &void_core::Transform::IDENTITY);
    let mut outs = vec![];
    for strength in [0.0, 1.0] {
        let mut l = layer(1, &data, None);
        l.rect = rect;
        comp.draw(&device, &queue, &[l], N, N);
        let pass = BlurPass { strength, ..black_pass([0.5, 0.5, 0.25, 0.25], false) };
        comp.apply_blurs(&device, &queue, window, [N, N], &[pass]);
        outs.push(comp.read_output(&device, &queue).unwrap());
    }
    // Canvas [0.5, 0.75] of the window [0.5, 1.0] is the output's top left half.
    assert_eq!(px(&outs[0], 16, 16), [0; 3]);
    assert_eq!(px(&outs[0], 40, 40), [255; 3]);
    assert_eq!(outs[0], outs[1], "strength has no effect on a black box");
}

#[test]
fn black_box_hides_the_picture_but_text_on_top_stays_unless_the_block_covers_text() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let data = picture(|_, _| [90, 90, 90]);
    let line = red_line();
    let region = [0.0, 0.0, 1.0, 1.0];
    let mut results = vec![];
    for text in [false, true] {
        let mut comp = Compositor::new();
        let video = layer(1, &data, None);
        let caption = Layer { text: true, ..layer(2, &line, None) };
        comp.compose(
            &device,
            &queue,
            &[video, caption],
            &[BlurPass { text, ..black_pass(region, false) }],
            FULL_FRAME,
            [N, N],
            N,
            N,
            None,
        );
        results.push(comp.read_output(&device, &queue).unwrap());
    }
    assert_eq!(px(&results[0], 2, 2), [0; 3], "the footage is covered");
    assert!(results[0].chunks(4).any(|p| p[0] > 200 && p[1] < 60), "caption stays visible over the box");
    assert!(!results[1].chunks(4).any(|p| p[0] > 200 && p[1] < 60), "blur_text covers the caption too");
}
