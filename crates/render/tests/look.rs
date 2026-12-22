//! Vignette and glow on a headless GPU (skipped without one).

use void_core::{ChromaLocation, ColorMatrix, ColorSpace, Crop, Glow, PixelLayout, Vignette};
use void_render::{Compositor, FULL_FRAME, Layer, YuvImage, crop_bounds, glow_sigma, headless_device, vignette_factor};

const N: u32 = 128;

fn color() -> ColorSpace {
    ColorSpace { matrix: ColorMatrix::Bt709, full_range: true, chroma: ChromaLocation::Left }
}

fn picture(f: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    (0..N * N).flat_map(|i| f(i % N, i / N).into_iter().chain([255])).collect()
}

fn layer(slot: u64, data: &[u8]) -> Layer<'_> {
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

fn luma(out: &[u8], x: u32, y: u32) -> u8 {
    out[((y * N + x) * 4) as usize]
}

#[test]
fn vignette_darkens_towards_the_edges_as_the_formula_says() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let grey = picture(|_, _| [200; 3]);
    let mut comp = Compositor::new();
    let v = Vignette { amount: 1.0, softness: 0.5, ..Default::default() };
    comp.draw(&device, &queue, &[Layer { vignette: Some(v), ..layer(1, &grey) }], N, N);
    let out = comp.read_output(&device, &queue).unwrap();
    assert_eq!(luma(&out, N / 2, N / 2), 200, "the centre is untouched");
    assert!(luma(&out, 0, 0) <= 2, "the corners go black: {}", luma(&out, 0, 0));
    assert!(luma(&out, 0, N / 2) > luma(&out, 0, 0), "edge middles are lighter than corners");
    let mut worst = 0i32;
    for y in (0..N).step_by(3) {
        for x in (0..N).step_by(3) {
            let suv = [(x as f32 + 0.5) / N as f32, (y as f32 + 0.5) / N as f32];
            let want = 200.0 * vignette_factor(&v, suv, crop_bounds(&Crop::NONE));
            worst = worst.max((luma(&out, x, y) as i32 - want.round() as i32).abs());
        }
    }
    assert!(worst <= 1, "GPU vs formula: worst {worst} levels");
    // No vignette and a zero amount render the same picture.
    comp.draw(&device, &queue, &[layer(1, &grey)], N, N);
    let plain = comp.read_output(&device, &queue).unwrap();
    comp.draw(
        &device,
        &queue,
        &[Layer { vignette: Some(Vignette { amount: 0.0, softness: 0.5, ..Default::default() }), ..layer(1, &grey) }],
        N,
        N,
    );
    assert_eq!(comp.read_output(&device, &queue).unwrap(), plain);
}

#[test]
fn vignette_follows_the_crop() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let grey = picture(|_, _| [200; 3]);
    let mut comp = Compositor::new();
    let crop = Crop { left: 0.5, ..Crop::NONE };
    let v = Vignette { amount: 1.0, softness: 0.3, ..Default::default() };
    comp.draw(&device, &queue, &[Layer { vignette: Some(v), crop, ..layer(1, &grey) }], N, N);
    let out = comp.read_output(&device, &queue).unwrap();
    assert_eq!(luma(&out, 3 * N / 4, N / 2), 200, "the centre of what is left is untouched");
    assert!(luma(&out, N / 2 + 1, 1) < 20, "the corner of what is left is dark");
    assert!(luma(&out, N / 4, N / 2) < 2, "the cut half stays black");
}

/// Black with a white square in the middle and a mid-grey band at the left.
fn spot() -> Vec<u8> {
    picture(|x, y| {
        if (56..72).contains(&x) && (56..72).contains(&y) {
            [255; 3]
        } else if x < 16 {
            [110; 3]
        } else {
            [0; 3]
        }
    })
}

#[test]
fn glow_blooms_around_bright_parts_only() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let pic = spot();
    let mut comp = Compositor::new();
    comp.draw(&device, &queue, &[layer(1, &pic)], N, N);
    let plain = comp.read_output(&device, &queue).unwrap();
    let draw = |comp: &mut Compositor, glow: Glow| {
        comp.draw(&device, &queue, &[Layer { glow: Some(glow), ..layer(1, &pic) }], N, N);
        comp.read_output(&device, &queue).unwrap()
    };
    let g = Glow { threshold: 0.6, amount: 1.0, radius: 0.5, ..Default::default() };
    let out = draw(&mut comp, g);
    assert_eq!(luma(&out, 64, 64), 255, "the bright square stays white");
    assert!(luma(&out, 76, 64) > 15, "light spills out of the square: {}", luma(&out, 76, 64));
    assert!(luma(&out, 76, 64) > luma(&out, 90, 64), "and fades with distance");
    assert_eq!(luma(&out, 4, 100), 110, "the grey under the threshold doesn't glow");
    assert_eq!(luma(&out, 120, 4), 0, "far away stays black");
    assert_eq!(out[((64 * N + 76) * 4 + 3) as usize], 255, "the output stays opaque");
    // A wider radius spreads further, more amount adds more light.
    let wide = draw(&mut comp, Glow { radius: 1.0, ..g });
    assert!(luma(&wide, 84, 64) > luma(&out, 84, 64));
    let strong = draw(&mut comp, Glow { amount: 2.0, ..g });
    assert!(luma(&strong, 76, 64) > luma(&out, 76, 64));
    // A threshold under the grey makes it glow too; a zero amount changes nothing.
    let low = draw(&mut comp, Glow { threshold: 0.2, ..g });
    assert!(luma(&low, 20, 100) > luma(&out, 20, 100), "grey now glows past its edge");
    assert_eq!(draw(&mut comp, Glow { amount: 0.0, ..g }), plain);
}

