//! Regression test for the colour pipeline: render solid YUV frames of known
//! colours on the GPU and check what egui would put on screen.
//!
//! Expected YUV values come from the *forward* RGB→YUV equations here, which are
//! independent of the renderer's YUV→RGB matrix code. Skipped (with a message)
//! when no GPU adapter is available.

use void_core::{ChromaLocation, ColorMatrix, ColorSpace, PixelLayout};
use void_render::{VideoRenderer, YuvImage, displayed_rgb, headless_device};

const W: u32 = 16;
const H: u32 = 16;

/// 8-bit Y'CbCr for gamma-encoded R'G'B' in 0..=255.
fn rgb_to_yuv(rgb: [u8; 3], matrix: ColorMatrix, full: bool) -> [u8; 3] {
    let (kr, kb) = match matrix {
        ColorMatrix::Bt601 => (0.299, 0.114),
        ColorMatrix::Bt709 => (0.2126, 0.0722),
        ColorMatrix::Bt2020 => (0.2627, 0.0593),
    };
    let [r, g, b] = rgb.map(|c| c as f64 / 255.0);
    let y = kr * r + (1.0 - kr - kb) * g + kb * b;
    let cb = (b - y) / (2.0 * (1.0 - kb));
    let cr = (r - y) / (2.0 * (1.0 - kr));
    let (ys, yo, cs) = if full { (255.0, 0.0, 255.0) } else { (219.0, 16.0, 224.0) };
    [y * ys + yo, cb * cs + 128.0, cr * cs + 128.0].map(|v| v.round().clamp(0.0, 255.0) as u8)
}

fn render(device: &wgpu::Device, queue: &wgpu::Queue, yuv: [u8; 3], layout: PixelLayout, color: ColorSpace) -> [u8; 3] {
    let (cw, ch) = ((W / 2) as usize, (H / 2) as usize);
    let y = vec![yuv[0]; (W * H) as usize];
    let (p1, p2) = match layout {
        PixelLayout::Nv12 => ([yuv[1], yuv[2]].repeat(cw * ch), vec![]),
        PixelLayout::Yuv420p => (vec![yuv[1]; cw * ch], vec![yuv[2]; cw * ch]),
        PixelLayout::Rgba => unreachable!("YUV helper"),
    };
    let stride1 = if layout == PixelLayout::Nv12 { cw * 2 } else { cw };
    let img = YuvImage { width: W, height: H, layout, planes: [(&y, W as usize), (&p1, stride1), (&p2, cw)], color };
    let mut r = VideoRenderer::new(device);
    r.draw(device, queue, &img);
    let shown = displayed_rgb(&r.read_output(device, queue).unwrap());
    // Centre pixel (uniform frame, so any pixel works; avoid edges anyway).
    let i = ((H / 2 * W + W / 2) * 3) as usize;
    [shown[i], shown[i + 1], shown[i + 2]]
}

