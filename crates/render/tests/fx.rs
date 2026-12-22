//! The effect stack on a headless GPU (skipped without one).

use void_core::{
    ChromaLocation, ClipEffect, ColorMatrix, ColorSpace, Crop, EffectChain, EffectOp, Glow, PixelLayout, Vignette,
    effect_spec,
};
use void_render::{Compositor, FULL_FRAME, Layer, YuvImage, headless_device};

const W: u32 = 192;
const H: u32 = 108;

fn picture(f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    (0..W * H).flat_map(|i| f(i % W, i / W)).collect()
}

fn grey(v: u8) -> Vec<u8> {
    picture(|_, _| [v, v, v, 255])
}

fn layer(slot: u64, data: &[u8]) -> Layer<'_> {
    Layer {
        slot,
        frame_id: 0,
        image: YuvImage {
            width: W,
            height: H,
            layout: PixelLayout::Rgba,
            planes: [(data, (W * 4) as usize), (&[], 0), (&[], 0)],
            color: ColorSpace { matrix: ColorMatrix::Bt709, full_range: true, chroma: ChromaLocation::Left },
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

fn chain(ops: &[EffectOp]) -> Option<EffectChain> {
    let mut c = EffectChain::default();
    ops.iter().for_each(|o| c.push(*o));
    Some(c)
}

/// The chain of one effect with some parameters set, at `frame`.
fn effect(id: &str, set: &[(&str, f32)], frame: i64) -> Option<EffectChain> {
    let mut e = ClipEffect::new(effect_spec(id).unwrap());
    set.iter().for_each(|(k, v)| e.set(k, *v));
    chain(&[e.op(frame).unwrap()])
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    comp: Compositor,
}

impl Gpu {
    fn new() -> Option<Self> {
        let Some((device, queue)) = headless_device() else {
            eprintln!("SKIPPED: no GPU adapter");
            return None;
        };
        Some(Self { device, queue, comp: Compositor::new() })
    }

    fn draw(&mut self, layers: &[Layer], w: u32, h: u32) -> Vec<u8> {
        self.comp.draw(&self.device, &self.queue, layers, w, h);
        self.comp.read_output(&self.device, &self.queue).unwrap()
    }
}

fn px(out: &[u8], x: u32, y: u32) -> [i32; 3] {
    let i = ((y * W + x) * 4) as usize;
    [out[i] as i32, out[i + 1] as i32, out[i + 2] as i32]
}

#[test]
fn a_blur_softens_a_step_and_leaves_flat_colour_exact() {
    let Some(mut gpu) = Gpu::new() else { return };
    let flat = picture(|_, _| [201, 77, 13, 255]);
    for strength in [0.02, 0.3, 1.0] {
        let out = gpu.draw(&[Layer { effects: effect("blur", &[("strength", strength)], 0), ..layer(1, &flat) }], W, H);
        let off = out.chunks(4).find(|p| p[..3] != [201, 77, 13]);
        assert_eq!(off, None, "strength {strength}: {}", out.chunks(4).filter(|p| p[..3] != [201, 77, 13]).count());
    }
    let step = picture(|x, _| if x < W / 2 { [0, 0, 0, 255] } else { [240, 240, 240, 255] });
    // A Gaussian step: 50 % at the edge, 84 % one sigma away.
    for sigma_px in [2.0f32, 6.0, 20.0] {
        let op = EffectOp::Blur { sigma: sigma_px / H as f32, keep_edges: true };
        let out = gpu.draw(&[Layer { effects: chain(&[op]), ..layer(1, &step) }], W, H);
        let mid = (px(&out, W / 2 - 1, 50)[0] + px(&out, W / 2, 50)[0]) / 2;
        assert!((mid - 120).abs() <= 3, "sigma {sigma_px}: {mid}");
        let at = px(&out, W / 2 + sigma_px as u32, 50)[0];
        assert!((at - 204).abs() <= 12, "sigma {sigma_px}: {at}");
        let row: Vec<i32> = (0..W).map(|x| px(&out, x, 50)[0]).collect();
        assert!(row.windows(2).all(|w| w[1] >= w[0] - 1), "smooth, no ringing");
    }
}

#[test]
fn keep_edges_keeps_the_outline_and_off_lets_it_bleed() {
    let Some(mut gpu) = Gpu::new() else { return };
    // White in the middle, clear around it, over a red layer.
    let hole = picture(|x, _| if (64..128).contains(&x) { [255; 4] } else { [0; 4] });
    let red = picture(|_, _| [200, 0, 0, 255]);
    let mut run = |keep: f32| {
        let fx = effect("blur", &[("strength", 1.0), ("keep_edges", keep)], 0);
        gpu.draw(&[layer(1, &red), Layer { effects: fx, ..layer(2, &hole) }], W, H)
    };
    let kept = run(1.0);
    assert_eq!(px(&kept, 60, 50), [200, 0, 0], "nothing outside the outline");
    assert_eq!(px(&kept, 66, 50), [255; 3], "no darkening inside it");
    let bled = run(0.0);
    assert!(px(&bled, 60, 50)[1] > 40 && px(&bled, 66, 50)[1] < 230, "{:?} {:?}", px(&bled, 60, 50), px(&bled, 66, 50));
}

#[test]
fn sharpen_overshoots_at_edges_only() {
    let Some(mut gpu) = Gpu::new() else { return };
    let step = picture(|x, _| if x < W / 2 { [80, 80, 80, 255] } else { [160, 160, 160, 255] });
    let fx = effect("sharpen", &[("amount", 1.0), ("radius", 10.0)], 0);
    let out = gpu.draw(&[Layer { effects: fx, ..layer(1, &step) }], W, H);
    assert_eq!((px(&out, 20, 50), px(&out, 170, 50)), ([80; 3], [160; 3]), "flat parts stay");
    assert!(px(&out, W / 2 - 1, 50)[0] < 65 && px(&out, W / 2, 50)[0] > 175);
}

#[test]
fn grain_is_the_same_every_time_and_new_on_every_frame() {
    let Some(mut gpu) = Gpu::new() else { return };
    let pic = grey(128);
    let mut at = |frame, mono, size: [u32; 2]| {
        let fx = effect("grain", &[("amount", 0.5), ("mono", mono), ("size", 8.0)], frame);
        gpu.draw(&[Layer { effects: fx, ..layer(1, &pic) }], size[0], size[1])
    };
    let a = at(7, 1.0, [W, H]);
    assert_eq!(a, at(7, 1.0, [W, H]), "same frame, same grain");
    assert_ne!(a, at(8, 1.0, [W, H]));
    assert!(a.chunks(4).all(|p| p[0] == p[1] && p[1] == p[2]), "monochrome");
    assert!(at(7, 0.0, [W, H]).chunks(4).any(|p| p[0].abs_diff(p[2]) > 8), "coloured");
    let mean = |v: &[u8]| v.chunks(4).map(|p| p[0] as f64).sum::<f64>() / (v.len() / 4) as f64;
    assert!((mean(&a) - 128.0).abs() < 2.0, "brightness is kept: {}", mean(&a));
    let spread = a.chunks(4).map(|p| (p[0] as f64 - 128.0).powi(2)).sum::<f64>() / (a.len() / 4) as f64;
    assert!((5.0..40.0).contains(&spread.sqrt()), "visible: {}", spread.sqrt());
    // The same pattern at twice the size (an export larger than the preview).
    let big = at(7, 1.0, [2 * W, 2 * H]);
    let mut diff = 0.0;
    for y in 0..H {
        for x in 0..W {
            let i = |x: u32, y: u32| big[((y * 2 * W + x) * 4) as usize] as f64;
            let m = (i(2 * x, 2 * y) + i(2 * x + 1, 2 * y) + i(2 * x, 2 * y + 1) + i(2 * x + 1, 2 * y + 1)) / 4.0;
            diff += (m - a[((y * W + x) * 4) as usize] as f64).abs();
        }
    }
    let diff = diff / (W * H) as f64;
    assert!(diff < spread.sqrt() * 0.6, "the pattern follows the canvas, not the pixels: {diff}");
}

#[test]
fn aberration_moves_red_and_blue_apart() {
    let Some(mut gpu) = Gpu::new() else { return };
    let line = picture(|x, _| if (94..98).contains(&x) { [255; 4] } else { [0, 0, 0, 255] });
    let op = EffectOp::Aberration { shift: 10.0 / H as f32, radial: false, angle: 0.0 };
    let out = gpu.draw(&[Layer { effects: chain(&[op]), ..layer(1, &line) }], W, H);
    assert_eq!(px(&out, 105, 50), [255, 0, 0], "red to the right");
    assert_eq!(px(&out, 95, 50), [0, 255, 0]);
    assert_eq!(px(&out, 85, 50), [0, 0, 255], "blue to the left");
    // Radial: nothing in the centre, most in the corners.
    let checks = picture(|x, y| if (x / 8 + y / 8) % 2 == 0 { [255; 4] } else { [0, 0, 0, 255] });
    let op = EffectOp::Aberration { shift: 4.0 / H as f32, radial: true, angle: 0.0 };
    let out = gpu.draw(&[Layer { effects: chain(&[op]), ..layer(1, &checks) }], W, H);
    let fringe = |x0: u32, y0: u32| {
        (0..16 * 16).map(|i| px(&out, x0 + i % 16, y0 + i / 16)).map(|p| (p[0] - p[2]).abs()).sum::<i32>()
    };
    assert!(fringe(2, 2) > 20 * fringe(88, 46).max(1), "{} {}", fringe(2, 2), fringe(88, 46));
}

#[test]
fn the_stack_runs_in_order() {
    let Some(mut gpu) = Gpu::new() else { return };
    let step = picture(|x, _| if x < W / 2 { [60, 60, 60, 255] } else { [190, 190, 190, 255] });
    let blur = EffectOp::Blur { sigma: 0.03, keep_edges: true };
    let grain = EffectOp::Grain { amount: 0.8, size: 0.01, mono: true, seed: 5 };
    let noise = |v: &[u8]| (10..60).map(|x| (px(v, x, 50)[0] - px(v, x + 1, 50)[0]).abs()).sum::<i32>();
    let after = gpu.draw(&[Layer { effects: chain(&[blur, grain]), ..layer(1, &step) }], W, H);
    let before = gpu.draw(&[Layer { effects: chain(&[grain, blur]), ..layer(1, &step) }], W, H);
    assert!(noise(&after) > 5 * noise(&before).max(1), "{} {}", noise(&after), noise(&before));
}

/// Everything around the stack behaves as on a clip without one.
#[test]
fn opacity_glow_vignette_and_zoom_work_with_a_stack() {
    let Some(mut gpu) = Gpu::new() else { return };
    let back = grey(40);
    let pic = picture(|x, y| if (x / 24 + y / 24) % 2 == 0 { [250, 240, 220, 255] } else { [30, 60, 90, 255] });
    // A stack that changes nothing visible: sharpen by nothing.
    let idle = chain(&[EffectOp::Sharpen { amount: 0.0, sigma: 0.002 }]);
    let vignette = Some(Vignette { size: 0.8, color: [80, 0, 0], ..Default::default() });
    let glow = Some(Glow { tint: Some([255, 120, 0]), ..Default::default() });
    let rect = void_render::layer_rect([W, H], [W, H], [0.2, 0.1, 0.5, 0.5], &void_core::Transform::IDENTITY);
    for (opacity, vignette, glow, rect) in
        [(1.0, None, None, FULL_FRAME), (0.5, vignette, None, FULL_FRAME), (0.7, vignette, glow, rect)]
    {
        let l = |effects| Layer { opacity, vignette, glow, rect, effects, ..layer(2, &pic) };
        let plain = gpu.draw(&[layer(1, &back), l(None)], W, H);
        let stacked = gpu.draw(&[layer(1, &back), l(idle)], W, H);
        let worst = plain.iter().zip(&stacked).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(worst <= 3, "opacity {opacity}: {worst} levels");
    }
}

#[test]
fn a_round_coloured_vignette_is_a_circle_in_its_colour() {
    let Some(mut gpu) = Gpu::new() else { return };
    let pic = grey(200);
    let v = Vignette { amount: 1.0, softness: 0.3, size: 0.6, roundness: 1.0, color: [200, 0, 0], off: false };
    let out = gpu.draw(&[Layer { vignette: Some(v), ..layer(1, &pic) }], W, H);
    assert_eq!(px(&out, W / 2, H / 2), [200; 3]);
    assert_eq!(px(&out, 1, 1), [200, 0, 0], "all colour outside");
    // The same distance across and down looks the same (pixels are square).
    for d in [20, 35, 50] {
        let (a, b) = (px(&out, W / 2 + d, H / 2)[1], px(&out, W / 2, H / 2 + d)[1]);
        assert!((a - b).abs() <= 3, "{d}: {a} {b}");
    }
}

/// GPU cost of each effect on a 1080p layer, printed (run with
/// `cargo test --release -p void-render --test fx -- --ignored --nocapture`).
#[test]
#[ignore = "a measurement, not a check"]
fn cost_at_1080p() {
    let Some(mut gpu) = Gpu::new() else { return };
    let pic = picture(|x, y| [(x * 7 % 256) as u8, (y * 5 % 256) as u8, (x * y % 256) as u8, 255]);
    let mut time = |name: &str, effects: Option<EffectChain>| {
        let mut run = |n: u32| {
            let start = std::time::Instant::now();
            for _ in 0..n {
                let l = Layer { frame_id: 1, effects, ..layer(1, &pic) };
                gpu.comp.draw(&gpu.device, &gpu.queue, &[l], 1920, 1080);
            }
            gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            start.elapsed().as_secs_f64() * 1000.0 / n as f64
        };
        run(20);
        eprintln!("{name:24} {:.3} ms per frame", run(300));
    };
    time("nothing", None);
    for s in void_core::EFFECTS {
        time(s.id, effect(s.id, &[], 1));
    }
    time("blur, full strength", effect("blur", &[("strength", 1.0)], 1));
    let all: Vec<_> = void_core::EFFECTS.iter().map(|s| ClipEffect::new(s).op(1).unwrap()).collect();
    time("all together", chain(&all));
}