#[test]
fn glow_of_an_overlay_lights_the_layers_below() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let under = picture(|_, _| [40; 3]);
    // White along the overlay's right edge.
    let pic = picture(|x, _| if x >= 112 { [255; 3] } else { [0; 3] });
    let half = [-0.5, -0.5, 2.0, 2.0]; // the overlay at half size, centred: 32..96
    let mut comp = Compositor::new();
    let glow = Glow { threshold: 0.6, amount: 1.0, radius: 0.5, ..Default::default() };
    comp.draw(&device, &queue, &[layer(1, &under), Layer { rect: half, glow: Some(glow), ..layer(2, &pic) }], N, N);
    let out = comp.read_output(&device, &queue).unwrap();
    assert!(luma(&out, 92, 64) == 255, "the white strip is at 88..96");
    assert!(luma(&out, 98, 64) > 45, "the layer below, just outside the overlay, is lit: {}", luma(&out, 98, 64));
    assert_eq!(luma(&out, 4, 4), 40, "the far corner of the layer below is untouched");
}

#[test]
fn glow_radius_follows_the_zoom_window() {
    // Twice the zoom = twice the pixels for the same part of the canvas.
    let full = glow_sigma(0.5, 1080, 1.0);
    let zoomed = glow_sigma(0.5, 1080, 0.5);
    assert!((zoomed / full - 2.0).abs() < 1e-4);
    // The same canvas at a smaller output keeps its size relative to the frame.
    assert!((glow_sigma(0.5, 540, 1.0) / full - 0.5).abs() < 0.01);
}

#[test]
fn shake_moves_the_picture_and_leaves_text_on_top_steady() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    // Left half white, right half black; text on top: a grey square at the centre.
    let pic = picture(|x, _| if x < N / 2 { [255; 3] } else { [0; 3] });
    let text_pic = picture(|_, _| [128; 3]);
    let text_rect = [-3.5, -3.5, 8.0, 8.0]; // an eighth of the frame, centred: 56..72
    let layers = vec![layer(1, &pic), Layer { rect: text_rect, text: true, ..layer(2, &text_pic) }];
    let mut comp = Compositor::new();
    let draw = |comp: &mut Compositor, shake: Option<void_core::ShakeView>| {
        comp.compose(&device, &queue, &layers, &[], FULL_FRAME, [N, N], N, N, shake);
        comp.read_output(&device, &queue).unwrap()
    };
    let still = draw(&mut comp, None);
    // Moved right by a tenth of the height (12.8 px): the edge at 64 goes to ~77.
    let moved = draw(&mut comp, Some(void_core::ShakeView { x: 0.1, y: 0.0, angle: 0.0, scale: 1.0 }));
    assert_eq!(luma(&moved, 74, 20), 255, "white now reaches past the old edge");
    assert_eq!(luma(&still, 74, 20), 0);
    assert_eq!(luma(&moved, 4, 20), 0, "black came in at the left edge (no over-scale)");
    assert_eq!(luma(&moved, 64, 64), 128, "the text on top stays where it was");
    assert_eq!(luma(&moved, 58, 58), luma(&still, 58, 58));
    // With enough over-scale no black edge shows.
    let scale = void_core::cover_scale(0.1, 0.0, 0.0, 1.0);
    let covered = draw(&mut comp, Some(void_core::ShakeView { x: 0.1, y: 0.0, angle: 0.0, scale }));
    assert_eq!(luma(&covered, 1, 20), 255, "the edge is filled by the scaled picture");
    // A rotation turns the vertical edge: above the centre it moves one way, below the other.
    let turned = draw(&mut comp, Some(void_core::ShakeView { x: 0.0, y: 0.0, angle: 0.1, scale: 1.2 }));
    assert_ne!(luma(&turned, 60, 10), luma(&turned, 60, 118));
    // No shake: identical to no shake pass at all.
    assert_eq!(draw(&mut comp, None), still);
}

/// Odd output sizes read back with FFmpeg's NV12 layout: a full Y plane and a
/// chroma plane of `ceil(w/2) x ceil(h/2)` interleaved CbCr pairs (audit bug 11).
#[test]
fn nv12_layout_of_odd_sizes_matches_ffmpegs() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("no GPU adapter; skipped");
        return;
    };
    let mut conv = void_render::Nv12Converter::new(&device);
    for (w, h) in [(1920u32, 1080u32), (101, 55), (17, 9), (2, 2), (3, 3)] {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("odd"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let mut out = vec![];
        conv.convert(&device, &queue, &tex, &mut out);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        assert_eq!(out.len() as u32, w * h + 2 * cw * ch, "{w}x{h}");
    }
}