#[test]
fn known_colors_reach_the_screen_unchanged() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let colors: [(&str, [u8; 3]); 10] = [
        ("black", [0, 0, 0]),
        ("white", [255, 255, 255]),
        ("mid grey", [128, 128, 128]),
        ("dark grey", [40, 40, 40]),
        ("75% red", [191, 0, 0]),
        ("75% green", [0, 191, 0]),
        ("75% blue", [0, 0, 191]),
        ("75% yellow", [191, 191, 0]),
        ("mauve accent", [0xc1, 0x86, 0xf9]),
        ("skin", [224, 172, 105]),
    ];
    let mut failures = vec![];
    for matrix in [ColorMatrix::Bt709, ColorMatrix::Bt601] {
        for full in [false, true] {
            for layout in [PixelLayout::Nv12, PixelLayout::Yuv420p] {
                let color = ColorSpace { matrix, full_range: full, chroma: ChromaLocation::Left };
                for (name, rgb) in colors {
                    let yuv = rgb_to_yuv(rgb, matrix, full);
                    let got = render(&device, &queue, yuv, layout, color);
                    // 8-bit YUV quantisation alone can cost up to ~2 levels per channel.
                    let worst = (0..3).map(|c| got[c].abs_diff(rgb[c])).max().unwrap();
                    if worst > 2 {
                        failures.push(format!(
                            "{name} {matrix:?} full={full} {layout:?}: want {rgb:?} got {got:?} (yuv {yuv:?})"
                        ));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "colour mismatches:\n{}", failures.join("\n"));
}

#[test]
fn output_texture_is_not_srgb() {
    // egui-wgpu treats samples as gamma-encoded; an sRGB output texture would be
    // linearised on sample and everything would look too dark.
    assert!(!void_render::OUTPUT_FORMAT.is_srgb());
}

/// Export path: YUV in → renderer (RGB) → `Nv12Converter` → NV12 out must give
/// back the same BT.709 limited-range values (8-bit RGB in between costs ≤ 2).
#[test]
fn nv12_export_round_trip() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let color = ColorSpace { matrix: ColorMatrix::Bt709, full_range: false, chroma: ChromaLocation::Left };
    let mut conv = void_render::Nv12Converter::new(&device);
    let mut out = vec![];
    let mut worst = 0u8;
    for rgb in [[0u8, 0, 0], [255, 255, 255], [128, 128, 128], [191, 0, 0], [0xc1, 0x86, 0xf9], [224, 172, 105]] {
        let yuv = rgb_to_yuv(rgb, ColorMatrix::Bt709, false);
        let (cw, ch) = ((W / 2) as usize, (H / 2) as usize);
        let y = vec![yuv[0]; (W * H) as usize];
        let uv = [yuv[1], yuv[2]].repeat(cw * ch);
        let img = YuvImage {
            width: W,
            height: H,
            layout: PixelLayout::Nv12,
            planes: [(&y, W as usize), (&uv, cw * 2), (&[], 0)],
            color,
        };
        let mut r = VideoRenderer::new(&device);
        r.draw(&device, &queue, &img);
        conv.convert(&device, &queue, r.output_texture().unwrap(), &mut out);
        assert_eq!(out.len(), (W * H * 3 / 2) as usize);
        let centre_y = out[(H / 2 * W + W / 2) as usize];
        let uv_off = (W * H) as usize + (ch / 2 * cw * 2 + cw / 2 * 2);
        let got = [centre_y, out[uv_off], out[uv_off + 1]];
        let err = (0..3).map(|i| got[i].abs_diff(yuv[i])).max().unwrap();
        assert!(err <= 2, "{rgb:?}: yuv {yuv:?} came back as {got:?}");
        worst = worst.max(err);
    }
    eprintln!("nv12 round trip worst error: {worst} levels");
}

/// Images: RGBA (premultiplied alpha) reaches the screen unchanged where opaque,
/// composited over black where transparent, and letterboxed when the image
/// has another aspect ratio.
#[test]
fn rgba_images_reach_the_screen() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let color = ColorSpace::default();
    let mut worst = 0u8;
    for (px, want) in [
        ([0xc1u8, 0x86, 0xf9, 255], [0xc1u8, 0x86, 0xf9]),
        // Premultiplied input (as decoded): half-alpha red over black.
        ([128, 0, 0, 128], [128, 0, 0]),
        ([0, 0, 0, 0], [0, 0, 0]),
    ] {
        let data = px.repeat((W * H) as usize);
        let img = YuvImage {
            width: W,
            height: H,
            layout: PixelLayout::Rgba,
            planes: [(&data, (W * 4) as usize), (&[], 0), (&[], 0)],
            color,
        };
        let mut r = VideoRenderer::new(&device);
        r.draw(&device, &queue, &img);
        let shown = displayed_rgb(&r.read_output(&device, &queue).unwrap());
        let i = ((H / 2 * W + W / 2) * 3) as usize;
        let got = [shown[i], shown[i + 1], shown[i + 2]];
        let err = (0..3).map(|c| got[c].abs_diff(want[c])).max().unwrap();
        assert!(err <= 1, "{px:?}: want {want:?} got {got:?}");
        worst = worst.max(err);
    }
    // A square white image in a wide output: white centre, black bars.
    let side = H;
    let data = [255u8; 4].repeat((side * side) as usize);
    let img = YuvImage {
        width: side,
        height: side,
        layout: PixelLayout::Rgba,
        planes: [(&data, (side * 4) as usize), (&[], 0), (&[], 0)],
        color,
    };
    let mut r = VideoRenderer::new(&device);
    let crop = void_render::source_rect([side, side], [W * 2, H], void_render::FULL_FRAME);
    r.draw_cropped(&device, &queue, &img, W * 2, H, crop);
    let shown = displayed_rgb(&r.read_output(&device, &queue).unwrap());
    let at = |x: u32| shown[((H / 2 * W * 2 + x) * 3) as usize];
    assert_eq!((at(2), at(W), at(W * 2 - 3)), (0, 255, 0), "pillarboxed");
    eprintln!("rgba worst error: {worst} levels");
}

/// Compositor: layers blend bottom to top with premultiplied alpha, each at
/// its transform and opacity; outside a moved/scaled layer the one below shows.
#[test]
fn compositor_blends_layers() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    use void_core::Transform;
    use void_render::{Compositor, FULL_FRAME, Layer, layer_rect};
    let color = ColorSpace { matrix: ColorMatrix::Bt709, full_range: true, chroma: ChromaLocation::Left };
    let (cw, ch) = ((W / 2) as usize, (H / 2) as usize);
    // Bottom: opaque mid grey (full-range YUV 128,128,128).
    let y = vec![128u8; (W * H) as usize];
    let uv = vec![128u8; cw * ch * 2];
    let grey = || YuvImage {
        width: W,
        height: H,
        layout: PixelLayout::Nv12,
        planes: [(&y[..], W as usize), (&uv[..], cw * 2), (&[][..], 0)],
        color,
    };
    // Top: white at 50% alpha (premultiplied 128,128,128,128), half size, right half.
    let white = [128u8, 128, 128, 128].repeat((W * H) as usize);
    let t = Transform { x: 0.25, y: 0.0, scale: 0.5, opacity: 1.0 };
    let canvas = [W, H];
    let layers = [
        Layer {
            slot: 1,
            frame_id: 0,
            image: grey(),
            rect: layer_rect([W, H], canvas, FULL_FRAME, &Transform::IDENTITY),
            opacity: 1.0,
            key: None,
            crop: Default::default(),
            text: false,
            mix: None,
            vignette: None,
            grade: None,
            effects: None,
            glow: None,
            fill: None,
        },
        Layer {
            slot: 2,
            frame_id: 0,
            image: YuvImage {
                width: W,
                height: H,
                layout: PixelLayout::Rgba,
                planes: [(&white, (W * 4) as usize), (&[], 0), (&[], 0)],
                color,
            },
            rect: layer_rect([W, H], canvas, FULL_FRAME, &t),
            opacity: 1.0,
            key: None,
            crop: Default::default(),
            text: false,
            mix: None,
            vignette: None,
            grade: None,
            effects: None,
            glow: None,
            fill: None,
        },
    ];
    let mut comp = Compositor::new();
    comp.draw(&device, &queue, &layers, W, H);
    let px = |data: &[u8], x: u32, y: u32| data[((y * W + x) * 3) as usize];
    let shown = displayed_rgb(&comp.read_output(&device, &queue).unwrap());
    // Grey 128 under half-transparent white: 128 + 128·(1 − 0.5) = 192.
    assert!(px(&shown, W * 3 / 4, H / 2).abs_diff(192) <= 1, "overlay: {}", px(&shown, W * 3 / 4, H / 2));
    assert!(px(&shown, W / 4, H / 2).abs_diff(128) <= 1, "left half shows the base");
    assert!(px(&shown, W * 3 / 4, 2).abs_diff(128) <= 1, "above the half-size overlay: base");
    // A YUV layer at 50% opacity: white over grey = 128 + (255 − 128)·0.5 ≈ 191.
    let wy = vec![255u8; (W * H) as usize];
    let layers = [
        Layer {
            slot: 1,
            frame_id: 0,
            image: grey(),
            rect: FULL_FRAME,
            opacity: 1.0,
            key: None,
            crop: Default::default(),
            text: false,
            mix: None,
            vignette: None,
            grade: None,
            effects: None,
            glow: None,
            fill: None,
        },
        Layer {
            slot: 3,
            frame_id: 0,
            image: YuvImage {
                width: W,
                height: H,
                layout: PixelLayout::Nv12,
                planes: [(&wy, W as usize), (&uv, cw * 2), (&[], 0)],
                color,
            },
            rect: FULL_FRAME,
            opacity: 0.5,
            key: None,
            crop: Default::default(),
            text: false,
            mix: None,
            vignette: None,
            grade: None,
            effects: None,
            glow: None,
            fill: None,
        },
    ];
    comp.draw(&device, &queue, &layers, W, H);
    let shown = displayed_rgb(&comp.read_output(&device, &queue).unwrap());
    assert!(px(&shown, W / 2, H / 2).abs_diff(191) <= 1, "50% opacity: {}", px(&shown, W / 2, H / 2));
    // No layers: black.
    comp.draw(&device, &queue, &[], W, H);
    let shown = displayed_rgb(&comp.read_output(&device, &queue).unwrap());
    assert_eq!(px(&shown, W / 2, H / 2), 0);
}
